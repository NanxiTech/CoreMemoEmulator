//! Capcom Kabuki 加密解密（移植自 MAME `src/devices/cpu/m68000/kabuki.cpp`）。
//!
//! 恐龙快打（QSound 板）的 Z80 音频程序前 32KB 被 Kabuki 位混淆。
//! 主 CPU 与 Z80 通过共享 RAM 握手，因此必须先解密 Z80 程序才能跑通启动。

/// MAME bitswap1：按 key 的 4 个 nibble 选择交换哪一对相邻位。
fn bitswap1(src: u8, key: u16, select: u8) -> u8 {
    let mut d = src;
    if select & (1 << (key & 7)) != 0 {
        d = (d & 0xfc) | ((d & 0x01) << 1) | ((d & 0x02) >> 1);
    }
    if select & (1 << ((key >> 4) & 7)) != 0 {
        d = (d & 0xf3) | ((d & 0x04) << 1) | ((d & 0x08) >> 1);
    }
    if select & (1 << ((key >> 8) & 7)) != 0 {
        d = (d & 0xcf) | ((d & 0x10) << 1) | ((d & 0x20) >> 1);
    }
    if select & (1 << ((key >> 12) & 7)) != 0 {
        d = (d & 0x3f) | ((d & 0x40) << 1) | ((d & 0x80) >> 1);
    }
    d
}

/// MAME bitswap2：与 bitswap1 nibble 顺序相反。
fn bitswap2(src: u8, key: u16, select: u8) -> u8 {
    let mut d = src;
    if select & (1 << ((key >> 12) & 7)) != 0 {
        d = (d & 0xfc) | ((d & 0x01) << 1) | ((d & 0x02) >> 1);
    }
    if select & (1 << ((key >> 8) & 7)) != 0 {
        d = (d & 0xf3) | ((d & 0x04) << 1) | ((d & 0x08) >> 1);
    }
    if select & (1 << ((key >> 4) & 7)) != 0 {
        d = (d & 0xcf) | ((d & 0x10) << 1) | ((d & 0x20) >> 1);
    }
    if select & (1 << (key & 7)) != 0 {
        d = (d & 0x3f) | ((d & 0x40) << 1) | ((d & 0x80) >> 1);
    }
    d
}

fn bytedecode(src: u8, swap_key1: u32, swap_key2: u32, xor_key: u8, select: u16) -> u8 {
    let mut d = bitswap1(src, (swap_key1 & 0xffff) as u16, (select & 0xff) as u8);
    d = (d << 1) | (d >> 7);
    d = bitswap2(d, (swap_key1 >> 16) as u16, (select & 0xff) as u8);
    d ^= xor_key;
    d = (d << 1) | (d >> 7);
    d = bitswap2(d, (swap_key2 & 0xffff) as u16, (select >> 8) as u8);
    d = (d << 1) | (d >> 7);
    bitswap1(d, (swap_key2 >> 16) as u16, (select >> 8) as u8)
}

/// 生成 dino 的 Z80  opcode 视图与 data 视图（前 0x8000 解密）。
/// 返回 (opcodes, data)，各 0x8000 字节。
pub fn dino_decode(src: &[u8]) -> (Vec<u8>, Vec<u8>) {
    const SWAP1: u32 = 0x7654_3210;
    const SWAP2: u32 = 0x2460_1357;
    const ADDR_KEY: u16 = 0x4343;
    const XOR_KEY: u8 = 0x43;
    let len = src.len().min(0x8000);
    let mut op = vec![0u8; 0x8000];
    let mut data = vec![0u8; 0x8000];
    for a in 0..len {
        let sel_op = (a as u16).wrapping_add(ADDR_KEY);
        op[a] = bytedecode(src[a], SWAP1, SWAP2, XOR_KEY, sel_op);
        let sel_data = ((a as u16) ^ 0x1fc0).wrapping_add(ADDR_KEY).wrapping_add(1);
        data[a] = bytedecode(src[a], SWAP1, SWAP2, XOR_KEY, sel_data);
    }
    (op, data)
}

/// 生成 Z80 程序空间视图：opcode 用于取指，data 用于普通读取。
/// MAME 的 AS_OPCODES 映射把 0x0000-0x7fff 指向解密 opcode，其余走普通映射。
pub fn z80_program(src: &[u8]) -> Vec<u8> {
    let (op, _data) = dino_decode(src);
    let mut prog = vec![0u8; 0x10000];
    // 0x0000-0x7fff 解密 opcode；0x8000-0xffff  bank 区保留原样（运行时切换）。
    prog[..0x8000].copy_from_slice(&op);
    if src.len() > 0x8000 {
        let n = (src.len() - 0x8000).min(0x8000);
        prog[0x8000..0x8000 + n].copy_from_slice(&src[0x8000..0x8000 + n]);
    }
    prog
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_is_deterministic_and_differs_from_input() {
        let src: Vec<u8> = (0..0x8000).map(|i| (i & 0xff) as u8).collect();
        let (op, data) = dino_decode(&src);
        assert_eq!(op.len(), 0x8000);
        assert_eq!(data.len(), 0x8000);
        // 解密后的 opcode 视图不应等于原始（否则没有加密）。
        assert_ne!(&op[..0x100], &src[..0x100]);
        // 相同输入结果一致。
        let (op2, _) = dino_decode(&src);
        assert_eq!(op, op2);
    }
}
