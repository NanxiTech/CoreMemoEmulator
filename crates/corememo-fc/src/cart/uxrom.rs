//! Mapper 2：UxROM。16KB 可切换 PRG 银行 + 固定最后一个银行，CHR RAM 8KB。

use crate::cart::wrap_bank;

#[derive(Clone)]
pub struct UxRom {
    pub bank: u8,
}

impl UxRom {
    pub fn new() -> Self {
        Self { bank: 0 }
    }

    pub fn write(&mut self, _addr: u16, val: u8) {
        self.bank = val;
    }

    pub fn prg_offset(&self, addr: u16, prg_len: usize) -> usize {
        let banks = (prg_len / 0x4000).max(1);
        let bank = if addr < 0xC000 {
            wrap_bank(self.bank as usize, banks)
        } else {
            banks - 1
        };
        bank * 0x4000 + (addr as usize & 0x3FFF)
    }
}
