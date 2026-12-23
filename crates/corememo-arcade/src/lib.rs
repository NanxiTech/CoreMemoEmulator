//! CoreMemoEmulator 街机核心（CPS-1 / 恐龙快打）。
//!
//! 采用 `r68k`（Musashi 移植）执行 68000，`corememo-arcade` 负责 CPS-1 总线、
//! 视频寄存器、精灵/卷轴渲染、QSound 共享 RAM 与音频混音。每帧按 12MHz 主频执行
//! 约 200000 周期（12_000_000 / 59.63），并在 VBlank 断言 IRQ2（自动向量 26）。
//!
//! 音频由 Z80 音频程序驱动 [`qsound_chip::QsoundChip`]（16 声道 HLE）产生，
//! 每帧输出 800 个 48kHz 立体声帧。

pub mod bus;
pub mod kabuki;
pub mod qsound;
pub mod qsound_chip;
pub mod rom;
pub mod video;

use bus::{Cps1Bus, InputState};
use corememo_core::{Core, CoreError, CoreInfo, StateReader, StateWriter};
use qsound::{QSound, AUDIO_FRAMES_PER_FRAME, OUTPUT_SAMPLE_RATE};
use r68k::cpu::ConfiguredCore;
use r68k::interrupts::{AutoInterruptController, InterruptController};
use r68k::AddressBus;
use rom::{build_dino, load_zip, Cps1Roms, ARCADE_INFO};

/// 12MHz / 59.63Hz ≈ 201240 周期/帧。
const CYCLES_PER_FRAME: i32 = 12_000_000 / 60;
const SAVE_MAGIC: &[u8; 8] = b"CMARCADE";

/// CPS-1 街机核心实例。
pub struct ArcadeCore {
    info: CoreInfo,
    roms: Option<Cps1Roms>,
    cpu: ConfiguredCore<AutoInterruptController, Cps1Bus>,
    qsound: Option<QSound>,
    framebuffer: Vec<u32>,
    loaded: bool,
}

impl ArcadeCore {
    pub fn new() -> Self {
        let bus = Cps1Bus::new(&Cps1Roms {
            program: vec![0; 8],
            gfx: vec![0; 8],
            audio: Vec::new(),
            qsound_samples: Vec::new(),
        });
        let cpu = ConfiguredCore::new_with(0, AutoInterruptController::new(), bus);
        Self {
            info: ARCADE_INFO,
            roms: None,
            cpu,
            qsound: None,
            framebuffer: vec![0xff000000; video::SCREEN_W * video::SCREEN_H],
            loaded: false,
        }
    }

    fn reset_cpu(&mut self) {
        self.cpu.int_ctrl.reset_external_devices();
        self.cpu.reset();
    }

    fn make_qsound(roms: &Cps1Roms, bus: &Cps1Bus) -> QSound {
        let (opcodes, data_view) = kabuki::dino_decode(&roms.audio);
        // MAME: audiorom 0x0000-0x7fff 是 Z80 code，0x8000-0xffff 空洞，
        // 文件剩余 0x18000 从 0x10000 起才是 bank 数据。本结构里 audio 就是该文件，
        // 因此 bank 从文件偏移 0x8000 开始。
        let bank_rom = if roms.audio.len() > 0x8000 { &roms.audio[0x8000..] } else { &[][..] };
        QSound::new(
            &opcodes,
            &data_view,
            bank_rom,
            bus.qram0.clone(),
            bus.qram1.clone(),
            &roms.qsound_samples,
        )
    }

    /// 调试用：读取 CPU 内部状态。
    pub fn debug_cpu_state(&self) -> (u32, [u32; 16], u16, u16) {
        (self.cpu.pc, self.cpu.dar, self.cpu.status_register(), self.cpu.mem.cps_a[0])
    }

    /// 调试：执行单条指令，返回消耗周期。
    pub fn debug_step(&mut self) -> i32 {
        self.cpu.execute1().0
    }

    /// 调试：手动触发一次 VBlank IRQ2（单步调试时模拟帧中断）。
    pub fn debug_request_vblank(&mut self) {
        self.cpu.int_ctrl.request_interrupt(2);
    }

    /// 调试：读取总线字节。
    pub fn debug_bus_read(&self, addr: u32) -> u8 {
        self.cpu.mem.read_byte(r68k::USER_DATA, addr) as u8
    }

    /// 调试：读取 CPS-A 寄存器。
    pub fn debug_cps_a(&self) -> [u16; 32] {
        self.cpu.mem.cps_a
    }

    /// 调试：读取 CPS-B 寄存器。
    pub fn debug_cps_b(&self) -> [u16; 32] {
        self.cpu.mem.cps_b
    }

    /// 调试：开启总线写追踪。
    pub fn debug_trace_writes(&mut self, on: bool) {
        self.cpu.mem.trace_enabled = on;
    }

    /// 调试：取最近写记录。
    pub fn debug_writes(&self) -> Vec<(u32, u8)> {
        self.cpu.mem.recent_writes.iter().copied().collect()
    }

    /// 调试：Z80 PC。
    pub fn debug_z80_pc(&self) -> u16 {
        self.qsound.as_ref().map(|q| q.debug_pc()).unwrap_or(0)
    }

    pub fn debug_z80_steps(&self) -> u32 {
        self.qsound.as_ref().map(|q| q.debug_steps()).unwrap_or(0)
    }

    pub fn debug_z80_irqs(&self) -> u32 {
        self.qsound.as_ref().map(|q| q.debug_irqs()).unwrap_or(0)
    }

    /// 调试：(PC, IFF1, IM, halted, irq_pending, 进入 0x38 次数)。
    pub fn debug_z80_flags(&self) -> (u16, bool, u8, bool, u8, u32) {
        self.qsound.as_ref().map(|q| q.debug_cpu_flags()).unwrap_or((0, false, 0, false, 0, 0))
    }

    /// 调试：(QSound 命令次数, 最近命令 (地址, 数据), 启用声道数)。
    pub fn debug_qsound_chip(&self) -> (u32, (u8, u16), usize) {
        self.qsound.as_ref().map(|q| q.debug_chip()).unwrap_or((0, (0, 0), 0))
    }

    /// 调试：最近的 QSound 命令日志 (地址, 数据)。
    pub fn debug_qsound_cmd_log(&self) -> Vec<(u8, u16)> {
        self.qsound.as_ref().map(|q| q.debug_cmd_log()).unwrap_or_default()
    }

    /// 调试：(68000 最近 Q RAM 写入, 68000 最近 Q RAM 读取地址)。
    pub fn debug_qram_logs(&self) -> (Vec<(u32, u8)>, Vec<u32>) {
        let w = self.cpu.mem.qram_write_log.lock().map(|q| q.iter().copied().collect()).unwrap_or_default();
        let r = self.cpu.mem.qram_read_log.lock().map(|q| q.iter().copied().collect()).unwrap_or_default();
        (w, r)
    }

    /// 调试：取最近读地址。
    pub fn debug_reads(&self) -> Vec<u32> {
        self.cpu.mem.recent_reads.lock().map(|q| q.iter().copied().collect()).unwrap_or_default()
    }
}

impl Default for ArcadeCore {
    fn default() -> Self {
        Self::new()
    }
}

impl Core for ArcadeCore {
    fn info(&self) -> CoreInfo {
        self.info
    }

    fn load_rom(&mut self, data: &[u8]) -> Result<(), CoreError> {
        let set = load_zip(data)?;
        let roms = build_dino(&set)?;
        let bus = Cps1Bus::new(&roms);
        // 解密 QSound Z80 程序并接上真正共享的 Q RAM。
        self.qsound = Some(Self::make_qsound(&roms, &bus));
        self.cpu.mem = bus;
        self.roms = Some(roms);
        self.loaded = true;
        self.reset_cpu();
        Ok(())
    }

    fn reset(&mut self) {
        if !self.loaded {
            return;
        }
        let roms = self.roms.as_ref().expect("loaded");
        let bus = Cps1Bus::new(roms);
        self.qsound = Some(Self::make_qsound(roms, &bus));
        self.cpu.mem = bus;
        self.reset_cpu();
    }

    fn run_frame(&mut self, buttons: &[u32; 4]) {
        if !self.loaded {
            return;
        }
        self.cpu.mem.input = InputState::from_buttons(buttons);
        // VBlank IRQ2（自动向量 26），每帧开始断言。
        self.cpu.int_ctrl.request_interrupt(2);
        let _ = self.cpu.execute(CYCLES_PER_FRAME);

        // QSound 握手：qram0/qram1 与 Z80 shared0/shared1 是同一块 Arc<Mutex>，
        // 无需双向拷贝；只需让 Z80 跑完本帧的周期（8MHz / 60Hz ≈ 133333）。
        if let Some(qs) = self.qsound.as_mut() {
            qs.run_cycles(133_333);
            // 把本帧的 16 声道采样混音并重采样到 48kHz（固定 800 个立体声帧）。
            qs.render_audio(AUDIO_FRAMES_PER_FRAME);
        }

        let roms = self.roms.as_ref().expect("loaded");
        video::render_frame(&self.cpu.mem, roms, &mut self.framebuffer);
    }

    fn framebuffer(&self) -> &[u32] {
        &self.framebuffer
    }

    fn frame_width(&self) -> usize {
        video::SCREEN_W
    }

    fn frame_height(&self) -> usize {
        video::SCREEN_H
    }

    fn audio_rate(&self) -> u32 {
        OUTPUT_SAMPLE_RATE
    }

    fn take_audio(&mut self, out: &mut Vec<i16>) {
        if let Some(qs) = self.qsound.as_mut() {
            qs.drain_audio(out);
        }
    }

    fn save_state(&mut self) -> Result<Vec<u8>, CoreError> {
        if !self.loaded {
            return Err(CoreError::NoRom);
        }
        let mut w = StateWriter::new();
        w.bytes(SAVE_MAGIC);
        w.u32(self.cpu.pc);
        w.u32(self.cpu.inactive_ssp);
        w.u32(self.cpu.inactive_usp);
        w.u16(self.cpu.ir);
        for r in self.cpu.dar {
            w.u32(r);
        }
        w.u32(self.cpu.s_flag);
        w.u32(self.cpu.int_mask);
        w.u8(self.cpu.irq_level);
        w.u32(self.cpu.x_flag);
        w.u32(self.cpu.c_flag);
        w.u32(self.cpu.v_flag);
        w.u32(self.cpu.n_flag);
        w.u32(self.cpu.not_z_flag);
        w.u32(self.cpu.prefetch_addr);
        w.u32(self.cpu.prefetch_data);
        w.bytes(&self.cpu.mem.wram);
        w.bytes(&self.cpu.mem.gfxram);
        w.bytes(&self.cpu.mem.qram0.lock().unwrap());
        w.bytes(&self.cpu.mem.qram1.lock().unwrap());
        for r in self.cpu.mem.cps_a {
            w.u16(r);
        }
        for r in self.cpu.mem.cps_b {
            w.u16(r);
        }
        Ok(w.into_inner())
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), CoreError> {
        let mut r = StateReader::new(data);
        if r.bytes(8).map_err(|_| CoreError::InvalidState("too short".into()))? != SAVE_MAGIC {
            return Err(CoreError::InvalidState("bad magic".into()));
        }
        self.cpu.pc = r.u32()?;
        self.cpu.inactive_ssp = r.u32()?;
        self.cpu.inactive_usp = r.u32()?;
        self.cpu.ir = r.u16()?;
        for reg in self.cpu.dar.iter_mut() {
            *reg = r.u32()?;
        }
        self.cpu.s_flag = r.u32()?;
        self.cpu.int_mask = r.u32()?;
        self.cpu.irq_level = r.u8()?;
        self.cpu.x_flag = r.u32()?;
        self.cpu.c_flag = r.u32()?;
        self.cpu.v_flag = r.u32()?;
        self.cpu.n_flag = r.u32()?;
        self.cpu.not_z_flag = r.u32()?;
        self.cpu.prefetch_addr = r.u32()?;
        self.cpu.prefetch_data = r.u32()?;
        {
            let m = &mut self.cpu.mem;
            for bank in [&mut m.wram, &mut m.gfxram] {
                let n = bank.len();
                bank.copy_from_slice(r.bytes(n)?);
            }
            let n0 = m.qram0.lock().unwrap().len();
            m.qram0.lock().unwrap().copy_from_slice(r.bytes(n0)?);
            let n1 = m.qram1.lock().unwrap().len();
            m.qram1.lock().unwrap().copy_from_slice(r.bytes(n1)?);
            for reg in m.cps_a.iter_mut() {
                *reg = r.u16()?;
            }
            for reg in m.cps_b.iter_mut() {
                *reg = r.u16()?;
            }
        }
        self.cpu.processing_state = r68k::ProcessingState::Normal;
        self.loaded = true;
        let roms = self.roms.as_ref().expect("roms loaded before state");
        video::render_frame(&self.cpu.mem, roms, &mut self.framebuffer);
        Ok(())
    }

    fn debug_read(&self, addr: u32) -> Option<u8> {
        if !self.loaded {
            return None;
        }
        Some(self.cpu.mem.read_byte(r68k::USER_DATA, addr) as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_core_has_arcade_info() {
        let core = ArcadeCore::new();
        assert_eq!(core.info().id, 4);
        assert_eq!(core.frame_width(), 384);
        assert_eq!(core.frame_height(), 224);
        assert!(core.framebuffer().iter().all(|p| *p == 0xff000000));
    }

    #[test]
    fn qsound_render_audio_is_fixed_length_and_drains() {
        use std::sync::{Arc, Mutex};
        let ram = || Arc::new(Mutex::new(vec![0u8; bus::QRAM_SIZE]));
        let mut qs = QSound::new(&[], &[], &[], ram(), ram(), &[]);
        qs.render_audio(AUDIO_FRAMES_PER_FRAME);
        let mut out = Vec::new();
        qs.drain_audio(&mut out);
        assert_eq!(out.len(), AUDIO_FRAMES_PER_FRAME * 2);
        assert!(out.iter().all(|s| *s == 0), "无命令时输出应为静音");

        // 再次取走应为空，验证 drain 语义。
        let mut again = Vec::new();
        qs.drain_audio(&mut again);
        assert!(again.is_empty());
    }
}
