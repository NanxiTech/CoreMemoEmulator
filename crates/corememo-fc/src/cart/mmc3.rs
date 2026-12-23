//! Mapper 4：MMC3（TxROM）。
//!
//! 8 个银行寄存器、PRG/CHR 两种映射模式、镜像控制、以及基于扫描线计数的 IRQ。

use super::Mirroring;
use crate::cart::wrap_bank;
use corememo_core::{CoreError, StateReader, StateWriter};

#[derive(Clone)]
pub struct Mmc3 {
    bank_select: u8,
    banks: [u8; 8],
    mirroring: Mirroring,
    irq_latch: u8,
    irq_counter: u8,
    irq_reload: bool,
    irq_enabled: bool,
    irq_pending: bool,
}

impl Mmc3 {
    pub fn new(header_mirroring: Mirroring) -> Self {
        let mirroring = match header_mirroring {
            Mirroring::SingleScreen0 | Mirroring::Vertical => Mirroring::Vertical,
            _ => Mirroring::Horizontal,
        };
        Self {
            bank_select: 0,
            banks: [0; 8],
            mirroring,
            irq_latch: 0,
            irq_counter: 0,
            irq_reload: false,
            irq_enabled: false,
            irq_pending: false,
        }
    }

    pub fn write(&mut self, addr: u16, val: u8) {
        match addr & 0xE001 {
            0x8000 => self.bank_select = val,
            0x8001 => {
                // 原样保存寄存器值；各使用点按银行粒度屏蔽低位（TQROM 还需保留 CHR 的 bit6）
                let r = (self.bank_select & 0x07) as usize;
                self.banks[r] = val;
            }
            0xA000 => {
                self.mirroring =
                    if val & 0x01 == 0 { Mirroring::Vertical } else { Mirroring::Horizontal };
            }
            0xA001 => {} // PRG RAM 保护位：忽略
            0xC000 => self.irq_latch = val,
            0xC001 => self.irq_reload = true,
            0xE000 => {
                self.irq_enabled = false;
                self.irq_pending = false;
            }
            0xE001 => self.irq_enabled = true,
            _ => {}
        }
    }

    pub fn prg_offset(&self, addr: u16, prg_len: usize) -> usize {
        let count = (prg_len / 0x2000).max(1);
        let last = count - 1;
        let mode = self.bank_select & 0x40 != 0;
        let r6 = wrap_bank((self.banks[6] & 0x3F) as usize, count);
        let r7 = wrap_bank((self.banks[7] & 0x3F) as usize, count);
        let odd_last = last.saturating_sub(1);
        let bank = match (addr >> 13) & 0x03 {
            0 => {
                if mode {
                    odd_last
                } else {
                    r6
                }
            }
            1 => r7,
            2 => {
                if mode {
                    r6
                } else {
                    odd_last
                }
            }
            _ => last,
        };
        wrap_bank(bank, count) * 0x2000 + (addr as usize & 0x1FFF)
    }

    /// 返回 PPU 地址所选中的原始 CHR 银行寄存器值及其是否为 2KB 粒度（R0/R1）。
    pub fn raw_chr_1k_bank(&self, addr: u16) -> u8 {
        self.chr_reg_for(addr).0
    }

    /// 同 [`Mmc3::raw_chr_1k_bank`]，额外返回该寄存器是否为 2KB 粒度
    /// （TQROM 用 CHR RAM 时需要据此区分 2KB 寄存器的高低两个 1KB 半区）。
    pub fn chr_reg_for(&self, addr: u16) -> (u8, bool) {
        let chr_mode = self.bank_select & 0x80 != 0;
        let page = ((addr >> 10) & 0x07) as usize;
        let (idx, two_k) = if !chr_mode {
            match page {
                0 | 1 => (0, true),
                2 | 3 => (1, true),
                _ => (2 + page - 4, false),
            }
        } else {
            match page {
                0..=3 => (2 + page, false),
                4 | 5 => (0, true),
                _ => (1, true),
            }
        };
        let raw = self.banks[idx];
        if two_k {
            (raw & 0xFE, true)
        } else {
            (raw, false)
        }
    }

    pub fn chr_offset(&self, addr: u16, chr_len: usize) -> usize {
        let units = (chr_len / 0x0400).max(1); // 以 1KB 为单位
        let chr_mode = self.bank_select & 0x80 != 0;
        let r0 = wrap_bank((self.banks[0] & 0xFE) as usize, units);
        let r1 = wrap_bank((self.banks[1] & 0xFE) as usize, units);
        let page = ((addr >> 10) & 0x07) as usize; // 当前 1KB 页
        let bank = if !chr_mode {
            // $0000: R0(2KB)，$0800: R1(2KB)，$1000-$1FFF: R2-R5(各 1KB)
            match page {
                0 | 1 => r0 + page,
                2 | 3 => r1 + (page - 2),
                _ => wrap_bank(self.banks[2 + page - 4] as usize, units),
            }
        } else {
            // $0000-$0FFF: R2-R5(各 1KB)，$1000: R0(2KB)，$1800: R1(2KB)
            match page {
                0..=3 => wrap_bank(self.banks[2 + page] as usize, units),
                4 | 5 => r0 + (page - 4),
                _ => r1 + (page - 6),
            }
        };
        wrap_bank(bank, units) * 0x0400 + (addr as usize & 0x03FF)
    }

    pub fn mirroring(&self) -> Mirroring {
        self.mirroring
    }

    pub fn irq_line(&self) -> bool {
        self.irq_pending && self.irq_enabled
    }

    /// 每条可见扫描线（渲染开启时）递减计数器，归零时触发 IRQ。
    pub fn scanline_clock(&mut self) {
        if self.irq_counter == 0 || self.irq_reload {
            self.irq_counter = self.irq_latch;
            self.irq_reload = false;
        } else {
            self.irq_counter -= 1;
        }
        if self.irq_counter == 0 && self.irq_enabled {
            self.irq_pending = true;
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u8(self.bank_select);
        w.bytes(&self.banks);
        w.u8(match self.mirroring {
            Mirroring::Vertical => 0,
            _ => 1,
        });
        w.u8(self.irq_latch);
        w.u8(self.irq_counter);
        w.bool(self.irq_reload);
        w.bool(self.irq_enabled);
        w.bool(self.irq_pending);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), CoreError> {
        self.bank_select = r.u8()?;
        let banks = r.bytes(8)?;
        self.banks.copy_from_slice(banks);
        let mir = r.u8()?;
        self.mirroring = if mir == 0 { Mirroring::Vertical } else { Mirroring::Horizontal };
        self.irq_latch = r.u8()?;
        self.irq_counter = r.u8()?;
        self.irq_reload = r.bool()?;
        self.irq_enabled = r.bool()?;
        self.irq_pending = r.bool()?;
        Ok(())
    }
}
