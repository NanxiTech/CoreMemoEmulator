//! Mapper 25：Konami VRC2 / VRC4（iNES 1.0 默认的组合译码）。
//!
//! * PRG：4 个 8KB 窗口，`$8000/$A000` 可切换（`$C000` 视 swap 模式为倒数第二或可切换，
//!   `$E000` 固定最后一个银行）；寄存器值 5 位，对应最多 256KB PRG。
//! * CHR：8 个 1KB 银行，每个寄存器拆成低/高半字节写入累积成 9 位银行号。
//! * 镜像：`$9000` 写入，2 位（垂直 / 水平 / 单屏 0 / 单屏 1）。
//! * 扩展：`$9002`（bit1）PRG swap 模式，（bit0）PRG RAM 使能。
//! * IRQ：`$F000/$F001` 锁存值高低半字节，`$F002` 控制（E/M/A），`$F003` 确认；
//!   与 VRC6/VRC7 相同的 CPU 周期驱动 IRQ（扫描线模式用 341 分频，每周期减 3）。

use super::Mirroring;
use crate::cart::wrap_bank;
use corememo_core::{CoreError, StateReader, StateWriter};

const PRESCALER_PERIOD: i16 = 341;

#[derive(Clone)]
pub struct Vrc {
    prg_bank_0: u8,
    prg_bank_1: u8,
    /// 每个 1KB 银行的 9 位银行号（低 4 位 + 高 5 位分两次写入）。
    chr_banks: [u16; 8],
    mirroring_reg: u8,
    prg_swap: bool,
    prg_ram_enable: bool,
    irq_latch: u8,
    irq_counter: u8,
    irq_prescaler: i16,
    irq_mode_cycle: bool,
    irq_enable: bool,
    irq_enable_after_ack: bool,
    irq_pending: bool,
}

impl Vrc {
    pub fn new(header_mirroring: Mirroring) -> Self {
        let mirroring_reg = match header_mirroring {
            Mirroring::Horizontal => 1,
            Mirroring::SingleScreen0 => 2,
            Mirroring::SingleScreen1 => 3,
            _ => 0,
        };
        Self {
            prg_bank_0: 0,
            prg_bank_1: 1,
            chr_banks: [0, 1, 2, 3, 4, 5, 6, 7],
            mirroring_reg,
            prg_swap: false,
            prg_ram_enable: false,
            irq_latch: 0,
            irq_counter: 0,
            irq_prescaler: PRESCALER_PERIOD,
            irq_mode_cycle: false,
            irq_enable: false,
            irq_enable_after_ack: false,
            irq_pending: false,
        }
    }

    /// iNES 1.0 mapper 25 的默认（Combined）地址线译码：
    /// chip A0 = A1 | A3，chip A1 = A0 | A2。
    fn normalize(addr: u16) -> u16 {
        let chip_a0 = ((addr >> 1) | (addr >> 3)) & 1;
        let chip_a1 = (addr | (addr >> 2)) & 1;
        (addr & 0xF000) | (chip_a1 << 1) | chip_a0
    }

    pub fn write(&mut self, addr: u16, val: u8) {
        let reg = Self::normalize(addr);
        let base = reg & 0xF000;
        let pos = (reg & 0x0003) as usize;
        match base {
            0x8000 => self.prg_bank_0 = val & 0x1F,
            0x9000 => {
                if pos == 2 {
                    self.prg_swap = val & 0x02 != 0;
                    self.prg_ram_enable = val & 0x01 != 0;
                } else {
                    self.mirroring_reg = val & 0x03;
                }
            }
            0xA000 => self.prg_bank_1 = val & 0x1F,
            0xB000..=0xE000 => {
                let page_base = ((base - 0xB000) >> 11) as usize; // 0xB000→0, 0xC000→2, 0xD000→4, 0xE000→6
                let idx = page_base + (pos >> 1);
                let old = self.chr_banks[idx];
                if pos & 1 != 0 {
                    // 高半字节：5 位（bit9..bit4）
                    self.chr_banks[idx] = (old & 0x000F) | (((val & 0x1F) as u16) << 4);
                } else {
                    // 低半字节
                    self.chr_banks[idx] = (old & 0x01F0) | ((val & 0x0F) as u16);
                }
            }
            0xF000 => match pos {
                0 => self.irq_latch = (self.irq_latch & 0xF0) | (val & 0x0F),
                1 => self.irq_latch = (self.irq_latch & 0x0F) | ((val & 0x0F) << 4),
                2 => {
                    self.irq_pending = false;
                    self.irq_prescaler = PRESCALER_PERIOD;
                    self.irq_enable_after_ack = val & 0x01 != 0;
                    self.irq_enable = val & 0x02 != 0;
                    self.irq_mode_cycle = val & 0x04 != 0;
                    if self.irq_enable {
                        self.irq_counter = self.irq_latch;
                    }
                }
                _ => {
                    self.irq_pending = false;
                    self.irq_enable = self.irq_enable_after_ack;
                }
            },
            _ => {}
        }
    }

    pub fn prg_ram_enabled(&self) -> bool {
        self.prg_ram_enable
    }

    pub fn prg_offset(&self, addr: u16, prg_len: usize) -> usize {
        let count = (prg_len / 0x2000).max(1);
        let last = count - 1;
        let second_last = count.saturating_sub(2);
        let b0 = wrap_bank((self.prg_bank_0 & 0x1F) as usize, count);
        let b1 = wrap_bank((self.prg_bank_1 & 0x1F) as usize, count);
        let bank = match ((addr >> 13) & 0x03) as usize {
            0 => if self.prg_swap { second_last } else { b0 },
            1 => b1,
            2 => if self.prg_swap { b0 } else { second_last },
            _ => last,
        };
        wrap_bank(bank, count) * 0x2000 + (addr as usize & 0x1FFF)
    }

    pub fn chr_offset(&self, addr: u16, chr_len: usize) -> usize {
        let units = (chr_len / 0x0400).max(1);
        let slot = ((addr >> 10) & 0x07) as usize;
        let bank = wrap_bank(self.chr_banks[slot] as usize, units);
        bank * 0x0400 + (addr as usize & 0x03FF)
    }

    pub fn mirroring(&self) -> Mirroring {
        match self.mirroring_reg & 0x03 {
            0 => Mirroring::Vertical,
            1 => Mirroring::Horizontal,
            2 => Mirroring::SingleScreen0,
            _ => Mirroring::SingleScreen1,
        }
    }

    pub fn irq_line(&self) -> bool {
        self.irq_pending
    }

    /// 每个 CPU 周期调用一次，推进 VRC IRQ。
    pub fn clock_cpu(&mut self) {
        if !self.irq_enable {
            return;
        }
        if self.irq_mode_cycle {
            self.tick_counter();
        } else {
            self.irq_prescaler -= 3;
            if self.irq_prescaler <= 0 {
                self.irq_prescaler += PRESCALER_PERIOD;
                self.tick_counter();
            }
        }
    }

    #[inline]
    fn tick_counter(&mut self) {
        if self.irq_counter == 0xFF {
            self.irq_counter = self.irq_latch;
            self.irq_pending = true;
        } else {
            self.irq_counter += 1;
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u8(self.prg_bank_0);
        w.u8(self.prg_bank_1);
        for b in self.chr_banks {
            w.u16(b);
        }
        w.u8(self.mirroring_reg);
        w.bool(self.prg_swap);
        w.bool(self.prg_ram_enable);
        w.u8(self.irq_latch);
        w.u8(self.irq_counter);
        w.u16(self.irq_prescaler as u16);
        w.bool(self.irq_mode_cycle);
        w.bool(self.irq_enable);
        w.bool(self.irq_enable_after_ack);
        w.bool(self.irq_pending);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), CoreError> {
        self.prg_bank_0 = r.u8()?;
        self.prg_bank_1 = r.u8()?;
        for b in self.chr_banks.iter_mut() {
            *b = r.u16()?;
        }
        self.mirroring_reg = r.u8()?;
        self.prg_swap = r.bool()?;
        self.prg_ram_enable = r.bool()?;
        self.irq_latch = r.u8()?;
        self.irq_counter = r.u8()?;
        self.irq_prescaler = r.u16()? as i16;
        self.irq_mode_cycle = r.bool()?;
        self.irq_enable = r.bool()?;
        self.irq_enable_after_ack = r.bool()?;
        self.irq_pending = r.bool()?;
        Ok(())
    }
}
