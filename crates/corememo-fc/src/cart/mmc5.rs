//! Mapper 5：MMC5（ExROM）。
//!
//! 实现目标游戏所需的主要功能：
//! * PRG 模式 0–3（32KB / 16KB×2 / 16KB+8KB×2 / 8KB×4）与 `$6000-$7FFF` PRG RAM 银行、写保护
//! * CHR 模式 0–3（8/4/2/1KB），A/B 两组寄存器（8×16 精灵时 B 组用于背景），`$5130` 高位
//! * `$5105` 名称表映射（CIRAM A/B、ExRAM、Fill 模式）与 `$5106/$5107` 填充
//! * ExRAM（1KB）：模式 2/3 可作普通 RAM；模式 1 为扩展属性（每图块调色板 + 4KB CHR 银行）
//! * 扫描线 IRQ（`$5203` 比较、`$5204` 使能/状态）、硬件 8×8 乘法器（`$5205/$5206`）
//!
//! 未实现：扩展音源（`$5000-$5015`）、垂直分屏（`$5200-$5202` 仅存寄存器）。

use super::Mirroring;
use crate::cart::wrap_bank;
use corememo_core::{CoreError, StateReader, StateWriter};

const EXRAM_SIZE: usize = 1024;

/// MMC5 名称表映射中某个位置的来源。
enum PrgTarget {
    Rom(usize),
    Ram { bank: usize, extra: usize },
}

#[derive(Clone)]
pub struct Mmc5 {
    pub prg_mode: u8,
    pub chr_mode: u8,
    pub prg_ram_protect_1: u8,
    pub prg_ram_protect_2: u8,
    pub exram_mode: u8,
    pub nametable_mapping: u8,
    pub fill_tile: u8,
    pub fill_color: u8,
    pub prg_ram_bank: u8,
    /// `$5114..=$5117`
    pub prg_banks: [u8; 4],
    /// A 组 CHR 银行（已锁存 `$5130` 高位）
    pub chr_a: [u16; 8],
    /// B 组 CHR 银行（8×16 精灵时的背景）
    pub chr_b: [u16; 4],
    pub chr_upper: u8,
    pub split_mode: u8,
    pub split_scroll: u8,
    pub split_bank: u8,
    pub irq_compare: u8,
    pub irq_enabled: bool,
    pub irq_pending: bool,
    pub in_frame: bool,
    pub multiplicand: u8,
    pub multiplier: u8,
    pub exram: Vec<u8>,
    /// 最近写入的 CHR 银行寄存器组是否为 B（影响 `$2007` 读取）
    pub last_chr_set_b: bool,
}

impl Mmc5 {
    pub fn new(header_mirroring: Mirroring, prg_len: usize) -> Self {
        let last_bank = ((prg_len / 0x2000).max(1) - 1) as u8;
        let nt_mapping = match header_mirroring {
            Mirroring::Vertical => 0x44,
            Mirroring::Horizontal => 0x50,
            Mirroring::SingleScreen0 => 0x00,
            Mirroring::SingleScreen1 => 0x55,
            Mirroring::FourScreen => 0x50,
        };
        Self {
            prg_mode: 3,
            chr_mode: 0,
            prg_ram_protect_1: 0x02,
            prg_ram_protect_2: 0x01,
            exram_mode: 0,
            nametable_mapping: nt_mapping,
            fill_tile: 0,
            fill_color: 0,
            prg_ram_bank: 0,
            prg_banks: [0x80, 0x80, 0x80, last_bank],
            chr_a: [0; 8],
            chr_b: [0; 4],
            chr_upper: 0,
            split_mode: 0,
            split_scroll: 0,
            split_bank: 0,
            irq_compare: 0,
            irq_enabled: false,
            irq_pending: false,
            in_frame: false,
            multiplicand: 0,
            multiplier: 0,
            exram: vec![0u8; EXRAM_SIZE],
            last_chr_set_b: false,
        }
    }

    // ------------------------------------------------------------------
    // CPU 寄存器 $5000-$5FFF
    // ------------------------------------------------------------------

    /// 写 `$5000-$5FFF` 内的 MMC5 寄存器。
    pub fn write_register(&mut self, addr: u16, val: u8) {
        match addr {
            0x5100 => self.prg_mode = val & 0x03,
            0x5101 => self.chr_mode = val & 0x03,
            0x5102 => self.prg_ram_protect_1 = val & 0x03,
            0x5103 => self.prg_ram_protect_2 = val & 0x03,
            0x5104 => self.exram_mode = val & 0x03,
            0x5105 => self.nametable_mapping = val,
            0x5106 => self.fill_tile = val,
            0x5107 => self.fill_color = val & 0x03,
            0x5113 => self.prg_ram_bank = val & 0x07,
            0x5114..=0x5117 => {
                self.prg_banks[(addr - 0x5114) as usize] = val;
            }
            0x5120..=0x5127 => {
                let i = (addr - 0x5120) as usize;
                self.chr_a[i] = ((self.chr_upper as u16) << 8) | val as u16;
                self.last_chr_set_b = false;
            }
            0x5128..=0x512B => {
                let i = (addr - 0x5128) as usize;
                self.chr_b[i] = ((self.chr_upper as u16) << 8) | val as u16;
                self.last_chr_set_b = true;
            }
            0x5130 => self.chr_upper = val & 0x03,
            0x5200 => self.split_mode = val,
            0x5201 => self.split_scroll = val,
            0x5202 => self.split_bank = val,
            0x5203 => self.irq_compare = val,
            0x5204 => {
                self.irq_enabled = val & 0x80 != 0;
                if !self.irq_enabled {
                    self.irq_pending = false;
                }
            }
            0x5205 => self.multiplicand = val,
            0x5206 => self.multiplier = val,
            0x5C00..=0x5FFF => {
                if self.exram_mode != 0x03 {
                    self.exram[(addr & 0x03FF) as usize] = val;
                }
            }
            _ => {}
        }
    }

    /// 读 `$5000-$5FFF` 内的 MMC5 寄存器；未映射的地址返回 0。
    pub fn read_register(&mut self, addr: u16) -> u8 {
        match addr {
            0x5015 => 0,
            0x5204 => {
                let v = (if self.irq_pending { 0x80 } else { 0 })
                    | (if self.in_frame { 0x40 } else { 0 });
                self.irq_pending = false;
                v
            }
            0x5205 => (self.multiplicand as u16 * self.multiplier as u16) as u8,
            0x5206 => ((self.multiplicand as u16 * self.multiplier as u16) >> 8) as u8,
            0x5C00..=0x5FFF => {
                if self.exram_mode >= 0x02 {
                    self.exram[(addr & 0x03FF) as usize]
                } else {
                    0
                }
            }
            _ => 0,
        }
    }

    // ------------------------------------------------------------------
    // PRG
    // ------------------------------------------------------------------

    pub fn prg_ram_writable(&self) -> bool {
        (self.prg_ram_protect_1 & 0x03) == 0x02 && (self.prg_ram_protect_2 & 0x03) == 0x01
    }

    fn prg_target(&self, addr: u16) -> PrgTarget {
        let slot = ((addr - 0x8000) >> 13) as usize;
        match self.prg_mode & 0x03 {
            0 => {
                let base = (self.prg_banks[3] & 0x7F) as usize & !3;
                PrgTarget::Rom(base + slot)
            }
            1 => {
                if slot < 2 {
                    let reg = self.prg_banks[1];
                    if reg & 0x80 == 0 {
                        PrgTarget::Ram { bank: (reg & 0x07) as usize, extra: slot }
                    } else {
                        PrgTarget::Rom(((reg & 0x7F) as usize & !1) + slot)
                    }
                } else {
                    let reg = self.prg_banks[3];
                    PrgTarget::Rom(((reg & 0x7F) as usize & !1) + (slot - 2))
                }
            }
            2 => {
                if slot < 2 {
                    let reg = self.prg_banks[1];
                    if reg & 0x80 == 0 {
                        PrgTarget::Ram { bank: (reg & 0x07) as usize, extra: slot }
                    } else {
                        PrgTarget::Rom(((reg & 0x7F) as usize & !1) + slot)
                    }
                } else if slot == 2 {
                    let reg = self.prg_banks[2];
                    if reg & 0x80 == 0 {
                        PrgTarget::Ram { bank: (reg & 0x07) as usize, extra: 0 }
                    } else {
                        PrgTarget::Rom((reg & 0x7F) as usize)
                    }
                } else {
                    PrgTarget::Rom((self.prg_banks[3] & 0x7F) as usize)
                }
            }
            _ => {
                let reg = self.prg_banks[slot];
                if slot < 3 && reg & 0x80 == 0 {
                    PrgTarget::Ram { bank: (reg & 0x07) as usize, extra: 0 }
                } else {
                    PrgTarget::Rom((reg & 0x7F) as usize)
                }
            }
        }
    }

    fn ram_offset(prg_ram: &[u8], bank: usize, extra: usize, addr: u16) -> usize {
        let banks = (prg_ram.len() / 0x2000).max(1);
        let page = wrap_bank(bank + extra, banks);
        (page * 0x2000 + (addr as usize & 0x1FFF)) % prg_ram.len().max(1)
    }

    fn rom_offset(prg: &[u8], page: usize, addr: u16) -> usize {
        let banks = (prg.len() / 0x2000).max(1);
        let page = wrap_bank(page, banks);
        (page * 0x2000 + (addr as usize & 0x1FFF)) % prg.len().max(1)
    }

    /// 读 `$6000-$7FFF`（固定窗口映射的 PRG RAM）。
    pub fn prg_ram_read(&self, addr: u16, prg_ram: &[u8]) -> u8 {
        let i = Self::ram_offset(prg_ram, self.prg_ram_bank as usize, 0, addr);
        prg_ram[i]
    }

    /// 写 `$6000-$7FFF`，返回是否写入成功（受写保护影响）。
    pub fn prg_ram_write(&mut self, addr: u16, val: u8, prg_ram: &mut [u8]) -> bool {
        if !self.prg_ram_writable() {
            return false;
        }
        let i = Self::ram_offset(prg_ram, self.prg_ram_bank as usize, 0, addr);
        prg_ram[i] = val;
        true
    }

    /// 读 `$8000-$FFFF`（PRG ROM 或经 `$5114-$5116` 映射的 PRG RAM）。
    pub fn prg_read(&self, addr: u16, prg: &[u8], prg_ram: &[u8]) -> u8 {
        match self.prg_target(addr) {
            PrgTarget::Rom(page) => prg[Self::rom_offset(prg, page, addr)],
            PrgTarget::Ram { bank, extra } => {
                let i = Self::ram_offset(prg_ram, bank, extra, addr);
                prg_ram[i]
            }
        }
    }

    /// 写 `$8000-$FFFF`：仅当窗口映射到 PRG RAM 且未写保护时写入。返回是否处理。
    pub fn prg_write(&mut self, addr: u16, val: u8, prg_ram: &mut [u8]) -> bool {
        if let PrgTarget::Ram { bank, extra } = self.prg_target(addr) {
            if !self.prg_ram_writable() {
                return true;
            }
            let i = Self::ram_offset(prg_ram, bank, extra, addr);
            prg_ram[i] = val;
        }
        true
    }

    // ------------------------------------------------------------------
    // 名称表映射与 ExRAM
    // ------------------------------------------------------------------

    fn nt_sel(&self, addr: u16) -> u8 {
        let quad = ((addr >> 10) & 0x03) as u8;
        (self.nametable_mapping >> (quad * 2)) & 0x03
    }

    pub fn nt_read(&self, addr: u16, vram: &[u8]) -> u8 {
        let off = (addr & 0x03FF) as usize;
        match self.nt_sel(addr) {
            0 => vram[off % vram.len().max(1)],
            1 => vram[(0x400 + off) % vram.len().max(1)],
            2 => {
                if self.exram_mode >= 0x02 {
                    0
                } else {
                    self.exram[off]
                }
            }
            _ => {
                if off < 0x3C0 {
                    self.fill_tile
                } else if self.exram_mode == 0x01 {
                    // 扩展属性模式下属性字节由 PPU 按图块从 ExRAM 取，此处值不被使用
                    0
                } else {
                    let a = self.fill_color & 0x03;
                    a | (a << 2) | (a << 4) | (a << 6)
                }
            }
        }
    }

    pub fn nt_write(&mut self, addr: u16, val: u8, vram: &mut [u8]) {
        let off = (addr & 0x03FF) as usize;
        match self.nt_sel(addr) {
            0 => {
                let n = vram.len().max(1);
                vram[off % n] = val;
            }
            1 => {
                let n = vram.len().max(1);
                vram[(0x400 + off) % n] = val;
            }
            2 => {
                // 扩展属性 / 额外的名称表
                if self.exram_mode != 0x03 {
                    self.exram[off] = val;
                }
            }
            _ => {}
        }
    }

    /// 扩展属性模式下，屏幕坐标对应图块（名称表偏移 0..0x3FF）的 ExRAM 字节。
    pub fn ext_attr(&self, nt_offset: u16) -> Option<u8> {
        if self.exram_mode == 0x01 {
            Some(self.exram[(nt_offset & 0x03FF) as usize])
        } else {
            None
        }
    }

    // ------------------------------------------------------------------
    // CHR 银行
    // ------------------------------------------------------------------

    /// 返回当前 PPU 地址对应的 (CHR 银行号, 银行字节大小)。
    pub fn chr_bank(
        &self,
        addr: u16,
        is_sprite: bool,
        eight_by_sixteen: bool,
        ext_attr: Option<u8>,
    ) -> (usize, usize) {
        // 扩展属性模式：背景固定 4KB 银行，来自 ExRAM + $5130
        if let Some(e) = ext_attr {
            if !is_sprite {
                let bank = (((self.chr_upper & 0x03) as usize) << 6) | ((e & 0x3F) as usize);
                return (bank, 0x1000);
            }
        }
        let use_b = eight_by_sixteen && !is_sprite;
        match self.chr_mode & 0x03 {
            0 => {
                let bank = if use_b { self.chr_b[3] } else { self.chr_a[7] };
                (bank as usize, 0x2000)
            }
            1 => {
                let bank = if use_b {
                    self.chr_b[3]
                } else if addr & 0x1000 != 0 {
                    self.chr_a[7]
                } else {
                    self.chr_a[3]
                };
                (bank as usize, 0x1000)
            }
            2 => {
                let slot = ((addr >> 11) & 0x03) as usize;
                let bank = if use_b {
                    self.chr_b[if slot & 1 == 0 { 1 } else { 3 }]
                } else {
                    self.chr_a[slot * 2 + 1]
                };
                (bank as usize, 0x0800)
            }
            _ => {
                let slot = ((addr >> 10) & 0x07) as usize;
                let bank = if use_b { self.chr_b[slot & 0x03] } else { self.chr_a[slot] };
                (bank as usize, 0x0400)
            }
        }
    }

    // ------------------------------------------------------------------
    // 扫描线 IRQ
    // ------------------------------------------------------------------

    /// 每渲染一条可见扫描线时调用（line 0..239）。
    pub fn on_scanline(&mut self, line: u16) {
        self.in_frame = line < 240;
        if self.irq_enabled && self.irq_compare != 0 && line < 240 {
            if line as u8 == self.irq_compare {
                self.irq_pending = true;
            }
        }
    }

    pub fn set_rendering(&mut self, on: bool) {
        self.in_frame = on;
    }

    pub fn irq_line(&self) -> bool {
        self.irq_pending
    }

    // ------------------------------------------------------------------
    // 即时存档
    // ------------------------------------------------------------------

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u8(self.prg_mode);
        w.u8(self.chr_mode);
        w.u8(self.prg_ram_protect_1);
        w.u8(self.prg_ram_protect_2);
        w.u8(self.exram_mode);
        w.u8(self.nametable_mapping);
        w.u8(self.fill_tile);
        w.u8(self.fill_color);
        w.u8(self.prg_ram_bank);
        w.bytes(&self.prg_banks);
        for b in self.chr_a {
            w.u16(b);
        }
        for b in self.chr_b {
            w.u16(b);
        }
        w.u8(self.chr_upper);
        w.u8(self.split_mode);
        w.u8(self.split_scroll);
        w.u8(self.split_bank);
        w.u8(self.irq_compare);
        w.bool(self.irq_enabled);
        w.bool(self.irq_pending);
        w.bool(self.in_frame);
        w.u8(self.multiplicand);
        w.u8(self.multiplier);
        w.bool(self.last_chr_set_b);
        w.bytes(&self.exram);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), CoreError> {
        self.prg_mode = r.u8()?;
        self.chr_mode = r.u8()?;
        self.prg_ram_protect_1 = r.u8()?;
        self.prg_ram_protect_2 = r.u8()?;
        self.exram_mode = r.u8()?;
        self.nametable_mapping = r.u8()?;
        self.fill_tile = r.u8()?;
        self.fill_color = r.u8()?;
        self.prg_ram_bank = r.u8()?;
        self.prg_banks.copy_from_slice(r.bytes(4)?);
        for b in self.chr_a.iter_mut() {
            *b = r.u16()?;
        }
        for b in self.chr_b.iter_mut() {
            *b = r.u16()?;
        }
        self.chr_upper = r.u8()?;
        self.split_mode = r.u8()?;
        self.split_scroll = r.u8()?;
        self.split_bank = r.u8()?;
        self.irq_compare = r.u8()?;
        self.irq_enabled = r.bool()?;
        self.irq_pending = r.bool()?;
        self.in_frame = r.bool()?;
        self.multiplicand = r.u8()?;
        self.multiplier = r.u8()?;
        self.last_chr_set_b = r.bool()?;
        let ex = r.bytes(EXRAM_SIZE)?;
        self.exram.copy_from_slice(ex);
        Ok(())
    }
}
