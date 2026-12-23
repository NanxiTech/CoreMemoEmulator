//! 与界面无关的应用逻辑：ROM 库扫描、导入、会话封装、存档 / SRAM 读写与按键映射。
//!
//! Windows 窗口层（`win32.rs`）只负责绘制、输入与消息循环，这里不依赖任何 Win32 API，
//! 便于在 `--selftest` 或未来 Linux 前端中复用。

use corememo_core::{button, cores_for_extension, Core, CoreInfo, CORES};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// 单个卡带 / 街机 ROM 文件大小上限（防止误导入超大文件）。
pub const MAX_ROM_BYTES: u64 = 64 * 1024 * 1024;
/// PS 光盘镜像上限：原始 2352 字节/扇区的 .bin/.img 单张可达 700MB 以上，放宽到 2 GiB。
pub const MAX_DISC_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// 按核心返回允许导入的最大 ROM 字节数。
pub fn max_rom_bytes_for(core_id: i32) -> u64 {
    match core_id {
        2 => MAX_DISC_BYTES, // PlayStation 光盘镜像
        _ => MAX_ROM_BYTES,
    }
}

/// 数据目录布局：`文档/CoreMemoEmulator/{roms,states,saves}`。
#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
    pub roms: PathBuf,
    pub states: PathBuf,
    pub saves: PathBuf,
}

impl Paths {
    /// 解析默认数据目录并确保子目录存在；无法获取用户目录时回退到可执行文件目录。
    pub fn discover() -> Self {
        let root = std::env::var_os("USERPROFILE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .map(|home| home.join("Documents").join("CoreMemoEmulator"))
            .unwrap_or_else(|| {
                std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("CoreMemoEmulator")
            });
        Self::from_root(root)
    }

    pub fn from_root(root: PathBuf) -> Self {
        let roms = root.join("roms");
        let states = root.join("states");
        let saves = root.join("saves");
        for dir in [&root, &roms, &states, &saves] {
            let _ = fs::create_dir_all(dir);
        }
        Self {
            root,
            roms,
            states,
            saves,
        }
    }
}

/// 游戏库中的一条 ROM 记录。
#[derive(Clone, Debug)]
pub struct RomEntry {
    pub path: PathBuf,
    pub file_name: String,
    /// 文件名（不含扩展名），用于标题与存档键。
    pub name: String,
    pub size: u64,
    /// 匹配到的核心（已实现的优先；否则为第一个规划的注册项）。
    pub core: CoreInfo,
    pub available: bool,
}

/// 按扩展名与核心注册表匹配单个 ROM 文件；不支持的扩展名返回 `None`。
pub fn entry_for_path(path: &Path) -> Option<RomEntry> {
    let file_name = path.file_name()?.to_string_lossy().into_owned();
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let candidates = cores_for_extension(&ext);
    if candidates.is_empty() {
        return None;
    }
    let core: CoreInfo = candidates
        .iter()
        .find(|c| c.available)
        .or_else(|| candidates.first())
        .map(|c| **c)
        .expect("candidates 非空");
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| file_name.clone());
    let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    Some(RomEntry {
        path: path.to_path_buf(),
        file_name,
        name,
        size,
        core,
        available: core.available,
    })
}

/// 扫描 ROM 库：`文档/CoreMemoEmulator/roms`，以及可执行文件目录 / 当前目录下的 `roms/`。
pub fn scan_roms(paths: &Paths) -> Vec<RomEntry> {
    let mut dirs = vec![paths.roms.clone()];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.join("roms"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("roms"));
    }

    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut out = Vec::new();
    for dir in dirs {
        let Ok(iter) = fs::read_dir(&dir) else { continue };
        for entry in iter.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let key = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if !seen.insert(key) {
                continue;
            }
            if let Some(rom) = entry_for_path(&path) {
                out.push(rom);
            }
        }
    }
    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.file_name.cmp(&b.file_name))
    });
    out
}

/// 把 ROM 复制到游戏库目录（已在库内则跳过复制），返回库内路径。
pub fn import_rom(paths: &Paths, source: &Path) -> Result<PathBuf, String> {
    let meta = fs::metadata(source).map_err(|e| format!("无法读取文件：{e}"))?;
    if !meta.is_file() {
        return Err("只能导入单个 ROM 文件".into());
    }
    let entry = entry_for_path(source)
        .ok_or_else(|| format!("不支持的文件类型：{}", source.display()))?;
    let limit = max_rom_bytes_for(entry.core.id);
    if meta.len() > limit {
        return Err(format!(
            "文件过大（{}，{} 上限 {}）",
            human_size(meta.len()),
            entry.core.short_name,
            human_size(limit)
        ));
    }
    let dest = paths.roms.join(&entry.file_name);
    let same = match (fs::canonicalize(source), fs::canonicalize(&dest)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    if !same {
        fs::copy(source, &dest).map_err(|e| format!("导入失败：{e}"))?;
    }
    Ok(dest)
}

/// 导入文件夹内所有可识别的 ROM，返回（成功数量，错误列表）。
pub fn import_directory(paths: &Paths, dir: &Path) -> (usize, Vec<String>) {
    let mut count = 0usize;
    let mut errors = Vec::new();
    let Ok(iter) = fs::read_dir(dir) else {
        return (0, vec![format!("无法读取文件夹：{}", dir.display())]);
    };
    for entry in iter.flatten() {
        let p = entry.path();
        if !p.is_file() || entry_for_path(&p).is_none() {
            continue;
        }
        match import_rom(paths, &p) {
            Ok(_) => count += 1,
            Err(e) => errors.push(e),
        }
    }
    (count, errors)
}

/// 按核心 ID 创建核心实例。新增核心（如 PSP）时在此加入分支。
pub fn create_core(core_id: i32) -> Option<Box<dyn Core>> {
    match core_id {
        1 => Some(Box::new(corememo_fc::FcCore::new())),
        2 => Some(Box::new(corememo_ps::PsCore::new())),
        4 => Some(Box::new(corememo_arcade::ArcadeCore::new())),
        _ => None,
    }
}

/// 存档键：由 ROM 文件名（不含扩展名）清洗而来。
pub fn rom_key(stem: &str) -> String {
    let cleaned: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "rom".to_string()
    } else {
        cleaned
    }
}

/// 便于界面显示的文件大小。
pub fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.1} KB", b / KB)
    } else if b < GB {
        format!("{:.2} MB", b / MB)
    } else {
        format!("{:.2} GB", b / GB)
    }
}

/// 虚拟键码 → 统一按键位。方向键 / WASD 为十字键，Z/J 为 A，X/K 为 B，其余见 `--help`。
pub fn mask_for_vk(vk: u32) -> u32 {
    match vk {
        0x26 | 0x57 => button::UP,     // ↑ / W
        0x28 | 0x53 => button::DOWN,   // ↓ / S
        0x25 | 0x41 => button::LEFT,   // ← / A
        0x27 | 0x44 => button::RIGHT,  // → / D
        0x5A | 0x4A => button::A,      // Z / J
        0x58 | 0x4B => button::B,      // X / K
        0x43 | 0x55 => button::X,      // C / U
        0x56 | 0x49 => button::Y,      // V / I
        0x10 => button::SELECT,        // Shift
        0x0D | 0x20 => button::START,  // Enter / Space
        0x51 => button::L1,            // Q
        0x45 => button::R1,            // E
        0x31 => button::L2,            // 1
        0x33 => button::R2,            // 3
        0x35 => button::COIN,          // 5 投币
        _ => 0,
    }
}

/// 把核心的 RGBA8888 像素（数值 `0xAABBGGRR`，小端内存序 R,G,B,A）
/// 转成 GDI 32bpp BI_RGB 所需的 u32（数值 `0x00RRGGBB`，小端内存序 B,G,R,X）。
#[inline]
fn rgba_to_gdi(src: u32) -> u32 {
    src.swap_bytes() >> 8
}

/// 一次模拟会话：核心实例 + 每帧临时缓冲。
pub struct Session {
    pub core: Box<dyn Core>,
    pub info: CoreInfo,
    /// ROM 文件名（不含扩展名）。
    pub rom_name: String,
    /// 存档文件键。
    pub rom_key: String,
    /// 最近一帧的音频样本（交错立体声 i16）。
    pub audio: Vec<i16>,
    /// 转换为 GDI 32bpp 位图字节序后的帧缓冲副本。
    pub frame_copy: Vec<u32>,
    pub frame_count: u64,
}

impl Session {
    /// 从游戏库条目创建会话，并尝试载入已有电池存档。
    pub fn open(paths: &Paths, entry: &RomEntry) -> Result<Self, String> {
        if !entry.available {
            return Err(format!(
                "{} 核心（{}）即将支持，敬请期待",
                entry.core.short_name, entry.core.name
            ));
        }
        let mut core = create_core(entry.core.id)
            .ok_or_else(|| format!("核心 {} 尚未注册", entry.core.id))?;
        let bytes = fs::read(&entry.path).map_err(|e| format!("读取 ROM 失败：{e}"))?;
        core.load_rom(&bytes).map_err(|e| format!("载入 ROM 失败：{e}"))?;

        let key = rom_key(&entry.name);
        let sram_path = paths.saves.join(format!("{key}.sram"));
        if let Ok(sram) = fs::read(&sram_path) {
            core.set_sram(&sram);
        }

        let pixels = core.frame_width() * core.frame_height();
        Ok(Self {
            core,
            info: entry.core,
            rom_name: entry.name.clone(),
            rom_key: key,
            audio: Vec::with_capacity(2048),
            frame_copy: vec![0; pixels],
            frame_count: 0,
        })
    }

    /// 运行一帧并取走该帧产生的音频（单玩家，其余玩家按键清零）。
    pub fn run_frame(&mut self, mask: u32) {
        self.run_frame_players([mask, 0, 0, 0]);
    }

    /// 运行一帧并取走该帧产生的音频；`buttons[0..4]` 依次为 P1–P4 的按键位掩码。
    pub fn run_frame_players(&mut self, buttons: [u32; 4]) {
        self.core.run_frame(&buttons);
        self.audio.clear();
        self.core.take_audio(&mut self.audio);
        self.frame_count += 1;
    }

    /// 把核心的 RGBA8888 帧缓冲（小端内存序 R,G,B,A，数值 `0xAABBGGRR`）
    /// 转换成 GDI 32bpp BI_RGB 所需字节序（小端内存序 B,G,R,X）。
    ///
    /// 核心像素数值为 `0xAABBGGRR`，直接 `swap_bytes` 得到 `0xRRGGBBAA`，
    /// GDI 按 B,G,R,X 解读会错位成偏色（蓝通道被当成 A=255）。正确做法是先
    /// 交换字节再右移 8 位得到 `0x00RRGGBB`，其内存序恰为 B,G,R,0。
    pub fn prepare_frame(&mut self) -> bool {
        let fb = self.core.framebuffer();
        if fb.is_empty() {
            return false;
        }
        if self.frame_copy.len() != fb.len() {
            self.frame_copy.resize(fb.len(), 0);
        }
        for (dst, &src) in self.frame_copy.iter_mut().zip(fb.iter()) {
            *dst = rgba_to_gdi(src);
        }
        true
    }

    pub fn frame_size(&self) -> (i32, i32) {
        (self.core.frame_width() as i32, self.core.frame_height() as i32)
    }

    pub fn state_path(&self, paths: &Paths, slot: u32) -> PathBuf {
        paths
            .states
            .join(format!("{}.slot{}.state", self.rom_key, slot))
    }

    pub fn save_state(&mut self, paths: &Paths, slot: u32) -> Result<usize, String> {
        let data = self.core.save_state().map_err(|e| format!("存档失败：{e}"))?;
        fs::write(self.state_path(paths, slot), &data).map_err(|e| format!("写入存档失败：{e}"))?;
        Ok(data.len())
    }

    pub fn load_state(&mut self, paths: &Paths, slot: u32) -> Result<(), String> {
        let path = self.state_path(paths, slot);
        let data = fs::read(&path).map_err(|_| format!("槽位 {slot} 没有存档"))?;
        self.core.load_state(&data).map_err(|e| format!("读档失败：{e}"))?;
        // 丢弃恢复出来的残留音频与旧缓冲，避免读档瞬间爆音
        self.audio.clear();
        let mut sink = Vec::new();
        self.core.take_audio(&mut sink);
        Ok(())
    }

    /// 把电池存档写回磁盘（没有电池的卡带自动跳过）。
    pub fn flush_sram(&self, paths: &Paths) {
        if let Some(sram) = self.core.sram() {
            let path = paths.saves.join(format!("{}.sram", self.rom_key));
            let _ = fs::write(path, sram);
        }
    }
}

/// 无需窗口的冒烟自检：载入 ROM、运行若干帧、检查渲染与音频、验证即时存档往返。
pub fn selftest(rom_arg: Option<PathBuf>) -> i32 {
    match run_selftest(rom_arg) {
        Ok(()) => 0,
        Err(msg) => {
            eprintln!("[selftest] 失败：{msg}");
            1
        }
    }
}

fn run_selftest(rom_arg: Option<PathBuf>) -> Result<(), String> {
    println!("CoreMemoEmulator Windows selftest");
    println!(
        "  cores: {} 个（可用 {} 个）",
        CORES.len(),
        CORES.iter().filter(|c| c.available).count()
    );
    let rom = rom_arg
        .or_else(|| {
            ["target/demo.nes", "demo.nes", "target/demo_psx.iso", "target/demo_psx.exe"]
                .iter()
                .map(PathBuf::from)
                .find(|p| p.is_file())
        })
        .ok_or_else(|| "找不到测试 ROM（可用 --selftest <rom> 指定）".to_string())?;
    let entry = entry_for_path(&rom).ok_or_else(|| format!("不支持的 ROM：{}", rom.display()))?;
    if !entry.available {
        return Err(format!("核心 {} 尚不可用", entry.core.short_name));
    }

    // 自检不读写用户数据目录
    let tmp_root = std::env::temp_dir().join("corememo-selftest");
    let paths = Paths {
        root: tmp_root.clone(),
        roms: tmp_root.clone(),
        states: tmp_root.clone(),
        saves: tmp_root.clone(),
    };

    let mut session = Session::open(&paths, &entry)?;
    let (fw, fh) = session.frame_size();
    let mut audio_shorts = 0usize;
    for i in 0..120u32 {
        let mask = if (30..90).contains(&i) { button::RIGHT } else { 0 };
        session.run_frame(mask);
        audio_shorts += session.audio.len();
    }
    if !session.prepare_frame() {
        return Err("帧缓冲为空".into());
    }
    let first = session.frame_copy[0];
    let distinct = session.frame_copy.iter().filter(|&&p| p != first).count();
    if distinct == 0 {
        return Err("帧缓冲全为同一颜色，渲染异常".into());
    }
    if audio_shorts == 0 {
        return Err("未产生任何音频采样".into());
    }

    // 即时存档往返：存档 → 继续运行 → 读档 → 再次存档，应逐字节一致
    let state_a = session.core.save_state().map_err(|e| e.to_string())?;
    for _ in 0..30 {
        session.run_frame(0);
    }
    session.core.load_state(&state_a).map_err(|e| e.to_string())?;
    let state_b = session.core.save_state().map_err(|e| e.to_string())?;
    if state_a != state_b {
        return Err(format!(
            "即时存档往返不一致（{} vs {} 字节）",
            state_a.len(),
            state_b.len()
        ));
    }

    // 记录日志到控制台即可；不写磁盘，避免自检留下垃圾
    println!("  rom: {} ({})", entry.file_name, rom.display());
    println!("  core: {} [{}]", entry.core.name, entry.core.short_name);
    println!("  video: {fw}×{fh}，测试帧中非背景像素 {distinct} 个");
    println!(
        "  audio: 120 帧共 {audio_shorts} 个 i16 样本（{} Hz 立体声）",
        session.core.audio_rate()
    );
    println!("  state: 往返一致，{} 字节", state_a.len());
    println!("  result: PASS");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vk_mapping_covers_common_keys() {
        assert_eq!(mask_for_vk(0x26), button::UP);
        assert_eq!(mask_for_vk(b'W' as u32), button::UP);
        assert_eq!(mask_for_vk(0x27), button::RIGHT);
        assert_eq!(mask_for_vk(b'D' as u32), button::RIGHT);
        assert_eq!(mask_for_vk(b'Z' as u32), button::A);
        assert_eq!(mask_for_vk(b'K' as u32), button::B);
        assert_eq!(mask_for_vk(0x0D), button::START);
        assert_eq!(mask_for_vk(b'5' as u32), button::COIN);
        assert_eq!(mask_for_vk(0x1B), 0);
    }

    #[test]
    fn rom_key_sanitizes() {
        assert_eq!(rom_key("Super Mario Bros. (U)"), "Super_Mario_Bros.__U_");
        assert_eq!(rom_key("demo"), "demo");
        assert_eq!(rom_key(""), "rom");
    }

    #[test]
    fn human_size_formats() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(40960), "40.0 KB");
        assert_eq!(human_size(3 * 1024 * 1024), "3.00 MB");
        assert_eq!(human_size(2 * 1024 * 1024 * 1024), "2.00 GB");
    }

    #[test]
    fn max_rom_size_allows_ps_discs() {
        // 原始 2352 字节/扇区的 .img 光盘镜像可达 200MB 以上，必须允许导入
        assert_eq!(max_rom_bytes_for(2), MAX_DISC_BYTES);
        assert!(218_162_112 <= max_rom_bytes_for(2));
        assert_eq!(max_rom_bytes_for(1), MAX_ROM_BYTES);
        assert_eq!(max_rom_bytes_for(4), MAX_ROM_BYTES);
    }

    #[test]
    fn rgba_to_gdi_keeps_channel_order() {
        // 核心像素数值 0xAABBGGRR（小端内存序 R,G,B,A）；
        // GDI 32bpp BI_RGB 期望小端内存序 B,G,R,X，即数值 0x00RRGGBB。
        // 水面蓝 (100,176,255) 不能被错成青色 (176,255,255)。
        let rgb = |r: u32, g: u32, b: u32| (0xFF << 24) | (b << 16) | (g << 8) | r;
        let gdi = rgba_to_gdi(rgb(0x64, 0xB0, 0xFF));
        // 小端内存第 0..2 字节依次是 B,G,R
        assert_eq!(gdi & 0xFF, 0xFF, "B 通道");
        assert_eq!((gdi >> 8) & 0xFF, 0xB0, "G 通道");
        assert_eq!((gdi >> 16) & 0xFF, 0x64, "R 通道");
        assert_eq!((gdi >> 24) & 0xFF, 0x00, "保留字节应为 0");
        // 纯白与纯黑不偏色
        assert_eq!(rgba_to_gdi(rgb(0xFF, 0xFF, 0xFF)) & 0x00FF_FFFF, 0xFF_FFFF);
        assert_eq!(rgba_to_gdi(rgb(0, 0, 0)) & 0x00FF_FFFF, 0);
    }
}
