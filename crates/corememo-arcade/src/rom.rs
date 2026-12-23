//! CPS-1 街机 ROM 加载与重组。
//!
//! 恐龙快打（Cadillacs and Dinosaurs / `dino`，CPS-1 Dash + QSound）的 zip 内是
//! 若干独立 ROM 芯片文件，需要按 MAME 的装载规则重组为 68000 程序空间与图形 ROM：
//! * 程序 ROM：`ROM_LOAD16_WORD_SWAP`，每个 16 位字高低字节互换（大端 68000 直接读取）。
//! * 图形 ROM：`ROM_LOAD64_WORD`，4 片 512KB 按 2 字节一组交错成一个 2MB bank。
//! * QSound Z80 程序：Kabuki 加密，解密后驱动 QSound 芯片；采样 ROM 4 × 512KB 顺序拼接。

use corememo_core::{CoreError, CoreInfo};
use std::collections::HashMap;
use std::io::Read;

/// 本核心支持的街机机架信息。
pub static ARCADE_INFO: CoreInfo = CoreInfo {
    family: corememo_core::CoreFamily::Arcade,
    id: 4,
    name: "Arcade (CPS-1)",
    short_name: "街机",
    description: "CPS-1 / QSound: Cadillacs and Dinosaurs (恐龙快打)",
    available: true,
    extensions: &["zip"],
};

/// 解压后的 ROM 芯片集合（文件名小写 → 内容）。
pub type RomSet = HashMap<String, Vec<u8>>;

/// 从 zip 字节流解压出所有 ROM 文件。
pub fn load_zip(data: &[u8]) -> Result<RomSet, CoreError> {
    let reader = std::io::Cursor::new(data);
    let mut archive = zip::ZipArchive::new(reader)
        .map_err(|e| CoreError::InvalidRom(format!("无法解析 zip：{e}")))?;
    let mut set = RomSet::new();
    for i in 0..archive.len() {
        let mut file = archive
            .by_index(i)
            .map_err(|e| CoreError::InvalidRom(format!("无法读取 zip 条目：{e}")))?;
        if file.is_dir() {
            continue;
        }
        let name = file.name().rsplit('/').next().unwrap_or(file.name()).to_ascii_lowercase();
        let mut buf = Vec::with_capacity(file.size() as usize);
        file.read_to_end(&mut buf)
            .map_err(|e| CoreError::InvalidRom(format!("解压 {} 失败：{e}", name)))?;
        set.insert(name, buf);
    }
    Ok(set)
}

/// 重组后的 CPS-1 内存资源。
pub struct Cps1Roms {
    /// 68000 程序 ROM（字节序已交换为可直接按大端读取）。
    pub program: Vec<u8>,
    /// 图形 ROM（4MB，64 位交错已还原，tile 编码为 8x8 4bpp 平面格式）。
    pub gfx: Vec<u8>,
    /// QSound Z80 程序（Kabuki 加密原文）。
    pub audio: Vec<u8>,
    /// QSound 采样 ROM（4 × 512KB，bank 用）。
    pub qsound_samples: Vec<u8>,
}

fn chip<'a>(set: &'a RomSet, name: &str) -> Result<&'a [u8], CoreError> {
    set.get(name)
        .map(|v| v.as_slice())
        .ok_or_else(|| CoreError::InvalidRom(format!("ROM 缺少文件 {name}")))
}

/// 把 dino 的 ROM 芯片组装为 68000 / gfx 空间。
pub fn build_dino(set: &RomSet) -> Result<Cps1Roms, CoreError> {
    // 68000 程序：3 × 512KB，WORD_SWAP（相邻字节交换）。
    let mut program = Vec::with_capacity(0x18_0000);
    for name in ["cde_23a.8f", "cde_22a.7f", "cde_21a.6f"] {
        let raw = chip(set, name)?;
        if raw.len() != 0x8_0000 {
            return Err(CoreError::InvalidRom(format!("{name} 大小 {} != 512KB", raw.len())));
        }
        for pair in raw.chunks_exact(2) {
            program.push(pair[1]);
            program.push(pair[0]);
        }
    }

    // 图形 ROM：两组 2MB，每组 4 片按 2 字节交错。
    // MAME: ROM_LOAD64_WORD at offsets 0,2,4,6 (每 8 字节含 4 片各 2 字节)。
    let mut gfx = vec![0u8; 0x40_0000];
    let groups: [[&str; 4]; 2] = [
        ["cd-1m.3a", "cd-3m.5a", "cd-2m.4a", "cd-4m.6a"],
        ["cd-5m.7a", "cd-7m.9a", "cd-6m.8a", "cd-8m.10a"],
    ];
    for (group_idx, names) in groups.iter().enumerate() {
        let chips: Vec<&[u8]> = names.iter().map(|n| chip(set, n)).collect::<Result<Vec<&[u8]>, _>>()?;
        for c in &chips {
            if c.len() != 0x8_0000 {
                return Err(CoreError::InvalidRom(format!("图形 ROM 大小 {} != 512KB", c.len())));
            }
        }
        let base = group_idx * 0x20_0000;
        for word_idx in 0..(0x8_0000 / 2) {
            let src = word_idx * 2;
            let dst = base + word_idx * 8;
            for (j, c) in chips.iter().enumerate() {
                gfx[dst + j * 2] = c[src];
                gfx[dst + j * 2 + 1] = c[src + 1];
            }
        }
    }

    let audio = set.get("cd_q.5k").cloned().unwrap_or_default();

    // QSound 采样：4 × 512KB 顺序拼接，供 Z80 0x8000-0xBFFF bank 读取。
    let mut qsound_samples = Vec::with_capacity(0x20_0000);
    for name in ["cd-q1.1k", "cd-q2.2k", "cd-q3.3k", "cd-q4.4k"] {
        if let Some(s) = set.get(name) {
            qsound_samples.extend_from_slice(s);
        }
    }

    // 校验复位向量合理：SSP 落在 0xFF0000-0xFFFFFF，PC 落在程序 ROM 内。
    if program.len() < 8 {
        return Err(CoreError::InvalidRom("程序 ROM 过短".into()));
    }
    let ssp = u32::from_be_bytes([program[0], program[1], program[2], program[3]]);
    let pc = u32::from_be_bytes([program[4], program[5], program[6], program[7]]);
    if !(0xff0000..=0xffffff).contains(&ssp) || pc >= program.len() as u32 {
        return Err(CoreError::InvalidRom(format!(
            "复位向量异常：SSP={ssp:06X} PC={pc:06X}（不是 dino ROM？）"
        )));
    }

    Ok(Cps1Roms { program, gfx, audio, qsound_samples })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_set() -> RomSet {
        let mut s = RomSet::new();
        // 程序：三片各 512KB，首片头部放合法复位向量（交换后）。
        let mut p0 = vec![0u8; 0x8_0000];
        let ssp = 0x00ff_0e66u32.to_be_bytes();
        let pc = 0x0000_041au32.to_be_bytes();
        // WORD_SWAP 后内存为 [00,ff,0e,66,00,00,04,1a]，文件里相邻交换。
        let mem = [0x00, 0xff, 0x0e, 0x66, 0x00, 0x00, 0x04, 0x1a];
        for (i, b) in mem.iter().enumerate() {
            p0[i ^ 1] = *b;
        }
        let _ = (ssp, pc);
        s.insert("cde_23a.8f".into(), p0);
        s.insert("cde_22a.7f".into(), vec![0; 0x8_0000]);
        s.insert("cde_21a.6f".into(), vec![0; 0x8_0000]);
        for n in [
            "cd-1m.3a", "cd-3m.5a", "cd-2m.4a", "cd-4m.6a",
            "cd-5m.7a", "cd-7m.9a", "cd-6m.8a", "cd-8m.10a",
        ] {
            s.insert(n.into(), vec![0; 0x8_0000]);
        }
        s
    }

    #[test]
    fn build_dino_swaps_words_and_interleaves_gfx() {
        let mut set = fake_set();
        for (i, name) in ["cd-1m.3a", "cd-3m.5a", "cd-2m.4a", "cd-4m.6a"].iter().enumerate() {
            set.get_mut(*name).unwrap()[0] = (i + 1) as u8;
        }
        let roms = build_dino(&set).unwrap();
        assert_eq!(roms.program.len(), 0x18_0000);
        assert_eq!(roms.gfx.len(), 0x40_0000);
        assert_eq!(&roms.gfx[..8], &[1, 0, 2, 0, 3, 0, 4, 0]);
    }

    #[test]
    fn rejects_bad_reset_vector() {
        let mut set = fake_set();
        set.insert("cde_23a.8f".into(), vec![0; 0x8_0000]);
        assert!(build_dino(&set).is_err());
    }
}
