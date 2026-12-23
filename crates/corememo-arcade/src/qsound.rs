//! QSound Z80 子系统（握手 + 采样混音）。
//!
//! MAME `qsound_sub_map`：
//! * `0000-7FFF` Z80 ROM（Kabuki 解密 opcode 视图）
//! * `8000-BFFF` banked ROM（QSound 采样数据）
//! * `C000-CFFF` 共享 RAM 0（与 68000 的 `F18000-F18FFF` 镜像）
//! * `D000-D002` QSound 芯片寄存器（写 D002 触发命令）
//! * `D003` bank 切换
//! * `F000-FFFF` 共享 RAM 1（与 68000 的 `F1E000-F1EFFF` 镜像）
//!
//! MAME `qsound()` 把 Z80 配成 8MHz，并挂 250Hz 周期 IRQ。QSound 程序启动后
//! 会在低地址自旋等待该 IRQ；没有它 Z80 永远停在 `PC=0011`，主 CPU 的握手也
//! 无法完成，所以这里必须模拟这个中断。
//!
//! 主 CPU 写 Q RAM 命令后等待 Z80 更新标志；Z80 解析命令并通过 `D000-D002`
//! 驱动 [`QsoundChip`] 播放 16 声道采样。芯片在 24096Hz 产生样本，这里线性
//! 插值到 48kHz 输出，每帧固定 800 个立体声帧。

use crate::bus::SharedRam;
use crate::qsound_chip::{QsoundChip, CHIP_SAMPLE_RATE};
use std::cell::Cell;
use z80::{Z80_io, Z80};

/// 输出采样率（与 `Core::audio_rate` 一致）。
pub const OUTPUT_SAMPLE_RATE: u32 = 48_000;
/// 每帧（60Hz）输出的立体声帧数：48000 / 60 = 800。
pub const AUDIO_FRAMES_PER_FRAME: usize = (OUTPUT_SAMPLE_RATE / 60) as usize;

/// Z80 总线：程序 ROM、bank、共享 RAM、QSound 寄存器。
pub struct Z80Bus {
    /// 解密后的 opcode 视图（0x0000-0x7FFF）。
    pub opcodes: Vec<u8>,
    /// 解密后的 data 视图（供字符串/表读取）。
    pub data: Vec<u8>,
    /// bank 区（0x8000-0xBFFF，来自 cd_q.5k 0x10000 起）。
    pub bank_rom: Vec<u8>,
    pub bank: usize,
    /// 与 68000 真正共享的 QSound RAM（Arc<Mutex>，无需每帧拷贝）。
    pub shared0: SharedRam,
    pub shared1: SharedRam,
    pub qsnd_regs: [u8; 3],
    pub bank_reg: u8,
    /// QSound 芯片（16 声道采样播放器）。
    pub chip: QsoundChip,
    /// 调试：写 D002 触发命令的次数与最近一次 (地址, 数据)。
    pub cmd_count: u32,
    pub last_cmd: (u8, u16),
    /// 调试：最近 128 条命令 (地址, 数据)。
    pub cmd_log: std::collections::VecDeque<(u8, u16)>,
    /// 取指地址集合（用于选择 opcode/data 视图）。
    pub fetch_ranges: bool,
    /// MAME 把 opcode 与操作数分属 AS_OPCODES / AS_PROGRAM；z80 crate 只有一个
    /// read_byte，因此在每条指令开始时由 core 层标记下一条 opcode 的地址。
    opcode_addr: Cell<u16>,
    expect_opcode: Cell<bool>,
}

impl Z80Bus {
    /// 在每次 `cpu.step()` 前调用，标记下一条指令的操作码地址。
    pub fn begin_step(&self, pc: u16) {
        self.opcode_addr.set(pc);
        self.expect_opcode.set(true);
    }

    fn is_prefix(op: u8) -> bool {
        matches!(op, 0xcb | 0xdd | 0xed | 0xfd)
    }
}

impl Z80_io for Z80Bus {
    fn read_byte(&self, addr: u16) -> u8 {
        let a = addr as usize;
        match a {
            0x0000..=0x7fff => {
                // 第一条（及前缀后的第二条）字节是 opcode，走解密 opcode 视图；
                // 立即数/位移和普通数据读取走解密 data 视图，与 MAME 的
                // AS_OPCODES / AS_PROGRAM 分离一致。
                if self.expect_opcode.get() && addr == self.opcode_addr.get() {
                    let op = self.opcodes.get(a).copied().unwrap_or(0xff);
                    self.opcode_addr.set(addr.wrapping_add(1));
                    self.expect_opcode.set(Self::is_prefix(op));
                    return op;
                }
                self.data.get(a).copied().unwrap_or(0xff)
            }
            0x8000..=0xbfff => {
                let off = self.bank * 0x4000 + (a - 0x8000);
                self.bank_rom.get(off).copied().unwrap_or(0)
            }
            0xc000..=0xcfff => self.shared0.lock().unwrap().get(a - 0xc000).copied().unwrap_or(0),
            0xd000..=0xd002 => self.qsnd_regs.get(a - 0xd000).copied().unwrap_or(0),
            0xd003 => self.bank_reg,
            0xd007 => 0x80, // MAME qsound_r(): DSP ready 时 bit7 = 1
            0xf000..=0xffff => self.shared1.lock().unwrap().get(a - 0xf000).copied().unwrap_or(0),
            _ => 0xff,
        }
    }

    fn write_byte(&mut self, addr: u16, value: u8) {
        let a = addr as usize;
        match a {
            0xc000..=0xcfff => {
                let mut ram = self.shared0.lock().unwrap();
                if let Some(s) = ram.get_mut(a - 0xc000) { *s = value; }
            }
            0xd000..=0xd002 => {
                let off = a - 0xd000;
                if let Some(r) = self.qsnd_regs.get_mut(off) { *r = value; }
                // D000/D001 写数据高低字节，D002 写命令地址并触发芯片写入。
                if off == 2 {
                    self.cmd_count += 1;
                    self.last_cmd = (value, self.chip.latch());
                    if self.cmd_log.len() >= 128 {
                        self.cmd_log.pop_front();
                    }
                    self.cmd_log.push_back(self.last_cmd);
                }
                self.chip.write_reg(off, value);
            }
            0xd003 => {
                self.bank_reg = value;
                self.bank = (value & 0x0f) as usize;
            }
            0xf000..=0xffff => {
                let mut ram = self.shared1.lock().unwrap();
                if let Some(s) = ram.get_mut(a - 0xf000) { *s = value; }
            }
            _ => {}
        }
    }

    fn port_in(&self, _addr: u16) -> u8 {
        0x00
    }
}

/// QSound 子系统包装。
/// 8MHz / 250Hz = 32000 cycles per periodic IRQ (MAME `qsound()` measured).
const IRQ_PERIOD: u32 = 8_000_000 / 250;

pub struct QSound {
    pub cpu: Z80,
    pub bus: Z80Bus,
    pub total_steps: u32,
    /// 距下一次周期 IRQ 的 Z80 周期计数。
    irq_cycles: u32,
    pub irq_count: u32,
    /// 调试：Z80 进入 0x38 中断入口的次数。
    irq_entries: u32,
    /// 本帧混音后的 48kHz 交错立体声 i16 样本。
    audio_out: Vec<i16>,
    /// 重采样状态：phase 为 prev→cur 之间的进度，cur 为最近一个芯片样本。
    resample_phase: f64,
    prev_l: i32,
    prev_r: i32,
    cur_l: i32,
    cur_r: i32,
}

impl QSound {
    pub fn new(
        opcodes: &[u8],
        data: &[u8],
        bank_rom: &[u8],
        shared0: SharedRam,
        shared1: SharedRam,
        qsound_samples: &[u8],
    ) -> Self {
        let mut cpu = Z80::new();
        cpu.reset();
        Self {
            cpu,
            total_steps: 0,
            irq_cycles: 0,
            irq_count: 0,
            irq_entries: 0,
            audio_out: Vec::with_capacity(AUDIO_FRAMES_PER_FRAME * 2),
            resample_phase: 0.0,
            prev_l: 0,
            prev_r: 0,
            cur_l: 0,
            cur_r: 0,
            bus: Z80Bus {
                opcodes: opcodes.to_vec(),
                data: data.to_vec(),
                bank_rom: bank_rom.to_vec(),
                bank: 0,
                shared0,
                shared1,
                qsnd_regs: [0; 3],
                bank_reg: 0,
                chip: QsoundChip::new(qsound_samples),
                cmd_count: 0,
                last_cmd: (0, 0),
                cmd_log: std::collections::VecDeque::new(),
                fetch_ranges: false,
                opcode_addr: Cell::new(0),
                expect_opcode: Cell::new(true),
            },
        }
    }

    /// 运行给定周期。QSound 的 Z80 是 8MHz，每 32000 周期触发一次 IRQ。
    pub fn run_cycles(&mut self, cycles: u32) {
        let mut used = 0u32;
        let mut steps = 0u32;
        while used < cycles && steps < 1_000_000 {
            if self.irq_cycles >= IRQ_PERIOD {
                self.irq_cycles -= IRQ_PERIOD;
                self.cpu.pulse_irq(0xff);
                self.irq_count += 1;
            }
            self.bus.begin_step(self.cpu.pc);
            if self.cpu.pc == 0x38 {
                self.irq_entries += 1;
            }
            let c = self.cpu.step(&mut self.bus);
            if c == 0 { break; }
            used += c;
            steps += 1;
            self.irq_cycles += c;
        }
        self.total_steps += steps;
    }

    /// 芯片 24096Hz → 输出 48000Hz 线性插值，生成本帧的立体声样本。
    pub fn render_audio(&mut self, frames: usize) {
        const STEP: f64 = CHIP_SAMPLE_RATE as f64 / OUTPUT_SAMPLE_RATE as f64;
        self.audio_out.clear();
        self.audio_out.reserve(frames * 2);
        for _ in 0..frames {
            let t = self.resample_phase;
            let l = self.prev_l as f64 + (self.cur_l - self.prev_l) as f64 * t;
            let r = self.prev_r as f64 + (self.cur_r - self.prev_r) as f64 * t;
            self.audio_out.push(clamp_i16(l));
            self.audio_out.push(clamp_i16(r));

            self.resample_phase += STEP;
            while self.resample_phase >= 1.0 {
                self.resample_phase -= 1.0;
                self.prev_l = self.cur_l;
                self.prev_r = self.cur_r;
                let (nl, nr) = self.bus.chip.next_sample();
                self.cur_l = nl;
                self.cur_r = nr;
            }
        }
    }

    /// 取走并清空本帧音频样本（交错立体声 i16）。
    pub fn drain_audio(&mut self, out: &mut Vec<i16>) {
        out.append(&mut self.audio_out);
    }

    pub fn debug_irqs(&self) -> u32 {
        self.irq_count
    }

    pub fn debug_pc(&self) -> u16 {
        self.cpu.pc
    }

    pub fn debug_steps(&self) -> u32 {
        self.total_steps
    }

    /// 调试：(命令写入次数, 最近命令 (地址, 数据), 启用声道数)。
    pub fn debug_chip(&self) -> (u32, (u8, u16), usize) {
        let enabled = (0..crate::qsound_chip::CHANNEL_COUNT)
            .filter(|&ch| self.bus.chip.channel_enabled(ch))
            .count();
        (self.bus.cmd_count, self.bus.last_cmd, enabled)
    }

    /// 调试：最近命令日志。
    pub fn debug_cmd_log(&self) -> Vec<(u8, u16)> {
        self.bus.cmd_log.iter().copied().collect()
    }

    /// 调试：(PC, IFF1, IM, halted, irq_pending, 进入 0x38 中断入口的次数)。
    pub fn debug_cpu_flags(&self) -> (u16, bool, u8, bool, u8, u32) {
        (
            self.cpu.pc,
            self.cpu.iff1,
            self.cpu.interrupt_mode,
            self.cpu.halted,
            self.cpu.irq_pending,
            self.irq_entries,
        )
    }
}

/// 把插值后的浮点样本钳到 i16 范围。
fn clamp_i16(v: f64) -> i16 {
    if v > i16::MAX as f64 {
        i16::MAX
    } else if v < i16::MIN as f64 {
        i16::MIN
    } else {
        v as i16
    }
}
