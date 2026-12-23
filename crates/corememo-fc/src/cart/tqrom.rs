//! Mapper 119：TQROM（MMC3 + 混合 CHR ROM / CHR RAM）。
//!
//! 与 MMC3 相同，唯一区别是 CHR 银行号的 bit6 用于在 CHR ROM（0）与
//! 8KB CHR RAM（1，使用低 3 位作为 1KB 银行号）之间切换。

use super::mmc3::Mmc3;
use super::Mirroring;
use crate::cart::wrap_bank;
use corememo_core::{CoreError, StateReader, StateWriter};

const CHR_RAM_SIZE: usize = 8 * 1024;

#[derive(Clone)]
pub struct TqRom {
    pub mmc3: Mmc3,
    pub chr_ram: Vec<u8>,
}

impl TqRom {
    pub fn new(header_mirroring: Mirroring) -> Self {
        Self { mmc3: Mmc3::new(header_mirroring), chr_ram: vec![0u8; CHR_RAM_SIZE] }
    }

    pub fn write(&mut self, addr: u16, val: u8) {
        self.mmc3.write(addr, val);
    }

    pub fn prg_offset(&self, addr: u16, prg_len: usize) -> usize {
        self.mmc3.prg_offset(addr, prg_len)
    }

    pub fn mirroring(&self) -> Mirroring {
        self.mmc3.mirroring()
    }

    pub fn irq_line(&self) -> bool {
        self.mmc3.irq_line()
    }

    pub fn scanline_clock(&mut self) {
        self.mmc3.scanline_clock();
    }

    /// CHR RAM 模式下，2KB 寄存器（R0/R1）的高低两个 1KB 半区映射到相邻的两个 RAM 银行。
    fn ram_bank(raw: u8, two_k: bool, addr: u16) -> usize {
        let base = (raw & 0x07) as usize;
        if two_k {
            base | ((addr >> 10) as usize & 1)
        } else {
            base
        }
    }

    /// 读取 CHR：bit6 置位时选择 CHR RAM，否则按 64 个 1KB 银行选择 CHR ROM。
    pub fn read_chr(&self, addr: u16, chr_rom: &[u8]) -> u8 {
        let (raw, two_k) = self.mmc3.chr_reg_for(addr);
        let off = (addr as usize) & 0x03FF;
        if raw & 0x40 != 0 {
            let bank = Self::ram_bank(raw, two_k, addr);
            self.chr_ram[(bank * 0x400 + off) & (CHR_RAM_SIZE - 1)]
        } else {
            let units = (chr_rom.len() / 0x0400).max(1);
            let base = (raw & 0x3F) as usize;
            let bank = if two_k { base | ((addr >> 10) as usize & 1) } else { base };
            chr_rom[wrap_bank(bank, units) * 0x400 + off]
        }
    }

    /// 写入 CHR：仅当当前选择的银行是 CHR RAM 时生效。返回是否写入。
    pub fn write_chr(&mut self, addr: u16, val: u8) -> bool {
        let (raw, two_k) = self.mmc3.chr_reg_for(addr);
        if raw & 0x40 != 0 {
            let bank = Self::ram_bank(raw, two_k, addr);
            let off = (addr as usize) & 0x03FF;
            let idx = (bank * 0x400 + off) & (CHR_RAM_SIZE - 1);
            self.chr_ram[idx] = val;
            true
        } else {
            false
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        self.mmc3.save_state(w);
        w.bytes(&self.chr_ram);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), CoreError> {
        self.mmc3.load_state(r)?;
        let ram = r.bytes(CHR_RAM_SIZE)?;
        self.chr_ram.copy_from_slice(ram);
        Ok(())
    }
}
