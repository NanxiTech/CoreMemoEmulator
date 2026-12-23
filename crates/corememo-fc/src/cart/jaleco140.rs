//! Mapper 140：Jaleco JF-11 / JF-14。
//!
//! 单个寄存器位于 `$6000-$7FFF`（无 PRG RAM）：`[..PP CCCC]`
//! * P（bit4-5）：32KB PRG 银行（`$8000-$FFFF`）
//! * C（bit0-3）：8KB CHR 银行（`$0000-$1FFF`）
//! 名称表镜像固定来自 iNES 头。

use crate::cart::wrap_bank;
use corememo_core::{CoreError, StateReader, StateWriter};

#[derive(Clone)]
pub struct Jaleco140 {
    pub prg_bank: u8,
    pub chr_bank: u8,
}

impl Jaleco140 {
    pub fn new() -> Self {
        Self { prg_bank: 0, chr_bank: 0 }
    }

    pub fn write(&mut self, val: u8) {
        self.prg_bank = (val >> 4) & 0x03;
        self.chr_bank = val & 0x0F;
    }

    pub fn prg_offset(&self, addr: u16, prg_len: usize) -> usize {
        let banks = (prg_len / 0x8000).max(1);
        let bank = wrap_bank(self.prg_bank as usize, banks);
        bank * 0x8000 + (addr as usize & 0x7FFF)
    }

    pub fn chr_offset(&self, addr: u16, chr_len: usize) -> usize {
        let banks = (chr_len / 0x2000).max(1);
        let bank = wrap_bank(self.chr_bank as usize, banks);
        bank * 0x2000 + (addr as usize & 0x1FFF)
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u8(self.prg_bank);
        w.u8(self.chr_bank);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), CoreError> {
        self.prg_bank = r.u8()?;
        self.chr_bank = r.u8()?;
        Ok(())
    }
}

impl Default for Jaleco140 {
    fn default() -> Self {
        Self::new()
    }
}
