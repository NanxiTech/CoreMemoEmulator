//! Mapper 1：MMC1（SxROM）。
//!
//! 串行移位写入（连续写 5 次写入一个寄存器，bit7 置位则复位移位寄存器并锁定 PRG 模式 3）。
//! 支持 32KB/16KB PRG 模式、8KB/4KB CHR 模式、单屏/垂直/水平镜像。

use super::Mirroring;
use crate::cart::wrap_bank;
use corememo_core::{CoreError, StateReader, StateWriter};

#[derive(Clone)]
pub struct Mmc1 {
    shift: u8,
    shift_count: u8,
    control: u8,
    chr0: u8,
    chr1: u8,
    prg: u8,
}

impl Mmc1 {
    pub fn new() -> Self {
        Self { shift: 0, shift_count: 0, control: 0x0C, chr0: 0, chr1: 0, prg: 0 }
    }

    pub fn write(&mut self, addr: u16, val: u8) {
        if val & 0x80 != 0 {
            self.shift = 0;
            self.shift_count = 0;
            self.control |= 0x0C;
            return;
        }
        // bit 0 先入，左移累计 5 位
        self.shift |= (val & 0x01) << self.shift_count;
        self.shift_count += 1;
        if self.shift_count < 5 {
            return;
        }
        let value = self.shift & 0x1F;
        self.shift = 0;
        self.shift_count = 0;
        match (addr >> 13) & 0x03 {
            0 => self.control = value,
            1 => self.chr0 = value,
            2 => self.chr1 = value,
            _ => self.prg = value,
        }
    }

    pub fn prg_offset(&self, addr: u16, prg_len: usize) -> usize {
        let banks = (prg_len / 0x4000).max(1);
        let mode = (self.control >> 2) & 0x03;
        let last = banks - 1;
        let (first, second) = match mode {
            0 | 1 => {
                // 32KB 模式：低 bit 忽略
                let b = wrap_bank((self.prg & 0xFE) as usize, banks) & !1;
                (b, b | 1)
            }
            2 => {
                // 固定 $8000 为第一个银行，$C000 可切换
                (0, wrap_bank(self.prg as usize, banks))
            }
            _ => {
                // $8000 可切换，固定 $C000 为最后一个银行
                (wrap_bank(self.prg as usize, banks), last)
            }
        };
        let bank = if addr < 0xC000 { first } else { second };
        wrap_bank(bank, banks) * 0x4000 + (addr as usize & 0x3FFF)
    }

    pub fn chr_offset(&self, addr: u16, chr_len: usize) -> usize {
        let units = (chr_len / 0x1000).max(1); // 以 4KB 为单位
        let mode = (self.control >> 4) & 0x01;
        let bank = if mode == 0 {
            // 8KB 模式：忽略 chr0 最低位
            wrap_bank((self.chr0 & 0x1E) as usize, units) + ((addr as usize >> 12) & 1)
        } else if addr < 0x1000 {
            wrap_bank(self.chr0 as usize, units)
        } else {
            wrap_bank(self.chr1 as usize, units)
        };
        bank * 0x1000 + (addr as usize & 0x0FFF)
    }

    pub fn mirroring(&self) -> Mirroring {
        match self.control & 0x03 {
            0 => Mirroring::SingleScreen0,
            1 => Mirroring::SingleScreen1,
            2 => Mirroring::Vertical,
            _ => Mirroring::Horizontal,
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u8(self.shift);
        w.u8(self.shift_count);
        w.u8(self.control);
        w.u8(self.chr0);
        w.u8(self.chr1);
        w.u8(self.prg);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), CoreError> {
        self.shift = r.u8()?;
        self.shift_count = r.u8()?;
        self.control = r.u8()?;
        self.chr0 = r.u8()?;
        self.chr1 = r.u8()?;
        self.prg = r.u8()?;
        Ok(())
    }
}
