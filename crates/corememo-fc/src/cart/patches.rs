//! 兼容性补丁：针对个别 ROM 的已知数据问题，在加载时按 PRG 内容匹配并修补。
//!
//! 背景：部分汉化 / 裁剪版 ROM 的 CHR 数据被截断，导致游戏自带的 CHR 完整性
//! 校验失败（典型表现是标题后黑屏、进入反篡改惩罚循环）。这类 ROM 的原始
//! 数据已不可恢复，但游戏逻辑本身完整，因此通过对 PRG 打一个最小补丁绕过
//! 校验即可正常运行。
//!
//! 补丁按 PRG 的 FNV-1a 64 位 hash 精确匹配，并校验目标偏移的原字节，避免
//! 对不同 ROM 或不同版本误伤。新增补丁只需在 `PATCHES` 表中追加一项。

/// 计算 PRG 数据的 FNV-1a 64 位 hash。
pub fn prg_hash(prg: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in prg {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// 单个字节补丁：仅当 PRG 的 `[offset]` 与 `from` 相符时写入 `to`。
pub struct BytePatch {
    pub offset: usize,
    pub from: u8,
    pub to: u8,
}

/// 一条补丁规则：按 PRG hash 匹配，包含若干字节补丁。
pub struct Patch {
    pub name: &'static str,
    pub prg_hash: u64,
    pub bytes: &'static [BytePatch],
}

const TMNT_PATCH: &[BytePatch] = &[
    // 《激龟忍者传》(DMG 汉化版) 的 CHR 校验：`$BA6B CMP #$50 / $BA6D BNE $BA70`
    // 校验失败会跳到 `$C001` 惩罚循环。ROM 的 CHR 被裁剪（声明 256KB 实际约
    // 114KB），校验区补 0 后必然失败。把 BNE 改成 NOP，使校验总是"通过"。
    BytePatch { offset: 0xFA6D, from: 0xD0, to: 0xEA },
    BytePatch { offset: 0xFA6E, from: 0x01, to: 0xEA },
];

/// 补丁表：按 PRG hash 精确匹配。
pub static PATCHES: &[Patch] = &[
    Patch {
        name: "激龟忍者传 DMG 汉化版 — 绕过裁剪版 CHR 完整性校验",
        prg_hash: 0x855c_407a_4332_73be,
        bytes: TMNT_PATCH,
    },
];

/// 应用一组字节补丁：仅当所有目标字节都吻合时才实际写入，返回是否应用成功。
///
/// 先校验全部字节再写入，避免部分写入造成数据不一致。
pub fn apply_bytes(prg: &mut [u8], bytes: &[BytePatch]) -> bool {
    if bytes
        .iter()
        .any(|p| p.offset >= prg.len() || prg[p.offset] != p.from)
    {
        return false;
    }
    for p in bytes {
        prg[p.offset] = p.to;
    }
    true
}

/// 若 PRG 命中某条补丁规则，则应用其全部字节补丁，返回补丁名称。
///
/// 只有当 PRG hash 匹配且所有字节补丁的 `from` 都吻合时才实际应用，
/// 保证不会对其它 ROM 或不同版本造成破坏。
pub fn apply(prg: &mut [u8]) -> Option<&'static str> {
    let hash = prg_hash(prg);
    for patch in PATCHES {
        if patch.prg_hash != hash {
            continue;
        }
        if apply_bytes(prg, patch.bytes) {
            return Some(patch.name);
        }
    }
    None
}
