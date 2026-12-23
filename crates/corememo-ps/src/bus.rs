//! PS1 系统总线与整机集成。
//!
//! 负责：内存映射（2MB RAM / 1KB Scratchpad / 512KB BIOS / 硬件寄存器）、
//! I_STAT / I_MASK 中断、3 个定时器、DMA 通道、SIO 手柄、GPU / SPU / CD-ROM 寄存器桥接、
//! HLE BIOS（A0 / B0 / C0 向量与异常向量）、PS-X EXE 与 ISO9660 光盘引导。

use crate::cdrom::{CdRom, Disc};
use crate::cpu::{Bus, Cpu};
use crate::gpu::Gpu;
use crate::spu::Spu;
use corememo_core::{button, CoreError, StateReader, StateWriter};
use std::collections::VecDeque;

/// 每帧 CPU 周期数（33.8688MHz / 60fps ≈ 564480）。
pub const CYCLES_PER_FRAME: u64 = 564_480;
/// 每帧 44.1kHz 音频采样帧数（44100 / 60）。
pub const AUDIO_FRAMES_PER_FRAME: usize = 735;

#[derive(Clone)]
pub struct Timer {
    pub counter: u32,
    pub target: u32,
    pub mode: u32,
    pub irq: bool,
    pub frac: u32,
}

impl Timer {
    fn new() -> Self {
        Self { counter: 0, target: 0, mode: 0, irq: false, frac: 0 }
    }
}

#[derive(Clone, Default)]
pub struct DmaChannel {
    pub madr: u32,
    pub bcr: u32,
    pub chcr: u32,
}

pub struct Dma {
    pub ch: [DmaChannel; 7],
    pub dpcr: u32,
    pub dicr: u32,
}

impl Dma {
    fn new() -> Self {
        Self { ch: Default::default(), dpcr: 0x0765_4321, dicr: 0 }
    }
}

pub struct Joypad {
    pub rx: VecDeque<u8>,
    pending: VecDeque<u8>,
    state: u8,
    pub mode: u32,
    pub ctrl: u32,
    pub baud: u32,
    pub buf_addr: u32,
    pub buf_addr2: u32,
    pub pad_enabled: bool,
}

impl Joypad {
    fn new() -> Self {
        Self {
            rx: VecDeque::new(),
            pending: VecDeque::new(),
            state: 0,
            mode: 0,
            ctrl: 0,
            baud: 0,
            buf_addr: 0,
            buf_addr2: 0,
            pad_enabled: false,
        }
    }
}

struct FileHandle {
    data: Vec<u8>,
    pos: usize,
}

/// 总线侧状态（不含 CPU，便于 `Cpu::step(&mut bus)` 分离借用）。
pub struct BusState {
    pub ram: Vec<u8>,
    pub bios: Vec<u8>,
    pub scratch: [u8; 1024],
    pub gpu: Gpu,
    pub spu: Spu,
    pub cdrom: CdRom,
    pub irq_stat: u32,
    pub irq_mask: u32,
    pub timers: [Timer; 3],
    pub dma: Dma,
    pub joy: Joypad,
    pub ram_size: u32,
    pub cache_control: u32,
    pub mem_ctrl: [u32; 16],
    pub buttons: [u32; 4],
    pub output: Vec<u8>,
    files: Vec<Option<FileHandle>>,
    pub entry_pc: u32,
    pub entry_gp: u32,
    pub entry_sp: u32,
    pub frame_count: u64,
}

impl BusState {
    pub fn new() -> Self {
        let mut b = Self {
            ram: vec![0; 2 * 1024 * 1024],
            bios: vec![0; 512 * 1024],
            scratch: [0; 1024],
            gpu: Gpu::new(),
            spu: Spu::new(),
            cdrom: CdRom::new(),
            irq_stat: 0,
            irq_mask: 0,
            timers: [Timer::new(), Timer::new(), Timer::new()],
            dma: Dma::new(),
            joy: Joypad::new(),
            ram_size: 0x0000_0B88,
            cache_control: 0,
            mem_ctrl: [0; 16],
            buttons: [0; 4],
            output: Vec::new(),
            files: Vec::new(),
            entry_pc: 0x8001_0000,
            entry_gp: 0,
            entry_sp: 0x801F_FF00,
            frame_count: 0,
        };
        b.reset_state();
        b
    }

    /// 复位非介质状态（RAM、外设寄存器、中断等），保留 BIOS 与光盘。
    pub fn reset_state(&mut self) {
        for b in self.ram.iter_mut() {
            *b = 0;
        }
        self.scratch = [0; 1024];
        self.gpu.reset();
        self.spu.reset();
        self.cdrom.reset();
        self.irq_stat = 0;
        self.irq_mask = 0;
        self.timers = [Timer::new(), Timer::new(), Timer::new()];
        self.dma = Dma::new();
        self.joy = Joypad::new();
        self.cache_control = 0;
        self.mem_ctrl = [0; 16];
        self.output.clear();
        self.files.clear();
        self.frame_count = 0;
    }

    /// 解析 PS-X EXE 并载入 RAM，记录入口信息。
    pub fn load_exe(&mut self, data: &[u8]) -> Result<(), CoreError> {
        if data.len() < 0x800 || &data[0..8] != b"PS-X EXE" {
            return Err(CoreError::InvalidRom(
                "不是有效的 PS-X EXE（缺少 \"PS-X EXE\" 文件头）".into(),
            ));
        }
        let rd32 = |off: usize| -> u32 {
            u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
        };
        let pc = rd32(0x10);
        let gp = rd32(0x14);
        let t_addr = rd32(0x18);
        let t_size = rd32(0x1C);
        let sp = rd32(0x30);

        let load_addr = (t_addr & 0x001F_FFFF) as usize;
        let size = (t_size as usize).min(data.len().saturating_sub(0x800));
        for i in 0..size {
            let a = (load_addr + i) & 0x001F_FFFF;
            self.ram[a] = data[0x800 + i];
        }

        self.entry_pc = if pc == 0 {
            0x8000_0000 | (t_addr & 0x1FFF_FFFF)
        } else {
            pc
        };
        self.entry_gp = gp;
        self.entry_sp = if sp == 0 { 0x801F_FF00 } else { sp };
        Ok(())
    }

    /// 解析光盘镜像并从中找到启动可执行文件（SYSTEM.CNF → BOOT，缺省 PSX.EXE）。
    pub fn load_disc(&mut self, data: Vec<u8>) -> Result<(), CoreError> {
        let disc = Disc::parse(data).map_err(CoreError::InvalidRom)?;
        let boot_path = Self::find_boot_path(&disc).unwrap_or_else(|| "PSX.EXE".to_string());
        let exe = disc
            .read_file(&boot_path)
            .ok_or_else(|| CoreError::InvalidRom(format!("光盘中找不到启动文件 {boot_path}")))?;
        self.cdrom.set_disc(disc);
        self.load_exe(&exe)
    }

    fn find_boot_path(disc: &Disc) -> Option<String> {
        let cnf = disc.read_file("SYSTEM.CNF")?;
        let text = String::from_utf8_lossy(&cnf);
        for line in text.lines() {
            let line = line.trim();
            let upper = line.to_ascii_uppercase();
            if let Some(rest) = upper.strip_prefix("BOOT") {
                let rest = rest.trim_start();
                if let Some(v) = rest.strip_prefix('=') {
                    let mut path = v.trim().to_string();
                    if let Some(p) = path.strip_prefix("CDROM:") {
                        path = p.to_string();
                    }
                    let path = path.trim_start_matches(['\\', '/']).trim_end_matches(';').to_string();
                    if !path.is_empty() {
                        return Some(path);
                    }
                }
            }
        }
        None
    }

    // ------------------------------------------------------------------
    // 内存映射
    // ------------------------------------------------------------------

    pub fn read8(&mut self, addr: u32) -> u8 {
        if addr == 0xFFFE_0130 {
            return (self.cache_control & 0xFF) as u8;
        }
        let p = addr & 0x1FFF_FFFF;
        match p {
            0x0000_0000..=0x007F_FFFF => self.ram[(p & 0x001F_FFFF) as usize],
            0x1F80_0000..=0x1F80_03FF => self.scratch[(p & 0x3FF) as usize],
            0x1F80_1000..=0x1F80_3FFF => self.io_read8(p),
            0x1FC0_0000..=0x1FC7_FFFF => self.bios[(p & 0x7FFFF) as usize],
            _ => 0,
        }
    }

    pub fn read16(&mut self, addr: u32) -> u16 {
        let p = addr & 0x1FFF_FFFF;
        if (0x1F80_1000..=0x1F80_3FFF).contains(&p) {
            return self.io_read16(p);
        }
        let lo = self.read8(addr) as u16;
        let hi = self.read8(addr.wrapping_add(1)) as u16;
        lo | (hi << 8)
    }

    pub fn read32(&mut self, addr: u32) -> u32 {
        let p = addr & 0x1FFF_FFFF;
        if (0x1F80_1000..=0x1F80_3FFF).contains(&p) {
            return self.io_read32(p);
        }
        let lo = self.read16(addr) as u32;
        let hi = self.read16(addr.wrapping_add(2)) as u32;
        lo | (hi << 16)
    }

    pub fn write8(&mut self, addr: u32, val: u8) {
        if addr == 0xFFFE_0130 {
            self.cache_control = val as u32;
            return;
        }
        let p = addr & 0x1FFF_FFFF;
        match p {
            0x0000_0000..=0x007F_FFFF => self.ram[(p & 0x001F_FFFF) as usize] = val,
            0x1F80_0000..=0x1F80_03FF => self.scratch[(p & 0x3FF) as usize] = val,
            0x1F80_1000..=0x1F80_3FFF => self.io_write8(p, val),
            _ => {}
        }
    }

    pub fn write16(&mut self, addr: u32, val: u16) {
        let p = addr & 0x1FFF_FFFF;
        if (0x1F80_1000..=0x1F80_3FFF).contains(&p) {
            self.io_write16(p, val);
            return;
        }
        self.write8(addr, val as u8);
        self.write8(addr.wrapping_add(1), (val >> 8) as u8);
    }

    pub fn write32(&mut self, addr: u32, val: u32) {
        let p = addr & 0x1FFF_FFFF;
        if (0x1F80_1000..=0x1F80_3FFF).contains(&p) {
            self.io_write32(p, val);
            return;
        }
        self.write16(addr, val as u16);
        self.write16(addr.wrapping_add(2), (val >> 16) as u16);
    }

    #[inline]
    fn read_ram32(&self, addr: u32) -> u32 {
        let a = (addr & 0x001F_FFFC) as usize;
        u32::from_le_bytes([self.ram[a], self.ram[a + 1], self.ram[a + 2], self.ram[a + 3]])
    }

    #[inline]
    fn write_ram32(&mut self, addr: u32, val: u32) {
        let a = (addr & 0x001F_FFFC) as usize;
        self.ram[a..a + 4].copy_from_slice(&val.to_le_bytes());
    }

    // ------------------------------------------------------------------
    // 硬件寄存器（0x1F801000 - 0x1F802FFF）
    // ------------------------------------------------------------------

    fn io_read32(&mut self, p: u32) -> u32 {
        let a = p & !3;
        match a {
            0x1F80_1000..=0x1F80_1023 => self.mem_ctrl[((a - 0x1F80_1000) / 4) as usize],
            0x1F80_1040 => self.joy.rx.pop_front().unwrap_or(0xFF) as u32,
            0x1F80_1044 => self.joy_stat(),
            0x1F80_1048 => self.joy.mode | (self.joy.ctrl << 16),
            0x1F80_104C => self.joy.baud,
            0x1F80_1050..=0x1F80_105F => 0,
            0x1F80_1060 => self.ram_size,
            0x1F80_1070 => self.irq_stat,
            0x1F80_1074 => self.irq_mask,
            0x1F80_1080..=0x1F80_10FF => self.dma_read32(a),
            0x1F80_1100..=0x1F80_112F => self.timer_read32(a),
            0x1F80_1810 => self.gpu.read_gp0(),
            0x1F80_1814 => self.gpu.read_status(),
            0x1F80_1820 | 0x1F80_1824 => 0,
            0x1F80_1C00..=0x1F80_1FFF => {
                let off = a - 0x1F80_1C00;
                let lo = self.spu.read16(off) as u32;
                let hi = self.spu.read16(off + 2) as u32;
                lo | (hi << 16)
            }
            _ => 0,
        }
    }

    fn io_read16(&mut self, p: u32) -> u16 {
        if (0x1F80_1800..=0x1F80_1803).contains(&p) {
            let lo = self.cdrom.read8(p - 0x1F80_1800) as u16;
            let hi = self.cdrom.read8(p - 0x1F80_1800 + 1) as u16;
            return lo | (hi << 8);
        }
        if (0x1F80_1C00..=0x1F80_1FFF).contains(&p) {
            let off = p - 0x1F80_1C00;
            let v = self.spu.read16(off & !1);
            return if off & 1 == 0 { v } else { v >> 8 };
        }
        let a = p & !3;
        let v = self.io_read32(a);
        if p & 2 == 0 {
            v as u16
        } else {
            (v >> 16) as u16
        }
    }

    fn io_read8(&mut self, p: u32) -> u8 {
        if (0x1F80_1800..=0x1F80_1803).contains(&p) {
            return self.cdrom.read8(p - 0x1F80_1800);
        }
        if (0x1F80_1C00..=0x1F80_1FFF).contains(&p) {
            let off = p - 0x1F80_1C00;
            let v = self.spu.read16(off & !1);
            return if off & 1 == 0 { v as u8 } else { (v >> 8) as u8 };
        }
        let a = p & !3;
        let v = self.io_read32(a);
        (v >> ((p & 3) * 8)) as u8
    }

    fn io_write32(&mut self, p: u32, val: u32) {
        let a = p & !3;
        match a {
            0x1F80_1000..=0x1F80_1023 => self.mem_ctrl[((a - 0x1F80_1000) / 4) as usize] = val,
            0x1F80_1040 => self.joy_write_data(val),
            0x1F80_1044 => {}
            0x1F80_1048 => {
                self.joy.mode = val & 0xFFFF;
                self.joy.ctrl = (val >> 16) & 0xFFFF;
            }
            0x1F80_104C => self.joy.baud = val,
            0x1F80_1050..=0x1F80_1060 => {}
            0x1F80_1070 => self.irq_stat &= !val,
            0x1F80_1074 => self.irq_mask = val & 0x7FF,
            0x1F80_1080..=0x1F80_10FF => self.dma_write32(a, val),
            0x1F80_1100..=0x1F80_112F => self.timer_write32(a, val),
            0x1F80_1810 => self.gpu.write_gp0(val),
            0x1F80_1814 => self.gpu.write_gp1(val),
            0x1F80_1820 | 0x1F80_1824 => {}
            0x1F80_1C00..=0x1F80_1FFF => {
                let off = a - 0x1F80_1C00;
                self.spu.write16(off, val as u16);
            }
            _ => {}
        }
    }

    fn io_write16(&mut self, p: u32, val: u16) {
        if (0x1F80_1800..=0x1F80_1803).contains(&p) {
            self.cdrom.write8(p - 0x1F80_1800, val as u8);
            return;
        }
        if (0x1F80_1C00..=0x1F80_1FFF).contains(&p) {
            let off = p - 0x1F80_1C00;
            self.spu.write16(off & !1, val);
            return;
        }
        let a = p & !3;
        match a {
            0x1F80_1040 => self.joy_write_data(val as u32),
            0x1F80_1044 => {}
            0x1F80_1048 => {
                if p & 2 == 0 {
                    self.joy.mode = val as u32;
                } else {
                    self.joy.ctrl = val as u32;
                }
            }
            0x1F80_104C => {
                if p & 2 == 0 {
                    self.joy.baud = (self.joy.baud & 0xFFFF_0000) | val as u32;
                } else {
                    self.joy.baud = (self.joy.baud & 0xFFFF) | ((val as u32) << 16);
                }
            }
            0x1F80_1070 => {
                if p & 2 == 0 {
                    self.irq_stat &= !(val as u32);
                } else {
                    self.irq_stat &= !((val as u32) << 16);
                }
            }
            0x1F80_1074 => {
                if p & 2 == 0 {
                    self.irq_mask = (self.irq_mask & 0xFFFF_0000) | val as u32;
                } else {
                    self.irq_mask = (self.irq_mask & 0xFFFF) | ((val as u32) << 16);
                }
            }
            0x1F80_1100..=0x1F80_112F => self.timer_write16(p, val),
            _ => {
                let old = self.io_read32(a);
                let new = if p & 2 == 0 {
                    (old & 0xFFFF_0000) | val as u32
                } else {
                    (old & 0x0000_FFFF) | ((val as u32) << 16)
                };
                self.io_write32(a, new);
            }
        }
    }

    fn io_write8(&mut self, p: u32, val: u8) {
        if (0x1F80_1800..=0x1F80_1803).contains(&p) {
            self.cdrom.write8(p - 0x1F80_1800, val);
            return;
        }
        if (0x1F80_1C00..=0x1F80_1FFF).contains(&p) {
            let off = p - 0x1F80_1C00;
            let aligned = off & !1;
            let cur = self.spu.read16(aligned);
            let nv = if off & 1 == 0 {
                (cur & 0xFF00) | val as u16
            } else {
                (cur & 0x00FF) | ((val as u16) << 8)
            };
            self.spu.write16(aligned, nv);
            return;
        }
        let a = p & !3;
        let old = self.io_read32(a);
        let shift = (p & 3) * 8;
        let new = (old & !(0xFFu32 << shift)) | ((val as u32) << shift);
        self.io_write32(a, new);
    }

    // ------------------------------------------------------------------
    // 手柄（SIO0）
    // ------------------------------------------------------------------

    fn joy_stat(&self) -> u32 {
        let mut s = 0x0000_0005;
        if !self.joy.rx.is_empty() {
            s |= 0x0002;
        }
        if self.joy.state != 0 {
            s |= 0x0020;
        }
        s
    }

    fn joy_write_data(&mut self, val: u32) {
        let b = (val & 0xFF) as u8;
        match b {
            0x01 => {
                self.joy.rx.clear();
                self.joy.pending.clear();
                self.joy.state = 1;
                self.joy.rx.push_back(0xFF);
            }
            0x42 | 0x43 => {
                self.joy.state = 2;
                self.joy.rx.clear();
                self.joy.pending.clear();
                self.joy.rx.push_back(0x41);
                let sw = pad_word(self.buttons[0]);
                self.joy.pending.push_back(0x5A);
                self.joy.pending.push_back((sw & 0xFF) as u8);
                self.joy.pending.push_back(((sw >> 8) & 0xFF) as u8);
            }
            _ => {
                if self.joy.state == 2 {
                    if let Some(x) = self.joy.pending.pop_front() {
                        self.joy.rx.push_back(x);
                    } else {
                        self.joy.rx.push_back(0xFF);
                    }
                } else {
                    self.joy.rx.push_back(0xFF);
                }
            }
        }
    }

    fn update_pad_buffer(&mut self) {
        if self.joy.buf_addr == 0 {
            return;
        }
        let sw = pad_word(self.buttons[0]);
        let buf = [
            0x00u8,
            0x41,
            0x5A,
            (sw & 0xFF) as u8,
            ((sw >> 8) & 0xFF) as u8,
            0x00,
            0x00,
            0x00,
        ];
        let base = self.joy.buf_addr;
        for (i, b) in buf.iter().enumerate() {
            self.write8(base.wrapping_add(i as u32), *b);
        }
        let base2 = self.joy.buf_addr2;
        if base2 != 0 {
            for (i, b) in buf.iter().enumerate() {
                self.write8(base2.wrapping_add(i as u32), *b);
            }
        }
    }

    // ------------------------------------------------------------------
    // 定时器
    // ------------------------------------------------------------------

    fn timer_read32(&mut self, a: u32) -> u32 {
        let idx = ((a - 0x1F80_1100) / 0x10) as usize;
        let reg = (a - 0x1F80_1100) % 0x10;
        let t = &self.timers[idx.min(2)];
        match reg {
            0 => t.counter & 0xFFFF,
            4 => {
                let mut m = t.mode & 0x03FF;
                if t.irq {
                    m |= 0x80;
                }
                if (t.counter & 0xFFFF) == (t.target & 0xFFFF) {
                    m |= 0x800;
                }
                m
            }
            8 => t.target & 0xFFFF,
            _ => 0,
        }
    }

    fn timer_write32(&mut self, a: u32, val: u32) {
        let idx = (((a - 0x1F80_1100) / 0x10) as usize).min(2);
        let reg = (a - 0x1F80_1100) % 0x10;
        match reg {
            0 => self.timers[idx].counter = val & 0xFFFF,
            4 => {
                self.timers[idx].mode = val & 0x03FF;
                self.timers[idx].counter = 0;
                self.timers[idx].frac = 0;
                self.timers[idx].irq = false;
            }
            8 => {
                self.timers[idx].target = val & 0xFFFF;
                self.timers[idx].counter = 0;
                self.timers[idx].frac = 0;
                self.timers[idx].irq = false;
            }
            _ => {}
        }
    }

    fn timer_write16(&mut self, p: u32, val: u16) {
        let a = p & !3;
        let idx = (((a - 0x1F80_1100) / 0x10) as usize).min(2);
        let reg = (a - 0x1F80_1100) % 0x10;
        match reg {
            0 => self.timers[idx].counter = val as u32,
            4 => {
                if p & 2 == 0 {
                    self.timers[idx].mode = (val & 0x03FF) as u32;
                    self.timers[idx].counter = 0;
                    self.timers[idx].frac = 0;
                    self.timers[idx].irq = false;
                }
            }
            8 => {
                if p & 2 == 0 {
                    self.timers[idx].target = val as u32;
                    self.timers[idx].counter = 0;
                    self.timers[idx].frac = 0;
                    self.timers[idx].irq = false;
                }
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------
    // DMA
    // ------------------------------------------------------------------

    fn dma_read32(&mut self, a: u32) -> u32 {
        if a == 0x1F80_10F0 {
            return self.dma.dpcr;
        }
        if a == 0x1F80_10F4 {
            return self.dma.dicr;
        }
        if (0x1F80_1080..0x1F80_10F0).contains(&a) {
            let ch = ((a - 0x1F80_1080) / 0x10) as usize;
            let reg = ((a - 0x1F80_1080) % 0x10) / 4;
            let c = &self.dma.ch[ch.min(6)];
            return match reg {
                0 => c.madr,
                1 => c.bcr,
                2 => c.chcr,
                _ => 0,
            };
        }
        0
    }

    fn dma_write32(&mut self, a: u32, val: u32) {
        if a == 0x1F80_10F0 {
            self.dma.dpcr = val;
            return;
        }
        if a == 0x1F80_10F4 {
            self.dma_write_dicr(val);
            return;
        }
        if (0x1F80_1080..0x1F80_10F0).contains(&a) {
            let ch = ((a - 0x1F80_1080) / 0x10) as usize;
            let reg = ((a - 0x1F80_1080) % 0x10) / 4;
            let ch = ch.min(6);
            match reg {
                0 => self.dma.ch[ch].madr = val & 0x00FF_FFFF,
                1 => self.dma.ch[ch].bcr = val,
                2 => {
                    self.dma.ch[ch].chcr = val;
                    if (val & (1 << 24)) != 0 {
                        self.dma_start(ch);
                    }
                }
                _ => {}
            }
        }
    }

    fn dma_write_dicr(&mut self, val: u32) {
        let mut d = self.dma.dicr;
        d = (d & !0x7F00_0000) | (val & 0x7F00_0000);
        d = (d & !0x0080_0000) | (val & 0x0080_0000);
        d &= !(val & 0x007F_0000); // 写 1 清除完成标志
        if (val & 0x0000_8000) != 0 {
            d |= 0x8000_0000; // 强制中断
        }
        self.dma.dicr = d;
        self.dma_update_irq();
    }

    fn dma_update_irq(&mut self) {
        let d = self.dma.dicr;
        let active = (d & 0x007F_0000) & ((d >> 8) & 0x007F_0000);
        if (d & 0x0080_0000) != 0 && active != 0 {
            self.dma.dicr |= 0x8000_0000;
        } else if (self.dma.dicr & 0x0000_8000) == 0 {
            self.dma.dicr &= !0x8000_0000;
        }
    }

    fn dma_words(bcr: u32, mode: u32) -> u32 {
        let low = bcr & 0xFFFF;
        if mode == 0 {
            if low == 0 {
                0x10000
            } else {
                low
            }
        } else {
            let high = (bcr >> 16) & 0xFFFF;
            let low = if low == 0 { 0x10000 } else { low };
            let high = if high == 0 { 1 } else { high };
            low.saturating_mul(high)
        }
    }

    fn dma_start(&mut self, ch: usize) {
        let madr = self.dma.ch[ch].madr & 0x001F_FFFC;
        let bcr = self.dma.ch[ch].bcr;
        let chcr = self.dma.ch[ch].chcr;
        let dir = chcr & 1;
        let mode = (chcr >> 9) & 3;
        let mut final_madr = madr;

        match ch {
            2 => {
                final_madr = self.dma_gpu(madr, bcr, dir, mode);
            }
            3 => {
                // CD-ROM → RAM
                let words = Self::dma_words(bcr, mode);
                let mut addr = madr;
                for _ in 0..words {
                    let w = self.cdrom.read32_data();
                    self.write_ram32(addr, w);
                    addr = (addr.wrapping_add(4)) & 0x001F_FFFC;
                }
                final_madr = addr;
            }
            4 => {
                // SPU ↔ RAM
                let words = Self::dma_words(bcr, mode);
                let mut addr = madr;
                for _ in 0..words {
                    if dir == 0 {
                        let w = self.read_ram32(addr);
                        self.spu.dma_write(w);
                    } else {
                        let w = self.spu.dma_read();
                        self.write_ram32(addr, w);
                    }
                    addr = (addr.wrapping_add(4)) & 0x001F_FFFC;
                }
                final_madr = addr;
            }
            6 => {
                // OTC：反向链表清零
                let mut words = bcr & 0xFFFF;
                if words == 0 {
                    words = 0x10000;
                }
                let mut addr = madr;
                for i in 0..words {
                    let val = if i + 1 == words {
                        0x00FF_FFFF
                    } else {
                        addr.wrapping_sub(4) & 0x001F_FFFF
                    };
                    self.write_ram32(addr, val);
                    addr = addr.wrapping_sub(4) & 0x001F_FFFC;
                }
                final_madr = addr;
            }
            _ => {}
        }

        self.dma.ch[ch].madr = final_madr & 0x00FF_FFFF;
        self.dma.ch[ch].chcr &= !(1 << 24);
        self.dma.dicr |= 1 << (16 + ch);
        self.dma_update_irq();
    }

    fn dma_gpu(&mut self, madr: u32, bcr: u32, dir: u32, mode: u32) -> u32 {
        let mut addr = madr;
        if mode == 2 {
            // 链表模式
            let mut guard = 0u32;
            loop {
                let header = self.read_ram32(addr);
                let count = header >> 24;
                let mut a = addr.wrapping_add(4) & 0x001F_FFFC;
                for _ in 0..count {
                    if dir == 0 {
                        let w = self.read_ram32(a);
                        self.gpu.write_gp0(w);
                    } else {
                        let w = self.gpu.read_gp0();
                        self.write_ram32(a, w);
                    }
                    a = a.wrapping_add(4) & 0x001F_FFFC;
                }
                let next = header & 0x00FF_FFFF;
                guard += 1;
                if next == 0x00FF_FFFF || guard > 0x20000 {
                    addr = a;
                    break;
                }
                addr = next & 0x001F_FFFC;
            }
        } else {
            let words = Self::dma_words(bcr, mode);
            for _ in 0..words {
                if dir == 0 {
                    let w = self.read_ram32(addr);
                    self.gpu.write_gp0(w);
                } else {
                    let w = self.gpu.read_gp0();
                    self.write_ram32(addr, w);
                }
                addr = addr.wrapping_add(4) & 0x001F_FFFC;
            }
        }
        addr
    }

    // ------------------------------------------------------------------
    // HLE BIOS
    // ------------------------------------------------------------------

    fn read_cstring(&mut self, addr: u32, max: usize) -> String {
        let mut bytes = Vec::new();
        for i in 0..max {
            let b = self.read8(addr.wrapping_add(i as u32));
            if b == 0 {
                break;
            }
            bytes.push(b);
        }
        String::from_utf8_lossy(&bytes).to_string()
    }

    fn hle_bios_impl(&mut self, vector: u32, cpu: &mut Cpu) -> bool {
        let func = cpu.reg(9);
        let a0 = cpu.reg(4);
        let a1 = cpu.reg(5);
        let a2 = cpu.reg(6);
        let a3 = cpu.reg(7);
        let ret = match vector {
            0xA0 => self.hle_a0(func, cpu, a0, a1, a2, a3),
            0xB0 => self.hle_b0(func, a0, a1, a2, a3),
            0xC0 => self.hle_c0(func, a0, a1, a2, a3),
            _ => 0,
        };
        cpu.set_reg(2, ret);
        true
    }

    fn hle_a0(&mut self, func: u32, cpu: &mut Cpu, a0: u32, a1: u32, a2: u32, _a3: u32) -> u32 {
        match func {
            0x00 => self.hle_open(a0, a1),
            0x01 => self.hle_lseek(a0, a1 as i32, a2),
            0x02 => self.hle_read(a0, a1, a2),
            0x03 => self.hle_write(a0, a1, a2),
            0x04 => {
                self.hle_close(a0);
                0
            }
            0x05 => 0,
            0x06 => {
                cpu.halted = true;
                0
            }
            0x07 => 0,
            0x08 => 0xFFFF_FFFF,
            0x09 => {
                self.output.push((a0 & 0xFF) as u8);
                0
            }
            0x0A => 0,
            0x0B => {
                let s = self.read_cstring(a0, 4096);
                self.output.extend_from_slice(s.as_bytes());
                s.len() as u32
            }
            0x13 => 0,
            0x14 => 0,
            0x2A => {
                // memcpy(dst, src, len)（部分 libc 版本走 BIOS）
                let len = a2 as usize;
                for i in 0..len {
                    let b = self.read8(a1.wrapping_add(i as u32));
                    self.write8(a0.wrapping_add(i as u32), b);
                }
                a0
            }
            0x2B => {
                // memset(dst, c, len)
                let c = (a1 & 0xFF) as u8;
                let len = a2 as usize;
                for i in 0..len {
                    self.write8(a0.wrapping_add(i as u32), c);
                }
                a0
            }
            0x2C => {
                // memmove(dst, src, len)
                let len = a2 as usize;
                let mut tmp = Vec::with_capacity(len.min(1 << 20));
                for i in 0..len {
                    tmp.push(self.read8(a1.wrapping_add(i as u32)));
                }
                for (i, b) in tmp.into_iter().enumerate() {
                    self.write8(a0.wrapping_add(i as u32), b);
                }
                a0
            }
            0x2D => {
                // memcmp(a, b, len)
                let len = a2 as usize;
                for i in 0..len {
                    let x = self.read8(a0.wrapping_add(i as u32));
                    let y = self.read8(a1.wrapping_add(i as u32));
                    if x != y {
                        return (x as i32 - y as i32) as u32;
                    }
                }
                0
            }
            0x2E => {
                // memchr(ptr, c, len)
                let c = (a1 & 0xFF) as u8;
                let len = a2 as usize;
                for i in 0..len {
                    if self.read8(a0.wrapping_add(i as u32)) == c {
                        return a0.wrapping_add(i as u32);
                    }
                }
                0
            }
            0x2F => {
                // bzero(ptr, len)
                let len = a1 as usize;
                for i in 0..len {
                    self.write8(a0.wrapping_add(i as u32), 0);
                }
                0
            }
            0x39 => 0, // InitHeap
            0x3C => {
                // putchar(c)
                self.output.push((a0 & 0xFF) as u8);
                a0 & 0xFF
            }
            0x3D => {
                // getchar / 未使用：返回 0xFFFF_FFFF
                0xFFFF_FFFF
            }
            0x3E => {
                // puts(s)
                let s = self.read_cstring(a0, 4096);
                self.output.extend_from_slice(s.as_bytes());
                s.len() as u32
            }
            0x3F => self.hle_printf(cpu, a0),
            0x44 => 0, // FlushCache
            _ => 0,
        }
    }

    fn hle_b0(&mut self, func: u32, a0: u32, a1: u32, _a2: u32, _a3: u32) -> u32 {
        match func {
            0x08 => 1, // OpenEvent → 事件 ID
            0x09 => 1, // EnableEvent
            0x0A => 1, // DisableEvent
            0x0B => 0, // TestEvent
            0x0C => 1, // CloseEvent
            0x0D => 1, // WaitEvent（立即返回，避免无事件系统时卡死）
            0x17 => 0, // ReturnFromException
            0x18 | 0x19 => 0,
            0x32 => 0, // ChangeClearPAD
            0x34 => {
                // InitPAD(buf1, buf2)
                self.joy.buf_addr = a0 & 0x001F_FFFF;
                self.joy.buf_addr2 = a1 & 0x001F_FFFF;
                self.joy.pad_enabled = false;
                1
            }
            0x35 => {
                self.joy.pad_enabled = true;
                1
            }
            0x36 => {
                self.joy.pad_enabled = false;
                1
            }
            _ => 0,
        }
    }

    fn hle_c0(&mut self, func: u32, _a0: u32, _a1: u32, _a2: u32, _a3: u32) -> u32 {
        match func {
            0x0A => 0, // ChangeClearRCnt：返回旧值 0
            _ => 0,
        }
    }

    fn next_printf_arg(&mut self, cpu: &Cpu, idx: &mut usize, stack_off: &mut u32) -> u32 {
        let v = if *idx < 3 {
            cpu.reg(5 + *idx)
        } else {
            let sp = cpu.reg(29);
            let v = self.read32(sp.wrapping_add(*stack_off));
            *stack_off = stack_off.wrapping_add(4);
            v
        };
        *idx += 1;
        v
    }

    fn hle_printf(&mut self, cpu: &mut Cpu, fmt_addr: u32) -> u32 {
        let fmt = self.read_cstring(fmt_addr, 4096);
        let mut out = String::new();
        let mut idx = 0usize;
        let mut stack_off = 16u32;
        let bytes = fmt.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] != b'%' {
                out.push(bytes[i] as char);
                i += 1;
                continue;
            }
            i += 1;
            if i >= bytes.len() {
                break;
            }
            if bytes[i] == b'%' {
                out.push('%');
                i += 1;
                continue;
            }
            // 解析标志 / 宽度 / 精度
            let mut zero_pad = false;
            let mut width = 0usize;
            let mut left = false;
            while i < bytes.len() {
                match bytes[i] {
                    b'0' => {
                        zero_pad = true;
                        i += 1;
                    }
                    b'-' => {
                        left = true;
                        i += 1;
                    }
                    b'+' | b' ' | b'#' => {
                        i += 1;
                    }
                    _ => break,
                }
            }
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                width = width * 10 + (bytes[i] - b'0') as usize;
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b'.' {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if i < bytes.len() && (bytes[i] == b'l' || bytes[i] == b'h') {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let spec = bytes[i];
            i += 1;
            let piece = match spec {
                b's' => {
                    let p = self.next_printf_arg(cpu, &mut idx, &mut stack_off);
                    self.read_cstring(p, 4096)
                }
                b'c' => {
                    let v = self.next_printf_arg(cpu, &mut idx, &mut stack_off);
                    ((v & 0xFF) as u8 as char).to_string()
                }
                b'd' | b'i' => {
                    let v = self.next_printf_arg(cpu, &mut idx, &mut stack_off) as i32;
                    v.to_string()
                }
                b'u' => {
                    let v = self.next_printf_arg(cpu, &mut idx, &mut stack_off);
                    v.to_string()
                }
                b'x' => {
                    let v = self.next_printf_arg(cpu, &mut idx, &mut stack_off);
                    format!("{:x}", v)
                }
                b'X' => {
                    let v = self.next_printf_arg(cpu, &mut idx, &mut stack_off);
                    format!("{:X}", v)
                }
                b'p' => {
                    let v = self.next_printf_arg(cpu, &mut idx, &mut stack_off);
                    format!("{:08x}", v)
                }
                _ => String::new(),
            };
            if width > piece.len() {
                let pad = width - piece.len();
                if left {
                    out.push_str(&piece);
                    out.extend(std::iter::repeat(' ').take(pad));
                } else {
                    let ch = if zero_pad { '0' } else { ' ' };
                    out.extend(std::iter::repeat(ch).take(pad));
                    out.push_str(&piece);
                }
            } else {
                out.push_str(&piece);
            }
        }
        let len = out.len() as u32;
        self.output.extend_from_slice(out.as_bytes());
        len
    }

    fn hle_open(&mut self, path_addr: u32, _flags: u32) -> u32 {
        let raw = self.read_cstring(path_addr, 512);
        let mut p = raw.trim().to_string();
        if let Some(rest) = p.strip_prefix("cdrom:") {
            p = rest.to_string();
        }
        let p = p.trim_start_matches(['\\', '/']);
        let p = p.trim_end_matches(";1");
        if p.is_empty() {
            return 0xFFFF_FFFF;
        }
        let data = match self.cdrom.disc.as_ref().and_then(|d| d.read_file(p)) {
            Some(d) => d,
            None => return 0xFFFF_FFFF,
        };
        self.files.push(Some(FileHandle { data, pos: 0 }));
        (self.files.len() - 1) as u32 + 3
    }

    fn hle_lseek(&mut self, fd: u32, offset: i32, whence: u32) -> u32 {
        if fd < 3 {
            return 0xFFFF_FFFF;
        }
        let idx = (fd - 3) as usize;
        let Some(Some(f)) = self.files.get_mut(idx) else {
            return 0xFFFF_FFFF;
        };
        let base = match whence {
            1 => f.pos as i64,
            2 => f.data.len() as i64,
            _ => 0,
        };
        let np = (base + offset as i64).clamp(0, f.data.len() as i64);
        f.pos = np as usize;
        f.pos as u32
    }

    fn hle_read(&mut self, fd: u32, buf: u32, len: u32) -> u32 {
        if fd < 3 {
            return 0;
        }
        let idx = (fd - 3) as usize;
        let data = {
            let Some(Some(f)) = self.files.get_mut(idx) else {
                return 0;
            };
            let n = (len as usize).min(f.data.len().saturating_sub(f.pos));
            let d = f.data[f.pos..f.pos + n].to_vec();
            f.pos += n;
            d
        };
        for (i, b) in data.iter().enumerate() {
            self.write8(buf.wrapping_add(i as u32), *b);
        }
        data.len() as u32
    }

    fn hle_write(&mut self, fd: u32, buf: u32, len: u32) -> u32 {
        if fd <= 2 {
            for i in 0..len {
                let b = self.read8(buf.wrapping_add(i));
                self.output.push(b);
            }
        }
        len
    }

    fn hle_close(&mut self, fd: u32) {
        if fd >= 3 {
            let idx = (fd - 3) as usize;
            if let Some(slot) = self.files.get_mut(idx) {
                *slot = None;
            }
        }
    }

    // ------------------------------------------------------------------
    // 每周期推进
    // ------------------------------------------------------------------

    fn tick(&mut self, cycles: u32) {
        for i in 0..3 {
            let src = (self.timers[i].mode >> 8) & 3;
            let div = if i == 2 && src < 2 { 8 } else { 1 };
            self.timers[i].frac += cycles;
            let inc = self.timers[i].frac / div;
            self.timers[i].frac %= div;
            if inc == 0 {
                continue;
            }
            let old = self.timers[i].counter & 0xFFFF;
            let target = self.timers[i].target & 0xFFFF;
            let target_eff = if target == 0 { 0x10000 } else { target };
            let new = old + inc;
            let hit = old < target_eff && new >= target_eff;
            let mut newc = new;
            if hit && ((self.timers[i].mode & 0x08) != 0 || (self.timers[i].mode & 0x20) != 0) {
                newc = new - target_eff;
            }
            self.timers[i].counter = newc & 0xFFFF;
            if hit && (self.timers[i].mode & 0x10) != 0 {
                if !self.timers[i].irq {
                    self.timers[i].irq = true;
                    self.irq_stat |= 1 << (4 + i);
                } else if (self.timers[i].mode & 0x20) != 0 {
                    // 重复中断
                    self.irq_stat |= 1 << (4 + i);
                }
            }
        }
        if self.cdrom.irq_line() {
            self.irq_stat |= 1 << 2;
        }
        if self.gpu.irq_pending() {
            self.irq_stat |= 1 << 1;
        }
        if self.spu.irq {
            self.irq_stat |= 1 << 9;
        }
        if (self.dma.dicr & 0x8000_0000) != 0 {
            self.irq_stat |= 1 << 3;
        }
    }
}

fn pad_word(buttons: u32) -> u16 {
    let mut w = 0xFFFFu16;
    let clear = |w: &mut u16, bit: u32, mask: u32| {
        if buttons & mask != 0 {
            *w &= !(1u16 << bit);
        }
    };
    clear(&mut w, 0, button::SELECT);
    clear(&mut w, 1, button::L3);
    clear(&mut w, 2, button::R3);
    clear(&mut w, 3, button::START);
    clear(&mut w, 4, button::UP);
    clear(&mut w, 5, button::RIGHT);
    clear(&mut w, 6, button::DOWN);
    clear(&mut w, 7, button::LEFT);
    clear(&mut w, 8, button::L2);
    clear(&mut w, 9, button::R2);
    clear(&mut w, 10, button::L1);
    clear(&mut w, 11, button::R1);
    clear(&mut w, 12, button::Y); // △
    clear(&mut w, 13, button::B); // ○
    clear(&mut w, 14, button::A); // ✕
    clear(&mut w, 15, button::X); // □
    w
}

impl Bus for BusState {
    fn read8(&mut self, addr: u32) -> u8 {
        BusState::read8(self, addr)
    }
    fn read16(&mut self, addr: u32) -> u16 {
        BusState::read16(self, addr)
    }
    fn read32(&mut self, addr: u32) -> u32 {
        BusState::read32(self, addr)
    }
    fn write8(&mut self, addr: u32, val: u8) {
        BusState::write8(self, addr, val)
    }
    fn write16(&mut self, addr: u32, val: u16) {
        BusState::write16(self, addr, val)
    }
    fn write32(&mut self, addr: u32, val: u32) {
        BusState::write32(self, addr, val)
    }
    fn irq_line(&self) -> bool {
        (self.irq_stat & self.irq_mask) != 0
    }
    fn hle_bios(&mut self, vector: u32, cpu: &mut Cpu) -> bool {
        self.hle_bios_impl(vector, cpu)
    }
    fn hle_exception(&mut self, cpu: &mut Cpu) -> bool {
        let code = (cpu.cop0.cause >> 2) & 0x1F;
        if code == 0 {
            // 硬件中断：清除所有已挂起且已使能的中断位
            let pending = self.irq_stat & self.irq_mask;
            self.irq_stat &= !pending;
        } else {
            // 其他异常（syscall / break 等）：跳过异常指令
            cpu.cop0.epc = cpu.cop0.epc.wrapping_add(4);
        }
        let epc = cpu.cop0.epc;
        cpu.pc = epc;
        cpu.next_pc = epc.wrapping_add(4);
        cpu.in_delay_slot = false;
        true
    }
}

/// PS1 整机：CPU + 总线。
pub struct System {
    pub cpu: Cpu,
    pub bus: BusState,
}

impl Default for System {
    fn default() -> Self {
        Self::new()
    }
}

impl System {
    pub fn new() -> Self {
        Self { cpu: Cpu::new(), bus: BusState::new() }
    }

    pub fn load_exe(&mut self, data: &[u8]) -> Result<(), CoreError> {
        self.bus.load_exe(data)?;
        self.reset_cpu();
        Ok(())
    }

    pub fn load_disc(&mut self, data: Vec<u8>) -> Result<(), CoreError> {
        self.bus.load_disc(data)?;
        self.reset_cpu();
        Ok(())
    }

    fn reset_cpu(&mut self) {
        self.cpu.reset(self.bus.entry_pc);
        self.cpu.regs[28] = self.bus.entry_gp;
        self.cpu.regs[29] = self.bus.entry_sp;
        self.cpu.regs[30] = self.bus.entry_sp;
    }

    /// 复位（保留已载入的 EXE 内存内容？清空 RAM 后重新载入由上层负责；
    /// 这里复位 CPU 与外设寄存器，保留 RAM 中的可执行镜像以便从入口重新开始）。
    pub fn reset(&mut self) {
        self.cpu.reset(self.bus.entry_pc);
        self.cpu.regs[28] = self.bus.entry_gp;
        self.cpu.regs[29] = self.bus.entry_sp;
        self.cpu.regs[30] = self.bus.entry_sp;
        let ram_backup = std::mem::take(&mut self.bus.ram);
        self.bus.reset_state();
        self.bus.ram = ram_backup;
    }

    pub fn step_cpu(&mut self) {
        if self.cpu.halted {
            return;
        }
        let before = self.cpu.cycles;
        self.cpu.step(&mut self.bus);
        let delta = (self.cpu.cycles - before) as u32;
        if delta > 0 {
            self.bus.tick(delta);
        }
    }

    pub fn run_frame(&mut self, buttons: &[u32; 4]) {
        self.bus.buttons = *buttons;
        let start = self.cpu.cycles;
        while !self.cpu.halted && self.cpu.cycles - start < CYCLES_PER_FRAME {
            self.step_cpu();
        }
        self.bus.frame_count += 1;
        self.bus.irq_stat |= 1 << 0; // VBLANK
        if self.bus.joy.pad_enabled {
            self.bus.update_pad_buffer();
        }
        self.bus.spu.render_frames(AUDIO_FRAMES_PER_FRAME);
    }

    pub fn take_audio(&mut self, out: &mut Vec<i16>) {
        self.bus.spu.drain_audio(out);
    }

    pub fn save_state(&mut self) -> Result<Vec<u8>, CoreError> {
        let mut w = StateWriter::new();
        w.bytes(b"CPS1");
        w.u32(1);
        // CPU
        for r in self.cpu.regs {
            w.u32(r);
        }
        w.u32(self.cpu.hi);
        w.u32(self.cpu.lo);
        w.u32(self.cpu.pc);
        w.u32(self.cpu.next_pc);
        w.u64(self.cpu.cycles);
        w.bool(self.cpu.in_delay_slot);
        w.bool(self.cpu.halted);
        w.u32(self.cpu.cop0.bpc);
        w.u32(self.cpu.cop0.bda);
        w.u32(self.cpu.cop0.jump);
        w.u32(self.cpu.cop0.dcic);
        w.u32(self.cpu.cop0.badvaddr);
        w.u32(self.cpu.cop0.sr);
        w.u32(self.cpu.cop0.cause);
        w.u32(self.cpu.cop0.epc);
        w.u32(self.cpu.cop0.prid);
        self.cpu.gte.save(&mut w);
        // 总线
        w.bytes(&self.bus.ram);
        w.bytes(&self.bus.scratch);
        w.u32(self.bus.irq_stat);
        w.u32(self.bus.irq_mask);
        for t in &self.bus.timers {
            w.u32(t.counter);
            w.u32(t.target);
            w.u32(t.mode);
            w.bool(t.irq);
            w.u32(t.frac);
        }
        for c in &self.bus.dma.ch {
            w.u32(c.madr);
            w.u32(c.bcr);
            w.u32(c.chcr);
        }
        w.u32(self.bus.dma.dpcr);
        w.u32(self.bus.dma.dicr);
        w.u32(self.bus.ram_size);
        w.u32(self.bus.cache_control);
        for m in self.bus.mem_ctrl {
            w.u32(m);
        }
        w.u32(self.bus.joy.mode);
        w.u32(self.bus.joy.ctrl);
        w.u32(self.bus.joy.baud);
        w.u32(self.bus.joy.buf_addr);
        w.u32(self.bus.joy.buf_addr2);
        w.bool(self.bus.joy.pad_enabled);
        w.u8(self.bus.joy.state);
        w.u32(self.bus.joy.rx.len() as u32);
        for b in &self.bus.joy.rx {
            w.u8(*b);
        }
        w.u32(self.bus.joy.pending.len() as u32);
        for b in &self.bus.joy.pending {
            w.u8(*b);
        }
        w.u32(self.bus.entry_pc);
        w.u32(self.bus.entry_gp);
        w.u32(self.bus.entry_sp);
        w.u64(self.bus.frame_count);
        self.bus.gpu.save(&mut w);
        self.bus.spu.save(&mut w);
        self.bus.cdrom.save(&mut w);
        Ok(w.into_inner())
    }

    pub fn load_state(&mut self, data: &[u8]) -> Result<(), CoreError> {
        let mut r = StateReader::new(data);
        let magic = r.bytes(4)?;
        if magic != b"CPS1" {
            return Err(CoreError::InvalidState("PS 存档标识不匹配".into()));
        }
        let version = r.u32()?;
        if version != 1 {
            return Err(CoreError::InvalidState(format!("不支持的 PS 存档版本 {version}")));
        }
        for reg in self.cpu.regs.iter_mut() {
            *reg = r.u32()?;
        }
        self.cpu.hi = r.u32()?;
        self.cpu.lo = r.u32()?;
        self.cpu.pc = r.u32()?;
        self.cpu.next_pc = r.u32()?;
        self.cpu.cycles = r.u64()?;
        self.cpu.in_delay_slot = r.bool()?;
        self.cpu.halted = r.bool()?;
        self.cpu.cop0.bpc = r.u32()?;
        self.cpu.cop0.bda = r.u32()?;
        self.cpu.cop0.jump = r.u32()?;
        self.cpu.cop0.dcic = r.u32()?;
        self.cpu.cop0.badvaddr = r.u32()?;
        self.cpu.cop0.sr = r.u32()?;
        self.cpu.cop0.cause = r.u32()?;
        self.cpu.cop0.epc = r.u32()?;
        self.cpu.cop0.prid = r.u32()?;
        self.cpu.gte.load(&mut r)?;
        let ram = r.bytes(self.bus.ram.len())?;
        self.bus.ram.copy_from_slice(ram);
        let scratch = r.bytes(1024)?;
        self.bus.scratch.copy_from_slice(scratch);
        self.bus.irq_stat = r.u32()?;
        self.bus.irq_mask = r.u32()?;
        for t in self.bus.timers.iter_mut() {
            t.counter = r.u32()?;
            t.target = r.u32()?;
            t.mode = r.u32()?;
            t.irq = r.bool()?;
            t.frac = r.u32()?;
        }
        for c in self.bus.dma.ch.iter_mut() {
            c.madr = r.u32()?;
            c.bcr = r.u32()?;
            c.chcr = r.u32()?;
        }
        self.bus.dma.dpcr = r.u32()?;
        self.bus.dma.dicr = r.u32()?;
        self.bus.ram_size = r.u32()?;
        self.bus.cache_control = r.u32()?;
        for m in self.bus.mem_ctrl.iter_mut() {
            *m = r.u32()?;
        }
        self.bus.joy.mode = r.u32()?;
        self.bus.joy.ctrl = r.u32()?;
        self.bus.joy.baud = r.u32()?;
        self.bus.joy.buf_addr = r.u32()?;
        self.bus.joy.buf_addr2 = r.u32()?;
        self.bus.joy.pad_enabled = r.bool()?;
        self.bus.joy.state = r.u8()?;
        let n = r.u32()? as usize;
        let bytes = r.bytes(n)?;
        self.bus.joy.rx.clear();
        self.bus.joy.rx.extend(bytes.iter().copied());
        let n = r.u32()? as usize;
        let bytes = r.bytes(n)?;
        self.bus.joy.pending.clear();
        self.bus.joy.pending.extend(bytes.iter().copied());
        self.bus.entry_pc = r.u32()?;
        self.bus.entry_gp = r.u32()?;
        self.bus.entry_sp = r.u32()?;
        self.bus.frame_count = r.u64()?;
        self.bus.gpu.load(&mut r)?;
        self.bus.spu.load(&mut r)?;
        self.bus.cdrom.load(&mut r)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_exe(code: &[u32], entry: u32) -> Vec<u8> {
        let mut exe = vec![0u8; 0x800];
        exe[0..8].copy_from_slice(b"PS-X EXE");
        exe[0x10..0x14].copy_from_slice(&entry.to_le_bytes());
        exe[0x14..0x18].copy_from_slice(&0x8010_0000u32.to_le_bytes());
        exe[0x18..0x1C].copy_from_slice(&entry.to_le_bytes());
        exe[0x1C..0x20].copy_from_slice(&((code.len() * 4) as u32).to_le_bytes());
        exe[0x30..0x34].copy_from_slice(&0x801F_FF00u32.to_le_bytes());
        for c in code {
            exe.extend_from_slice(&c.to_le_bytes());
        }
        exe
    }

    #[test]
    fn memory_map_ram_scratch_bios() {
        let mut sys = System::new();
        sys.bus.write32(0x0000_1000, 0x1234_5678);
        assert_eq!(sys.bus.read32(0x8000_1000), 0x1234_5678);
        assert_eq!(sys.bus.read32(0xA000_1000), 0x1234_5678);
        assert_eq!(sys.bus.read16(0x0000_1002), 0x1234);
        sys.bus.write8(0x1F80_0010, 0xAB);
        assert_eq!(sys.bus.read8(0x1F80_0010), 0xAB);
        sys.bus.bios[0x100] = 0x5A;
        assert_eq!(sys.bus.read8(0xBFC0_0100), 0x5A);
        // 写 BIOS 无效
        sys.bus.write8(0xBFC0_0100, 0x11);
        assert_eq!(sys.bus.read8(0xBFC0_0100), 0x5A);
    }

    #[test]
    fn irq_stat_mask_and_ack() {
        let mut sys = System::new();
        sys.bus.write32(0x1F80_1074, 1); // 允许 VBLANK
        sys.bus.irq_stat |= 1; // 硬件置位 I_STAT bit0
        assert!(sys.bus.irq_line());
        assert_eq!(sys.bus.read32(0x1F80_1070) & 1, 1);
        sys.bus.write32(0x1F80_1070, 1); // 写 1 清除
        assert!(!sys.bus.irq_line());
    }

    #[test]
    fn timer_irq_on_target() {
        let mut sys = System::new();
        // Timer 0：mode = 0x10 (irq on target) | 0x08 (reset on target)
        sys.bus.write32(0x1F80_1108, 10); // target = 10
        sys.bus.write32(0x1F80_1104, 0x18);
        sys.bus.tick(9);
        assert_eq!(sys.bus.irq_stat & (1 << 4), 0);
        sys.bus.tick(1);
        assert_ne!(sys.bus.irq_stat & (1 << 4), 0);
        assert!(sys.bus.timers[0].counter < 10);
    }

    #[test]
    fn hle_putchar_and_exe_run() {
        let mut sys = System::new();
        // addiu a0, r0, 'H' ; addiu t1, r0, 0x3C ; jal 0xA0 ; nop ; ...
        let code = [
            0x2404_0048, // addiu a0, zero, 'H'
            0x2409_003C, // addiu t1, zero, 0x3C (putchar)
            0x0C00_0028, // jal 0x800000A0
            0x0000_0000, // nop
            0x1000_FFFF, // b -1 (loop)
            0x0000_0000,
        ];
        let exe = make_exe(&code, 0x8001_0000);
        sys.load_exe(&exe).unwrap();
        for _ in 0..10 {
            sys.step_cpu();
        }
        assert_eq!(sys.bus.output, b"H");
    }

    #[test]
    fn joypad_sio_sequence() {
        let mut sys = System::new();
        sys.bus.buttons[0] = button::START | button::A;
        sys.bus.write32(0x1F80_1040, 0x01);
        assert_eq!(sys.bus.read32(0x1F80_1040) & 0xFF, 0xFF);
        sys.bus.write32(0x1F80_1040, 0x42);
        assert_eq!(sys.bus.read32(0x1F80_1040) & 0xFF, 0x41);
        sys.bus.write32(0x1F80_1040, 0x00);
        assert_eq!(sys.bus.read32(0x1F80_1040) & 0xFF, 0x5A);
        sys.bus.write32(0x1F80_1040, 0x00);
        let lo = sys.bus.read32(0x1F80_1040) & 0xFF;
        sys.bus.write32(0x1F80_1040, 0x00);
        let hi = sys.bus.read32(0x1F80_1040) & 0xFF;
        let sw = lo | (hi << 8);
        // START(bit3) 与 Cross(bit14) 按下后对应位应为 0
        assert_eq!(sw & (1 << 3), 0);
        assert_eq!(sw & (1 << 14), 0);
        assert_ne!(sw & (1 << 4), 0);
    }

    #[test]
    fn gpu_vram_transfer_via_io_and_dma() {
        let mut sys = System::new();
        // 通过 IO 写 GP0 填充矩形：0x020000FF, xy=0, wh=0x00100010
        sys.bus.write32(0x1F80_1810, 0x0200_00FF);
        sys.bus.write32(0x1F80_1810, 0x0000_0000);
        sys.bus.write32(0x1F80_1810, 0x0010_0010);
        assert_eq!(sys.bus.gpu.vram[0] & 0x7FFF, 0x001F);
        // 启用显示并渲染
        sys.bus.write32(0x1F80_1814, 0x0300_0000);
        let mut fb = vec![0u32; 320 * 240];
        sys.bus.gpu.render(&mut fb);
        assert_ne!(fb[0] & 0xFF, 0);
    }

    #[test]
    fn save_load_state_roundtrip() {
        let mut sys = System::new();
        let code = [
            0x2402_1234, // addiu v0, zero, 0x1234
            0x2403_0001, // addiu v1, zero, 1
            0x0063_1821, // addu v1, v1, v1
            0x1000_FFFD, // b -3
            0x0000_0000,
        ];
        let exe = make_exe(&code, 0x8001_0000);
        sys.load_exe(&exe).unwrap();
        for _ in 0..3 {
            sys.step_cpu();
        }
        let saved = sys.save_state().unwrap();
        let reg2 = sys.cpu.reg(2);
        let pc = sys.cpu.pc;
        for _ in 0..10 {
            sys.step_cpu();
        }
        sys.load_state(&saved).unwrap();
        assert_eq!(sys.cpu.reg(2), reg2);
        assert_eq!(sys.cpu.pc, pc);
    }

    #[test]
    fn interrupt_handler_hle_returns_to_epc() {
        let mut sys = System::new();
        sys.bus.entry_pc = 0x8001_0000;
        sys.bus.ram[0x1_0000] = 0; // nop
        sys.cpu.reset(0x8001_0000);
        sys.cpu.cop0.sr = 0x0040_0401; // BEV, IM2, IE
        sys.bus.irq_mask = 1;
        sys.bus.irq_stat = 1;
        // 进入中断后跳到 0x80000080，被 HLE 异常处理接管并返回
        sys.step_cpu();
        assert_eq!(sys.cpu.last_exception, Some(0));
        sys.step_cpu();
        assert_eq!(sys.cpu.pc, 0x8001_0000);
        assert_eq!(sys.bus.irq_stat & 1, 0);
    }
}
