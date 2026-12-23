//! Mapper 0：NROM。PRG 16KB 镜像或 32KB 直连，CHR 8KB ROM/RAM。

use crate::cart::wrap_bank;

/// PRG 偏移：16KB 银行数不足时回绕（16KB ROM 的 $C000 镜像 $8000）。
pub fn prg_offset(addr: u16, prg_len: usize) -> usize {
    let banks = (prg_len / 0x4000).max(1);
    let bank = ((addr - 0x8000) / 0x4000) as usize;
    wrap_bank(bank, banks) * 0x4000 + (addr as usize & 0x3FFF)
}
