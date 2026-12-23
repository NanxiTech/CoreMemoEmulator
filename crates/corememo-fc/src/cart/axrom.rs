//! Mapper 7：AxROM。32KB PRG 银行可切换，单屏名称表镜像（由寄存器 bit4 选择）。

use crate::cart::{wrap_bank, Mirroring};

#[derive(Clone)]
pub struct AxRom {
    pub bank: u8,
    pub mirroring: Mirroring,
}

impl AxRom {
    pub fn new() -> Self {
        Self { bank: 0, mirroring: Mirroring::SingleScreen0 }
    }

    pub fn write(&mut self, _addr: u16, val: u8) {
        self.bank = val;
        self.mirroring =
            if val & 0x10 != 0 { Mirroring::SingleScreen1 } else { Mirroring::SingleScreen0 };
    }

    pub fn prg_offset(&self, addr: u16, prg_len: usize) -> usize {
        let banks = (prg_len / 0x8000).max(1);
        wrap_bank(self.bank as usize, banks) * 0x8000 + (addr as usize & 0x7FFF)
    }
}
