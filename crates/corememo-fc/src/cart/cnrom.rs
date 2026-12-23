//! Mapper 3：CNROM。PRG 固定（同 NROM），CHR ROM 8KB 银行可切换。

use crate::cart::wrap_bank;

#[derive(Clone)]
pub struct CnRom {
    pub bank: u8,
}

impl CnRom {
    pub fn new() -> Self {
        Self { bank: 0 }
    }

    pub fn write(&mut self, _addr: u16, val: u8) {
        self.bank = val;
    }

    pub fn chr_offset(&self, addr: u16, chr_len: usize) -> usize {
        let banks = (chr_len / 0x2000).max(1);
        wrap_bank(self.bank as usize, banks) * 0x2000 + (addr as usize & 0x1FFF)
    }
}
