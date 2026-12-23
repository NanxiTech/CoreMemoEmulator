//! CoreMemoEmulator FFI 层（`corememo-ffi`，产物名 `corememo`）。
//!
//! 同时服务所有平台前端：
//! * C ABI（`extern "C"`）：iOS（Swift / Objective-C bridging header）、Windows、Linux 桌面前端；
//! * JNI：Android（Kotlin 通过 `com.corememo.app.emu.NativeCore` 调用）。
//!
//! 所有跨 FFI 的调用都用 `catch_unwind` 包裹，避免 Rust panic 穿越 FFI 边界导致进程崩溃。
//! 文本统一为 UTF-8（不保证以 NUL 结尾，均带长度参数）。

use corememo_core::{Core, CoreError, CoreInfo, CORES};
use corememo_arcade::ArcadeCore;
use corememo_fc::FcCore;
use corememo_ps::PsCore;
use std::os::raw::{c_char, c_int};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::sync::OnceLock;

#[cfg(target_os = "android")]
mod jni_bridge;

// ---------------------------------------------------------------------------
// 错误码（与 include/corememo.h 保持一致）
// ---------------------------------------------------------------------------

pub const CM_OK: c_int = 0;
pub const CM_ERR_INVALID_ARG: c_int = -1;
pub const CM_ERR_UNSUPPORTED_CORE: c_int = -2;
pub const CM_ERR_INVALID_ROM: c_int = -3;
pub const CM_ERR_UNSUPPORTED_FEATURE: c_int = -4;
pub const CM_ERR_UNSUPPORTED_SYSTEM: c_int = -5;
pub const CM_ERR_NO_ROM: c_int = -6;
pub const CM_ERR_INVALID_STATE: c_int = -7;
pub const CM_ERR_PANIC: c_int = -100;

pub fn error_code(e: &CoreError) -> c_int {
    match e {
        CoreError::UnsupportedCore(_) => CM_ERR_UNSUPPORTED_CORE,
        CoreError::InvalidRom(_) => CM_ERR_INVALID_ROM,
        CoreError::UnsupportedFeature(_) => CM_ERR_UNSUPPORTED_FEATURE,
        CoreError::UnsupportedSystem(_) => CM_ERR_UNSUPPORTED_SYSTEM,
        CoreError::NoRom => CM_ERR_NO_ROM,
        CoreError::InvalidState(_) => CM_ERR_INVALID_STATE,
        CoreError::Other(_) => CM_ERR_INVALID_ARG,
    }
}

fn guard<F: FnOnce() -> c_int>(f: F) -> c_int {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(v) => v,
        Err(_) => CM_ERR_PANIC,
    }
}

// ---------------------------------------------------------------------------
// 会话
// ---------------------------------------------------------------------------

/// 一个模拟器会话 = 一个已创建的核心实例 + 当前按键状态。
///
/// 前端在 UI 线程创建 / 销毁；所有对同一会话的调用应在同一线程完成（Android 中为模拟线程）。
pub struct Session {
    core: Box<dyn Core>,
    buttons: [u32; 4],
    /// 上一次 `take_audio` 尚未被调用方取走的音频采样（交错立体声 i16）。
    audio_pending: Vec<i16>,
}

impl Session {
    fn create(core_id: c_int) -> Result<Self, CoreError> {
        let core: Box<dyn Core> = match core_id {
            1 => Box::new(FcCore::new()),
            2 => Box::new(PsCore::new()),
            4 => Box::new(ArcadeCore::new()),
            other => return Err(CoreError::UnsupportedCore(other)),
        };
        Ok(Self { core, buttons: [0; 4], audio_pending: Vec::new() })
    }

    fn load_rom(&mut self, data: &[u8]) -> Result<(), CoreError> {
        self.audio_pending.clear();
        self.buttons = [0; 4];
        self.core.load_rom(data)
    }

    /// 运行一帧，并把音频追加到 `audio_pending`。
    fn run_frame(&mut self) -> c_int {
        self.core.run_frame(&self.buttons);
        self.core.take_audio(&mut self.audio_pending);
        // 防止前端长期不取音频导致内存无限增长（保留最近约 4 秒）
        const MAX_SAMPLES: usize = 48_000 * 2 * 4;
        if self.audio_pending.len() > MAX_SAMPLES {
            let cut = self.audio_pending.len() - MAX_SAMPLES;
            self.audio_pending.drain(..cut);
        }
        CM_OK
    }

    /// 从 `audio_pending` 取走最多 `out.len()/2` 帧立体声采样，返回写入的 i16 数量。
    fn take_audio(&mut self, out: &mut [i16]) -> usize {
        let want = out.len().min(self.audio_pending.len());
        out[..want].copy_from_slice(&self.audio_pending[..want]);
        self.audio_pending.drain(..want);
        want
    }

    fn framebuffer(&self) -> &[u32] {
        self.core.framebuffer()
    }

    fn save_state(&mut self) -> Result<Vec<u8>, CoreError> {
        self.core.save_state()
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), CoreError> {
        self.audio_pending.clear();
        self.core.load_state(data)
    }
}

// ---------------------------------------------------------------------------
// 核心注册表（C 视图）
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CmStr {
    pub ptr: *const c_char,
    pub len: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CmCoreInfo {
    pub id: c_int,
    /// 家族 ID：1=FC 2=PS 3=PSP
    pub family: c_int,
    /// 1 = 已实现可用；0 = 规划中
    pub available: c_int,
    pub name: CmStr,
    pub short_name: CmStr,
    pub description: CmStr,
    pub extensions: *const CmStr,
    pub extension_count: c_int,
}

struct CoreTable {
    infos: Vec<CmCoreInfo>,
    // 保持扩展名数组的内存稳定
    _ext: Vec<Vec<CmStr>>,
}

unsafe impl Sync for CoreTable {}
unsafe impl Send for CoreTable {}

fn cm_str(s: &'static str) -> CmStr {
    CmStr { ptr: s.as_ptr() as *const c_char, len: s.len() as c_int }
}

fn core_table() -> &'static CoreTable {
    static TABLE: OnceLock<CoreTable> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut ext: Vec<Vec<CmStr>> = Vec::new();
        let mut infos: Vec<CmCoreInfo> = Vec::new();
        for c in CORES {
            let mut e: Vec<CmStr> = Vec::new();
            for x in c.extensions {
                e.push(CmStr { ptr: x.as_ptr() as *const c_char, len: x.len() as c_int });
            }
            ext.push(e);
            infos.push(CmCoreInfo {
                id: c.id as c_int,
                family: c.family as c_int,
                available: c.available as c_int,
                name: cm_str(c.name),
                short_name: cm_str(c.short_name),
                description: cm_str(c.description),
                extensions: ptr::null(),
                extension_count: c.extensions.len() as c_int,
            });
        }
        // 第二遍：把扩展名数组指针指向已稳定的 Vec 缓冲区
        for (i, c) in CORES.iter().enumerate() {
            infos[i].extensions = ext[i].as_ptr();
            let _ = c;
        }
        CoreTable { infos, _ext: ext }
    })
}

// ---------------------------------------------------------------------------
// C ABI：版本与核心注册表
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn cm_api_version() -> c_int {
    1
}

/// 注册的核心数量。
#[no_mangle]
pub extern "C" fn cm_core_count() -> c_int {
    CORES.len() as c_int
}

/// 按下标取得核心信息（稳定指针，进程生命周期内有效）；越界返回 NULL。
#[no_mangle]
pub extern "C" fn cm_core_info(index: c_int) -> *const CmCoreInfo {
    let table = core_table();
    match table.infos.get(index.max(0) as usize) {
        Some(i) => i as *const CmCoreInfo,
        None => ptr::null(),
    }
}

/// 按核心 ID 取核心信息；不存在返回 NULL。
#[no_mangle]
pub extern "C" fn cm_core_find(id: c_int) -> *const CmCoreInfo {
    let table = core_table();
    match table.infos.iter().find(|i| i.id == id) {
        Some(i) => i as *const CmCoreInfo,
        None => ptr::null(),
    }
}

/// 把核心信息格式化为 UTF-8 文本写入 `buf`，返回写入字节数（不含结尾 NUL）；缓冲不足时返回所需长度。
/// 格式：`id\tshort_name\tavailable\tname\text1,ext2\tdescription`（JNI 侧复用同一格式）。
pub fn format_core_info(c: &CoreInfo) -> String {
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}",
        c.id,
        c.short_name,
        if c.available { 1 } else { 0 },
        c.name,
        c.extensions.join(","),
        c.description
    )
}

#[no_mangle]
pub unsafe extern "C" fn cm_core_info_text(index: c_int, buf: *mut c_char, buf_len: c_int) -> c_int {
    guard(|| {
        let Some(c) = CORES.get(index.max(0) as usize) else { return CM_ERR_INVALID_ARG };
        let text = format_core_info(c);
        let bytes = text.as_bytes();
        if !buf.is_null() && buf_len > 0 {
            let n = bytes.len().min(buf_len as usize - 1);
            ptr::copy_nonoverlapping(bytes.as_ptr(), buf as *mut u8, n);
            *(buf as *mut u8).add(n) = 0;
        }
        bytes.len() as c_int
    })
}

// ---------------------------------------------------------------------------
// C ABI：会话生命周期
// ---------------------------------------------------------------------------

/// 创建会话。目前仅支持 FC（id=1）；未实现的核心返回 NULL。
#[no_mangle]
pub extern "C" fn cm_session_create(core_id: c_int) -> *mut Session {
    match catch_unwind(AssertUnwindSafe(|| match Session::create(core_id) {
        Ok(s) => Box::into_raw(Box::new(s)),
        Err(_) => ptr::null_mut(),
    })) {
        Ok(p) => p,
        Err(_) => ptr::null_mut(),
    }
}

/// 销毁会话。
#[no_mangle]
pub unsafe extern "C" fn cm_session_destroy(session: *mut Session) {
    if session.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        drop(Box::from_raw(session));
    }));
}

/// 载入 ROM（iNES 数据）。
#[no_mangle]
pub unsafe extern "C" fn cm_load_rom(session: *mut Session, data: *const u8, len: usize) -> c_int {
    guard(|| {
        let Some(s) = session.as_mut() else { return CM_ERR_INVALID_ARG };
        if data.is_null() && len > 0 {
            return CM_ERR_INVALID_ARG;
        }
        let bytes = if len == 0 { &[][..] } else { std::slice::from_raw_parts(data, len) };
        match s.load_rom(bytes) {
            Ok(()) => CM_OK,
            Err(e) => error_code(&e),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn cm_reset(session: *mut Session) {
    if let Some(s) = session.as_mut() {
        let _ = catch_unwind(AssertUnwindSafe(|| s.core.reset()));
    }
}

/// 逐玩家设置按键位掩码（见 `CM_BUTTON_*`）。
#[no_mangle]
pub unsafe extern "C" fn cm_set_buttons(session: *mut Session, player: c_int, mask: u32) {
    if let Some(s) = session.as_mut() {
        if (0..4).contains(&player) {
            s.buttons[player as usize] = mask;
        }
    }
}

/// 用一次性数组设置 4 个玩家的按键并运行一帧（`buttons` 可为 NULL 表示全部松开）。
#[no_mangle]
pub unsafe extern "C" fn cm_run_frame(
    session: *mut Session,
    buttons: *const u32,
    player_count: c_int,
) -> c_int {
    guard(|| {
        let Some(s) = session.as_mut() else { return CM_ERR_INVALID_ARG };
        if !buttons.is_null() {
            let n = player_count.clamp(0, 4) as usize;
            for i in 0..n {
                s.buttons[i] = *buttons.add(i);
            }
            for b in s.buttons.iter_mut().skip(n) {
                *b = 0;
            }
        }
        s.run_frame()
    })
}

/// 不改变按键，按当前按键状态运行一帧（JNI 路径使用）。
#[no_mangle]
pub unsafe extern "C" fn cm_run_frame_current(session: *mut Session) -> c_int {
    guard(|| match session.as_mut() {
        Some(s) => s.run_frame(),
        None => CM_ERR_INVALID_ARG,
    })
}

#[no_mangle]
pub unsafe extern "C" fn cm_frame_width(session: *const Session) -> c_int {
    match session.as_ref() {
        Some(s) => s.core.frame_width() as c_int,
        None => 0,
    }
}

#[no_mangle]
pub unsafe extern "C" fn cm_frame_height(session: *const Session) -> c_int {
    match session.as_ref() {
        Some(s) => s.core.frame_height() as c_int,
        None => 0,
    }
}

/// 帧缓冲指针（RGBA8888 字节序，`width * height` 个 u32），会话销毁前有效。
#[no_mangle]
pub unsafe extern "C" fn cm_framebuffer(session: *const Session) -> *const u32 {
    match session.as_ref() {
        Some(s) => s.framebuffer().as_ptr(),
        None => ptr::null(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn cm_audio_rate(session: *const Session) -> c_int {
    match session.as_ref() {
        Some(s) => s.core.audio_rate() as c_int,
        None => 0,
    }
}

/// 取走音频采样（交错立体声 i16）。`max_shorts` 为缓冲可容纳的 i16 数量。
/// 返回实际写入的 i16 数量；0 表示当前没有待取数据。
#[no_mangle]
pub unsafe extern "C" fn cm_take_audio(
    session: *mut Session,
    out: *mut i16,
    max_shorts: usize,
) -> c_int {
    guard(|| {
        let Some(s) = session.as_mut() else { return CM_ERR_INVALID_ARG };
        if out.is_null() || max_shorts == 0 {
            return 0;
        }
        let slice = std::slice::from_raw_parts_mut(out, max_shorts);
        s.take_audio(slice) as c_int
    })
}

/// 返回当前待取音频的 i16 数量（不取走），用于预分配缓冲。
#[no_mangle]
pub unsafe extern "C" fn cm_audio_pending(session: *const Session) -> c_int {
    match session.as_ref() {
        Some(s) => s.audio_pending.len() as c_int,
        None => 0,
    }
}

/// 序列化即时存档：成功返回 0，并通过 `out_data` / `out_len` 返回堆缓冲（用 `cm_free_buffer` 释放）。
#[no_mangle]
pub unsafe extern "C" fn cm_save_state(
    session: *mut Session,
    out_data: *mut *mut u8,
    out_len: *mut usize,
) -> c_int {
    guard(|| {
        let Some(s) = session.as_mut() else { return CM_ERR_INVALID_ARG };
        if out_data.is_null() || out_len.is_null() {
            return CM_ERR_INVALID_ARG;
        }
        match s.save_state() {
            Ok(vec) => {
                let mut boxed = vec.into_boxed_slice();
                let len = boxed.len();
                let ptr = boxed.as_mut_ptr();
                std::mem::forget(boxed);
                *out_data = ptr;
                *out_len = len;
                CM_OK
            }
            Err(e) => error_code(&e),
        }
    })
}

/// 释放 `cm_save_state` 返回的缓冲。
#[no_mangle]
pub unsafe extern "C" fn cm_free_buffer(ptr: *mut u8, len: usize) {
    if !ptr.is_null() && len > 0 {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            drop(Vec::from_raw_parts(ptr, len, len));
        }));
    }
}

/// 读取即时存档。
#[no_mangle]
pub unsafe extern "C" fn cm_load_state(
    session: *mut Session,
    data: *const u8,
    len: usize,
) -> c_int {
    guard(|| {
        let Some(s) = session.as_mut() else { return CM_ERR_INVALID_ARG };
        if data.is_null() && len > 0 {
            return CM_ERR_INVALID_ARG;
        }
        let bytes = if len == 0 { &[][..] } else { std::slice::from_raw_parts(data, len) };
        match s.load_state(bytes) {
            Ok(()) => CM_OK,
            Err(e) => error_code(&e),
        }
    })
}

/// 电池存档（SRAM）指针；没有电池存档或尚未载入 ROM 时返回 NULL 且 `*out_len = 0`。
#[no_mangle]
pub unsafe extern "C" fn cm_sram(session: *const Session, out_len: *mut usize) -> *const u8 {
    if !out_len.is_null() {
        *out_len = 0;
    }
    let Some(s) = session.as_ref() else { return ptr::null() };
    match s.core.sram() {
        Some(data) => {
            if !out_len.is_null() {
                *out_len = data.len();
            }
            data.as_ptr()
        }
        None => ptr::null(),
    }
}

/// 写入电池存档数据。
#[no_mangle]
pub unsafe extern "C" fn cm_load_sram(
    session: *mut Session,
    data: *const u8,
    len: usize,
) -> c_int {
    guard(|| {
        let Some(s) = session.as_mut() else { return CM_ERR_INVALID_ARG };
        if data.is_null() && len > 0 {
            return CM_ERR_INVALID_ARG;
        }
        let bytes = if len == 0 { &[][..] } else { std::slice::from_raw_parts(data, len) };
        if s.core.set_sram(bytes) {
            CM_OK
        } else {
            CM_ERR_UNSUPPORTED_FEATURE
        }
    })
}

/// 调试读取（CPU 地址空间，无副作用）。成功返回 0 并写入 `*out_val`。
#[no_mangle]
pub unsafe extern "C" fn cm_debug_read(
    session: *const Session,
    addr: u32,
    out_val: *mut u8,
) -> c_int {
    guard(|| {
        let Some(s) = session.as_ref() else { return CM_ERR_INVALID_ARG };
        if out_val.is_null() {
            return CM_ERR_INVALID_ARG;
        }
        match s.core.debug_read(addr) {
            Some(v) => {
                *out_val = v;
                CM_OK
            }
            None => CM_ERR_NO_ROM,
        }
    })
}

/// 供 JNI 层复用：格式化核心信息。
#[cfg(target_os = "android")]
pub(crate) fn rust_core_info_text(index: c_int) -> Option<String> {
    CORES.get(index.max(0) as usize).map(format_core_info)
}
