//! 卡带与 mapper。
//!
//! 支持 iNES（含 NES 2.0 头）格式；PRG ROM / CHR ROM（或 CHR RAM）/ PRG RAM。
//! 支持的 mapper：0 (NROM)、1 (MMC1)、2 (UxROM)、3 (CNROM)、4 (MMC3)、5 (MMC5)、
//! 7 (AxROM)、25 (VRC2/VRC4)、119 (TQROM)、140 (Jaleco JF-11/14)。

mod axrom;
mod cnrom;
mod jaleco140;
mod mmc1;
mod mmc3;
mod mmc5;
mod nrom;
pub mod patches;
mod tqrom;
mod uxrom;
mod vrc;

use corememo_core::{CoreError, StateReader, StateWriter};

pub use jaleco140::Jaleco140;
pub use mmc1::Mmc1;
pub use mmc3::Mmc3;
pub use mmc5::Mmc5;
pub use tqrom::TqRom;
pub use vrc::Vrc;

/// 名称表镜像方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mirroring {
    Horizontal,
    Vertical,
    SingleScreen0,
    SingleScreen1,
    FourScreen,
}

/// 将 bank 号回绕到 `0..count`（count 为 2 的幂时等价于位掩码）。
#[inline]
pub(crate) fn wrap_bank(bank: usize, count: usize) -> usize {
    if count == 0 {
        0
    } else if count.is_power_of_two() {
        bank & (count - 1)
    } else {
        bank % count
    }
}

#[derive(Clone)]
pub enum Mapper {
    Nrom,
    Mmc1(Mmc1),
    UxRom(uxrom::UxRom),
    CnRom(cnrom::CnRom),
    Mmc3(Mmc3),
    AxRom(axrom::AxRom),
    Mmc5(Mmc5),
    TqRom(TqRom),
    Vrc(Vrc),
    Jaleco140(Jaleco140),
}

#[derive(Clone)]
pub struct Cart {
    /// PRG ROM（16KB / 8KB 的整数倍）。
    pub prg: Vec<u8>,
    /// CHR ROM 或 CHR RAM。
    pub chr: Vec<u8>,
    pub chr_is_ram: bool,
    /// PRG RAM（`$6000-$7FFF`；MMC5 为 64KB，其余 8KB）。
    pub prg_ram: Vec<u8>,
    pub battery: bool,
    pub four_screen: bool,
    pub mapper: Mapper,
    /// iNES 头中给出的固定镜像方式（动态镜像的 mapper 会忽略它）。
    header_mirroring: Mirroring,
    pub mapper_number: u16,
}

impl Cart {
    /// 解析 iNES / NES 2.0 文件并构建卡带。
    pub fn from_ines(data: &[u8]) -> Result<Self, CoreError> {
        if data.len() < 16 || &data[0..4] != b"NES\x1a" {
            return Err(CoreError::InvalidRom("不是 iNES 文件（缺少 NES\\x1A 魔数）".into()));
        }
        let flags6 = data[6];
        let flags7 = data[7];
        let is_nes2 = (flags7 & 0x0C) == 0x08;
        let flags9 = data[9];
        let flags10 = data[10];

        let mut mapper_number = ((flags7 as u16) & 0xF0) | ((flags6 as u16) >> 4);
        if is_nes2 {
            mapper_number |= ((data[8] as u16) & 0x0F) << 8;
        }

        let header_mirroring = if flags6 & 0x08 != 0 {
            Mirroring::FourScreen
        } else if flags6 & 0x01 != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
        let four_screen = flags6 & 0x08 != 0;
        let battery = flags6 & 0x02 != 0;
        let has_trainer = flags6 & 0x04 != 0;

        // 制式检查：目前仅支持 NTSC。
        let is_pal = if is_nes2 {
            // NES 2.0: byte 12（data[12]）低 2 位为 TV 制式
            (flags10 & 0x03) == 1 || (flags10 & 0x03) == 3
        } else {
            flags9 & 0x01 != 0
        };
        if is_pal {
            return Err(CoreError::UnsupportedSystem("PAL / Dendy（当前仅支持 NTSC）".into()));
        }

        let mut prg_size = data[4] as usize * 16 * 1024;
        let mut chr_size = data[5] as usize * 8 * 1024;
        if is_nes2 {
            // NES 2.0 的指数形式（byte4 == 0 且高 4 位非零）不常见，这里按标准线性扩展处理。
            prg_size |= ((flags9 & 0x0F) as usize) << 8 << 14;
            chr_size |= ((flags9 >> 4) as usize) << 8 << 13;
        }

        let offset = 16 + if has_trainer { 512 } else { 0 };
        if prg_size == 0 {
            return Err(CoreError::InvalidRom("PRG ROM 大小为 0".into()));
        }
        if data.len() < offset + prg_size {
            return Err(CoreError::InvalidRom(format!(
                "文件长度不足：需要至少 {} 字节（PRG），实际 {} 字节",
                offset + prg_size,
                data.len()
            )));
        }
        let mut prg = data[offset..offset + prg_size].to_vec();
        // 应用兼容性补丁（按 PRG hash 精确匹配，见 cart/patches.rs）。
        patches::apply(&mut prg);

        // CHR：部分汉化 / 裁剪 ROM 的 CHR 数据被截断或头部 CHR 数量不准，
        // 这里按头部大小创建并以 0x00 填充缺失部分，而不是直接拒绝加载。
        let (chr, chr_is_ram) = if chr_size == 0 {
            (vec![0u8; 8192], true)
        } else {
            let mut chr = vec![0u8; chr_size];
            let start = offset + prg_size;
            let available = data.len().saturating_sub(start).min(chr_size);
            chr[..available].copy_from_slice(&data[start..start + available]);
            (chr, false)
        };

        let mapper = match mapper_number {
            0 => Mapper::Nrom,
            1 => Mapper::Mmc1(Mmc1::new()),
            2 => Mapper::UxRom(uxrom::UxRom::new()),
            3 => Mapper::CnRom(cnrom::CnRom::new()),
            4 => Mapper::Mmc3(Mmc3::new(header_mirroring)),
            5 => Mapper::Mmc5(Mmc5::new(header_mirroring, prg.len())),
            7 => Mapper::AxRom(axrom::AxRom::new()),
            25 => Mapper::Vrc(Vrc::new(header_mirroring)),
            119 => Mapper::TqRom(TqRom::new(header_mirroring)),
            140 => Mapper::Jaleco140(Jaleco140::new()),
            n => {
                return Err(CoreError::UnsupportedFeature(format!("mapper {n}")));
            }
        };

        let prg_ram_size = if matches!(mapper, Mapper::Mmc5(_)) { 64 * 1024 } else { 8 * 1024 };

        Ok(Self {
            prg,
            chr,
            chr_is_ram,
            prg_ram: vec![0u8; prg_ram_size],
            battery,
            four_screen,
            mapper,
            header_mirroring,
            mapper_number,
        })
    }

    /// 卡带是否带可保存的电池 SRAM（JF-11 等没有 PRG RAM 的板子即使头里置位也忽略）。
    pub fn has_battery(&self) -> bool {
        self.battery && !matches!(self.mapper, Mapper::Jaleco140(_))
    }

    /// CPU 读取 `$4020-$FFFF`（映射器区、PRG RAM、PRG ROM 与 MMC5 扩展寄存器）。
    pub fn cpu_read(&mut self, addr: u16) -> u8 {
        let Self { mapper, prg, prg_ram, .. } = self;
        match addr {
            0x5000..=0x5FFF => match mapper {
                Mapper::Mmc5(m) => m.read_register(addr),
                _ => 0,
            },
            0x6000..=0x7FFF => match mapper {
                Mapper::Mmc5(m) => m.prg_ram_read(addr, prg_ram),
                Mapper::Jaleco140(_) => 0,
                Mapper::Vrc(v) if !v.prg_ram_enabled() => 0,
                _ => prg_ram[(addr - 0x6000) as usize],
            },
            0x8000..=0xFFFF => {
                if let Mapper::Mmc5(m) = mapper {
                    m.prg_read(addr, prg, prg_ram)
                } else {
                    let off = match mapper {
                        Mapper::Nrom => nrom::prg_offset(addr, prg.len()),
                        Mapper::Mmc1(m) => m.prg_offset(addr, prg.len()),
                        Mapper::UxRom(m) => m.prg_offset(addr, prg.len()),
                        Mapper::CnRom(_) => nrom::prg_offset(addr, prg.len()),
                        Mapper::Mmc3(m) => m.prg_offset(addr, prg.len()),
                        Mapper::AxRom(m) => m.prg_offset(addr, prg.len()),
                        Mapper::TqRom(m) => m.prg_offset(addr, prg.len()),
                        Mapper::Vrc(m) => m.prg_offset(addr, prg.len()),
                        Mapper::Jaleco140(m) => m.prg_offset(addr, prg.len()),
                        Mapper::Mmc5(_) => 0,
                    };
                    prg[off % prg.len()]
                }
            }
            _ => 0,
        }
    }

    /// CPU 写入 `$4020-$FFFF`。
    pub fn cpu_write(&mut self, addr: u16, val: u8) {
        let Self { mapper, prg_ram, .. } = self;
        match addr {
            0x5000..=0x5FFF => {
                if let Mapper::Mmc5(m) = mapper {
                    m.write_register(addr, val);
                }
            }
            0x6000..=0x7FFF => match mapper {
                Mapper::Mmc5(m) => {
                    m.prg_ram_write(addr, val, prg_ram);
                }
                Mapper::Jaleco140(m) => m.write(val),
                Mapper::Vrc(v) => {
                    if v.prg_ram_enabled() {
                        prg_ram[(addr - 0x6000) as usize] = val;
                    }
                }
                _ => prg_ram[(addr - 0x6000) as usize] = val,
            },
            0x8000..=0xFFFF => match mapper {
                Mapper::Mmc5(m) => {
                    m.prg_write(addr, val, prg_ram);
                }
                Mapper::Nrom => {}
                Mapper::Mmc1(m) => m.write(addr, val),
                Mapper::UxRom(m) => m.write(addr, val),
                Mapper::CnRom(m) => m.write(addr, val),
                Mapper::Mmc3(m) => m.write(addr, val),
                Mapper::AxRom(m) => m.write(addr, val),
                Mapper::TqRom(m) => m.write(addr, val),
                Mapper::Vrc(m) => m.write(addr, val),
                Mapper::Jaleco140(_) => {}
            },
            _ => {}
        }
    }

    /// 调试 / 测试用：无副作用读取（不含 MMC5 的读清状态等副作用）。
    pub fn debug_read(&self, addr: u16) -> u8 {
        match addr {
            0x5000..=0x5FFF => match &self.mapper {
                Mapper::Mmc5(m) => match addr {
                    0x5205 => (m.multiplicand as u16 * m.multiplier as u16) as u8,
                    0x5206 => ((m.multiplicand as u16 * m.multiplier as u16) >> 8) as u8,
                    0x5C00..=0x5FFF if m.exram_mode >= 2 => m.exram[(addr & 0x3FF) as usize],
                    _ => 0,
                },
                _ => 0,
            },
            0x6000..=0x7FFF => match &self.mapper {
                Mapper::Mmc5(m) => m.prg_ram_read(addr, &self.prg_ram),
                Mapper::Jaleco140(_) => 0,
                Mapper::Vrc(v) if !v.prg_ram_enabled() => 0,
                _ => self.prg_ram[(addr - 0x6000) as usize],
            },
            0x8000..=0xFFFF => {
                if let Mapper::Mmc5(m) = &self.mapper {
                    m.prg_read(addr, &self.prg, &self.prg_ram)
                } else {
                    self.prg[self.prg_offset(addr)]
                }
            }
            _ => 0,
        }
    }

    fn prg_offset(&self, addr: u16) -> usize {
        let len = self.prg.len();
        let off = match &self.mapper {
            Mapper::Nrom => nrom::prg_offset(addr, len),
            Mapper::Mmc1(m) => m.prg_offset(addr, len),
            Mapper::UxRom(m) => m.prg_offset(addr, len),
            Mapper::CnRom(_) => nrom::prg_offset(addr, len),
            Mapper::Mmc3(m) => m.prg_offset(addr, len),
            Mapper::AxRom(m) => m.prg_offset(addr, len),
            Mapper::TqRom(m) => m.prg_offset(addr, len),
            Mapper::Vrc(m) => m.prg_offset(addr, len),
            Mapper::Jaleco140(m) => m.prg_offset(addr, len),
            Mapper::Mmc5(_) => 0,
        };
        off % len
    }

    /// PPU 读取 `$0000-$1FFF`（图案表，经由 mapper 的 CHR 映射）。
    /// 该入口用于 `$2007` 读取 / 调试；渲染取指使用 [`Cart::ppu_read_bg`] / [`Cart::ppu_read_sprite`]。
    pub fn ppu_read(&self, addr: u16) -> u8 {
        match &self.mapper {
            Mapper::TqRom(t) => t.read_chr(addr, &self.chr),
            Mapper::Mmc5(m) => {
                let (bank, size) = m.chr_bank(addr, true, false, None);
                let idx = (bank * size + (addr as usize & (size - 1))) % self.chr.len();
                self.chr[idx]
            }
            _ => {
                let off = self.chr_offset(addr);
                self.chr[off % self.chr.len()]
            }
        }
    }

    /// 背景取指（MMC5 需要知道是否为背景以及 8×16 精灵模式、扩展属性字节）。
    pub fn ppu_read_bg(&self, addr: u16, eight_by_sixteen: bool, ext_attr: Option<u8>) -> u8 {
        match &self.mapper {
            Mapper::Mmc5(m) => {
                let (bank, size) = m.chr_bank(addr, false, eight_by_sixteen, ext_attr);
                let idx = (bank * size + (addr as usize & (size - 1))) % self.chr.len();
                self.chr[idx]
            }
            _ => self.ppu_read(addr),
        }
    }

    /// 精灵取指。
    pub fn ppu_read_sprite(&self, addr: u16, eight_by_sixteen: bool) -> u8 {
        match &self.mapper {
            Mapper::Mmc5(m) => {
                let (bank, size) = m.chr_bank(addr, true, eight_by_sixteen, None);
                let idx = (bank * size + (addr as usize & (size - 1))) % self.chr.len();
                self.chr[idx]
            }
            _ => self.ppu_read(addr),
        }
    }

    /// PPU 写入 `$0000-$1FFF`（CHR RAM 或 TQROM 的 CHR RAM 银行生效）。
    pub fn ppu_write(&mut self, addr: u16, val: u8) {
        let Self { mapper, chr, chr_is_ram, .. } = self;
        match mapper {
            Mapper::TqRom(t) => {
                t.write_chr(addr, val);
            }
            Mapper::Mmc5(m) => {
                if *chr_is_ram {
                    let (bank, size) = m.chr_bank(addr, true, false, None);
                    let len = chr.len();
                    let idx = (bank * size + (addr as usize & (size - 1))) % len;
                    chr[idx] = val;
                }
            }
            Mapper::Nrom | Mapper::UxRom(_) | Mapper::AxRom(_) => {
                if *chr_is_ram {
                    let len = chr.len();
                    chr[(addr as usize) % len] = val;
                }
            }
            _ => {
                if *chr_is_ram {
                    let off = match mapper {
                        Mapper::Mmc1(m) => m.chr_offset(addr, chr.len()),
                        Mapper::CnRom(m) => m.chr_offset(addr, chr.len()),
                        Mapper::Mmc3(m) => m.chr_offset(addr, chr.len()),
                        Mapper::Vrc(m) => m.chr_offset(addr, chr.len()),
                        Mapper::Jaleco140(m) => m.chr_offset(addr, chr.len()),
                        _ => addr as usize,
                    };
                    let len = chr.len();
                    chr[off % len] = val;
                }
            }
        }
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let len = self.chr.len();
        let off = match &self.mapper {
            Mapper::Nrom | Mapper::UxRom(_) | Mapper::AxRom(_) | Mapper::Mmc5(_) => addr as usize,
            Mapper::Mmc1(m) => m.chr_offset(addr, len),
            Mapper::CnRom(m) => m.chr_offset(addr, len),
            Mapper::Mmc3(m) => m.chr_offset(addr, len),
            Mapper::TqRom(m) => m.mmc3.chr_offset(addr, len),
            Mapper::Vrc(m) => m.chr_offset(addr, len),
            Mapper::Jaleco140(m) => m.chr_offset(addr, len),
        };
        off % len
    }

    pub fn mirroring(&self) -> Mirroring {
        if self.four_screen {
            return Mirroring::FourScreen;
        }
        match &self.mapper {
            Mapper::Mmc1(m) => m.mirroring(),
            Mapper::Mmc3(m) => m.mirroring(),
            Mapper::TqRom(m) => m.mirroring(),
            Mapper::AxRom(m) => m.mirroring,
            Mapper::Vrc(m) => m.mirroring(),
            _ => self.header_mirroring,
        }
    }

    /// 名称表读取（`$2000-$3EFF`），MMC5 会按 `$5105` 映射到 CIRAM / ExRAM / Fill。
    pub fn nt_read(&self, addr: u16, vram: &[u8]) -> u8 {
        if let Mapper::Mmc5(m) = &self.mapper {
            return m.nt_read(addr, vram);
        }
        let idx = self.default_vram_index(addr, vram.len());
        vram[idx]
    }

    /// 名称表写入（`$2000-$3EFF`）。
    pub fn nt_write(&mut self, addr: u16, val: u8, vram: &mut [u8]) {
        if let Mapper::Mmc5(m) = &mut self.mapper {
            m.nt_write(addr, val, vram);
            return;
        }
        let idx = self.default_vram_index(addr, vram.len());
        vram[idx] = val;
    }

    fn default_vram_index(&self, addr: u16, vram_len: usize) -> usize {
        let a = (addr as usize) & 0x0FFF;
        let table = match self.mirroring() {
            Mirroring::Horizontal => (a >> 11) & 1,
            Mirroring::Vertical => (a >> 10) & 1,
            Mirroring::SingleScreen0 => 0,
            Mirroring::SingleScreen1 => 1,
            Mirroring::FourScreen => (a >> 10) & 3,
        };
        (table % (vram_len / 0x0400).max(1)) * 0x0400 + (a & 0x03FF)
    }

    /// MMC5 扩展属性：返回名称表位置（0x000..0x3FF）对应的 ExRAM 字节。
    pub fn mmc5_ext_attr(&self, nt_offset: u16) -> Option<u8> {
        match &self.mapper {
            Mapper::Mmc5(m) => m.ext_attr(nt_offset),
            _ => None,
        }
    }

    pub fn irq_line(&self) -> bool {
        match &self.mapper {
            Mapper::Mmc3(m) => m.irq_line(),
            Mapper::TqRom(m) => m.irq_line(),
            Mapper::Vrc(m) => m.irq_line(),
            Mapper::Mmc5(m) => m.irq_line(),
            _ => false,
        }
    }

    /// 每个可见扫描线结束时由外层调用（兼容旧接口，仅驱动 MMC3 类扫描线计数器）。
    pub fn scanline_clock(&mut self) {
        match &mut self.mapper {
            Mapper::Mmc3(m) => m.scanline_clock(),
            Mapper::TqRom(m) => m.scanline_clock(),
            _ => {}
        }
    }

    /// 每个渲染扫描线开始时由外层调用，并传入扫描线号。
    pub fn scanline_clock_at(&mut self, line: u16, _rendering: bool) {
        match &mut self.mapper {
            Mapper::Mmc3(m) => m.scanline_clock(),
            Mapper::TqRom(m) => m.scanline_clock(),
            Mapper::Mmc5(m) => m.on_scanline(line),
            _ => {}
        }
    }

    /// 每个 CPU 周期调用一次（驱动 VRC 系列的 CPU 周期 IRQ）。
    pub fn clock_cpu(&mut self) {
        if let Mapper::Vrc(m) = &mut self.mapper {
            m.clock_cpu();
        }
    }

    /// 通知渲染开关状态（MMC5 的 in-frame 标志等）。
    pub fn set_rendering(&mut self, on: bool) {
        if let Mapper::Mmc5(m) = &mut self.mapper {
            m.set_rendering(on);
        }
    }

    /// 写入即时存档：mapper 寄存器、PRG RAM、CHR RAM。
    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.prg_ram);
        w.bool(self.chr_is_ram);
        if self.chr_is_ram {
            w.bytes(&self.chr);
        }
        match &self.mapper {
            Mapper::Nrom => {
                w.u8(0);
            }
            Mapper::Mmc1(m) => {
                w.u8(1);
                m.save_state(w);
            }
            Mapper::UxRom(m) => {
                w.u8(2);
                w.u8(m.bank);
            }
            Mapper::CnRom(m) => {
                w.u8(3);
                w.u8(m.bank);
            }
            Mapper::Mmc3(m) => {
                w.u8(4);
                m.save_state(w);
            }
            Mapper::Mmc5(m) => {
                w.u8(5);
                m.save_state(w);
            }
            Mapper::AxRom(m) => {
                w.u8(7);
                w.u8(m.bank);
                w.u8(m.mirroring as u8);
            }
            Mapper::Vrc(m) => {
                w.u8(25);
                m.save_state(w);
            }
            Mapper::TqRom(m) => {
                w.u8(119);
                m.save_state(w);
            }
            Mapper::Jaleco140(m) => {
                w.u8(140);
                m.save_state(w);
            }
        }
    }

    /// 从即时存档恢复（ROM 数据本身来自当前已载入的卡带）。
    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), CoreError> {
        let ram = r.bytes(self.prg_ram.len())?;
        self.prg_ram.copy_from_slice(ram);
        let chr_is_ram = r.bool()?;
        if chr_is_ram != self.chr_is_ram {
            return Err(CoreError::InvalidState("chr ram type mismatch".into()));
        }
        if chr_is_ram {
            let chr = r.bytes(self.chr.len())?;
            self.chr.copy_from_slice(chr);
        }
        let kind = r.u8()?;
        let ok = match (&mut self.mapper, kind) {
            (Mapper::Nrom, 0) => true,
            (Mapper::Mmc1(m), 1) => {
                m.load_state(r)?;
                true
            }
            (Mapper::UxRom(m), 2) => {
                m.bank = r.u8()?;
                true
            }
            (Mapper::CnRom(m), 3) => {
                m.bank = r.u8()?;
                true
            }
            (Mapper::Mmc3(m), 4) => {
                m.load_state(r)?;
                true
            }
            (Mapper::Mmc5(m), 5) => {
                m.load_state(r)?;
                true
            }
            (Mapper::AxRom(m), 7) => {
                m.bank = r.u8()?;
                let mir = r.u8()?;
                m.mirroring = if mir == Mirroring::SingleScreen1 as u8 {
                    Mirroring::SingleScreen1
                } else {
                    Mirroring::SingleScreen0
                };
                true
            }
            (Mapper::Vrc(m), 25) => {
                m.load_state(r)?;
                true
            }
            (Mapper::TqRom(m), 119) => {
                m.load_state(r)?;
                true
            }
            (Mapper::Jaleco140(m), 140) => {
                m.load_state(r)?;
                true
            }
            _ => false,
        };
        if !ok {
            return Err(CoreError::InvalidState("mapper type mismatch".into()));
        }
        Ok(())
    }
}
