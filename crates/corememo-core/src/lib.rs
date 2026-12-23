//! CoreMemoEmulator 核心抽象层（`corememo-core`）。
//!
//! 所有模拟器核心（FC、PS、后续的 PSP 等）都实现 [`Core`] trait，并由 [`CORES`] 注册表统一描述。
//! 上层（Android / iOS / Windows / Linux 前端）只依赖本 crate 的类型与 FFI 桥接层，不直接接触具体核心实现。

use std::fmt;

/// 统一手柄按键位定义。
///
/// 前端（触屏虚拟手柄、物理手柄、键盘映射）与核心共用这套位掩码，每个玩家占用一个 `u32`。
/// FC 只使用其中的 A/B/SELECT/START/方向键；PS / PSP 等核心可直接复用
/// X/Y/L1/R1/L2/R2/L3/R3 等按键位，无需改动前端接口。
pub mod button {
    pub const A: u32 = 1 << 0;
    pub const B: u32 = 1 << 1;
    pub const X: u32 = 1 << 2;
    pub const Y: u32 = 1 << 3;
    pub const SELECT: u32 = 1 << 4;
    pub const START: u32 = 1 << 5;
    pub const UP: u32 = 1 << 6;
    pub const DOWN: u32 = 1 << 7;
    pub const LEFT: u32 = 1 << 8;
    pub const RIGHT: u32 = 1 << 9;
    pub const L1: u32 = 1 << 10;
    pub const R1: u32 = 1 << 11;
    pub const L2: u32 = 1 << 12;
    pub const R2: u32 = 1 << 13;
    pub const L3: u32 = 1 << 14;
    pub const R3: u32 = 1 << 15;
    /// 呼出模拟器菜单（不属于主机原生按键，不传给核心）。
    pub const GUIDE: u32 = 1 << 16;
    /// 街机投币（每个玩家一个：玩家 0/1/2/3 的 COIN 分别对应 COIN1–COIN4；FC 等主机忽略）。
    pub const COIN: u32 = 1 << 17;
}

/// 核心家族 / 目标主机。数值与 FFI、ROM 扩展名映射表保持一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum CoreFamily {
    /// Famicom / NES
    Fc = 1,
    /// Sony PlayStation (PS1)
    Ps = 2,
    /// Sony PSP
    Psp = 3,
    /// 街机（CPS-1 / QSound）
    Arcade = 4,
}

impl CoreFamily {
    pub fn from_id(id: i32) -> Option<Self> {
        match id {
            1 => Some(CoreFamily::Fc),
            2 => Some(CoreFamily::Ps),
            3 => Some(CoreFamily::Psp),
            4 => Some(CoreFamily::Arcade),
            _ => None,
        }
    }
}

/// 核心描述信息（静态注册表条目）。
#[derive(Debug, Clone, Copy)]
pub struct CoreInfo {
    pub family: CoreFamily,
    /// 稳定的数字 ID，前端与 FFI 均使用该值。
    pub id: i32,
    /// 显示名称，例如 "Famicom / NES"。
    pub name: &'static str,
    /// 短名称，例如 "FC"。
    pub short_name: &'static str,
    /// 能力与限制说明。
    pub description: &'static str,
    /// 是否已经实现并可用；尚未实现的核心会在前端展示为“即将支持”。
    pub available: bool,
    /// 前端用于识别该主机 ROM 的文件扩展名（小写，不含点）。
    pub extensions: &'static [&'static str],
}

/// 全部核心的注册表，按 ID 升序排列。
pub static CORES: &[CoreInfo] = &[
    CoreInfo {
        family: CoreFamily::Fc,
        id: 1,
        name: "Famicom / NES",
        short_name: "FC",
        description: "6502 + 2C02 + APU, mappers 0/1/2/3/4/5/7/25/119/140",
        available: true,
        extensions: &["nes", "fds", "unf", "unif"],
    },
    CoreInfo {
        family: CoreFamily::Ps,
        id: 2,
        name: "PlayStation",
        short_name: "PS",
        description: "R3000A + GTE + GPU + SPU (HLE BIOS)",
        available: true,
        extensions: &["bin", "iso", "img", "exe"],
    },
    CoreInfo {
        family: CoreFamily::Psp,
        id: 3,
        name: "PlayStation Portable",
        short_name: "PSP",
        description: "Allegrex + GE + Media Engine",
        available: false,
        extensions: &["iso", "cso"],
    },
    CoreInfo {
        family: CoreFamily::Arcade,
        id: 4,
        name: "Arcade (CPS-1)",
        short_name: "街机",
        description: "CPS-1 / QSound: Cadillacs and Dinosaurs (恐龙快打)",
        available: true,
        extensions: &["zip"],
    },
];

/// 按数字 ID 查找核心描述。
pub fn core_info(id: i32) -> Option<&'static CoreInfo> {
    CORES.iter().find(|c| c.id == id)
}

/// 按文件扩展名（不含点，不区分大小写）查找候选核心，按注册表顺序返回。
pub fn cores_for_extension(ext: &str) -> Vec<&'static CoreInfo> {
    let ext = ext.trim_start_matches('.').to_ascii_lowercase();
    CORES.iter().filter(|c| c.extensions.iter().any(|e| *e == ext)).collect()
}

/// 核心层统一错误类型。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreError {
    /// 核心尚未实现或不存在。
    UnsupportedCore(i32),
    /// ROM 文件格式不合法。
    InvalidRom(String),
    /// 卡带 / 光盘镜像使用了尚未实现的 mapper 或特性。
    UnsupportedFeature(String),
    /// 主机视频制式暂不支持（如 PAL）。
    UnsupportedSystem(String),
    /// 尚未载入 ROM。
    NoRom,
    /// 存档状态数据损坏或不兼容。
    InvalidState(String),
    /// 其他错误。
    Other(String),
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CoreError::UnsupportedCore(id) => write!(f, "核心 {id} 尚未实现"),
            CoreError::InvalidRom(msg) => write!(f, "无效的 ROM：{msg}"),
            CoreError::UnsupportedFeature(msg) => write!(f, "暂不支持的特性：{msg}"),
            CoreError::UnsupportedSystem(msg) => write!(f, "暂不支持的主机类型：{msg}"),
            CoreError::NoRom => write!(f, "尚未载入 ROM"),
            CoreError::InvalidState(msg) => write!(f, "存档状态无效：{msg}"),
            CoreError::Other(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for CoreError {}

/// 所有模拟器核心的统一接口。
///
/// 约定：
/// * 帧缓冲为 `width * height` 个 `u32`，内存字节序为 RGBA8888
///   （小端机上 `u32 = 0xAABBGGRR`），可直接拷贝给 Android `Bitmap` / iOS `CGImage` / 桌面位图。
/// * 音频由核心在 [`Core::run_frame`] 中产生，通过 [`Core::take_audio`] 取走，
///   格式为交错立体声 `i16`（`[L, R, L, R, ...]`），采样率由 [`Core::audio_rate`] 给出。
/// * 前端每帧构造一次按键位掩码数组传入，核心不持有任何输入设备状态。
pub trait Core: Send {
    /// 核心描述信息。
    fn info(&self) -> CoreInfo;

    /// 载入 ROM。成功后核心处于可运行状态。
    fn load_rom(&mut self, rom: &[u8]) -> Result<(), CoreError>;

    /// 复位主机（保留已载入的介质，清空内存）。
    fn reset(&mut self);

    /// 运行一帧。`buttons[p]` 为第 p 个玩家的按键位掩码（见 [`button`]）。
    fn run_frame(&mut self, buttons: &[u32; 4]);

    /// 当前帧缓冲（RGBA8888，行优先，无额外 padding）。
    fn framebuffer(&self) -> &[u32];

    fn frame_width(&self) -> usize;

    fn frame_height(&self) -> usize;

    /// 音频采样率（Hz）。
    fn audio_rate(&self) -> u32;

    /// 取走自上次调用以来产生的全部音频采样（交错立体声 i16），追加到 `out`。
    fn take_audio(&mut self, out: &mut Vec<i16>);

    /// 序列化完整运行状态（用于即时存档）。
    fn save_state(&mut self) -> Result<Vec<u8>, CoreError>;

    /// 从即时存档恢复运行状态。
    fn load_state(&mut self, data: &[u8]) -> Result<(), CoreError>;

    /// 电池存档（SRAM）内容；没有电池存档的卡带返回 `None`。
    fn sram(&self) -> Option<&[u8]> {
        None
    }

    /// 写入电池存档内容；卡带不支持时返回 `false`。
    fn set_sram(&mut self, _data: &[u8]) -> bool {
        false
    }

    /// 调试用：读取 CPU 地址空间（无副作用），供测试与调试器使用。
    fn debug_read(&self, _addr: u32) -> Option<u8> {
        None
    }
}

/// 即时存档 / SRAM 的简单二进制写入器（小端）。
#[derive(Default)]
pub struct StateWriter {
    buf: Vec<u8>,
}

impl StateWriter {
    pub fn new() -> Self {
        Self { buf: Vec::with_capacity(64 * 1024) }
    }

    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn bool(&mut self, v: bool) {
        self.buf.push(v as u8);
    }

    pub fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn bytes(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    pub fn into_inner(self) -> Vec<u8> {
        self.buf
    }
}

/// 与 [`StateWriter`] 对应的读取器。
pub struct StateReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> StateReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], CoreError> {
        if self.remaining() < n {
            return Err(CoreError::InvalidState("unexpected end of state".into()));
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    pub fn u8(&mut self) -> Result<u8, CoreError> {
        Ok(self.take(1)?[0])
    }

    pub fn bool(&mut self) -> Result<bool, CoreError> {
        Ok(self.u8()? != 0)
    }

    pub fn u16(&mut self) -> Result<u16, CoreError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn u32(&mut self) -> Result<u32, CoreError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn u64(&mut self) -> Result<u64, CoreError> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], CoreError> {
        self.take(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_ids_are_resolvable() {
        assert!(core_info(1).is_some());
        assert!(core_info(2).is_some());
        assert!(core_info(3).is_some());
        assert!(core_info(99).is_none());
        assert!(CORES.iter().any(|c| c.id == 1 && c.available));
        assert!(CORES.iter().any(|c| c.id == 2 && c.available));
        assert!(CORES.iter().any(|c| c.id == 3 && !c.available));
    }

    #[test]
    fn extension_lookup() {
        let fc = cores_for_extension("NES");
        assert_eq!(fc.len(), 1);
        assert_eq!(fc[0].id, 1);
        let ps = cores_for_extension(".iso");
        assert_eq!(ps[0].id, 2);
        assert!(cores_for_extension("xyz").is_empty());
    }

    #[test]
    fn state_roundtrip() {
        let mut w = StateWriter::new();
        w.u8(0x12);
        w.bool(true);
        w.u16(0xBEEF);
        w.u32(0xDEADBEEF);
        w.u64(0x0123456789ABCDEF);
        w.bytes(b"hello");
        let data = w.into_inner();

        let mut r = StateReader::new(&data);
        assert_eq!(r.u8().unwrap(), 0x12);
        assert!(r.bool().unwrap());
        assert_eq!(r.u16().unwrap(), 0xBEEF);
        assert_eq!(r.u32().unwrap(), 0xDEADBEEF);
        assert_eq!(r.u64().unwrap(), 0x0123456789ABCDEF);
        assert_eq!(r.bytes(5).unwrap(), b"hello");
        assert!(r.u8().is_err());
    }
}
