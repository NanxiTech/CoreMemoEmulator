//! Windows 图形界面（Win32 + GDI + WinMM + XInput）。
//!
//! 单窗口两种模式：
//! * 游戏库：自绘列表，支持鼠标 / 键盘 / 拖放 / 文件对话框导入；
//! * 游戏：GDI `StretchDIBits` 最近邻等比渲染核心帧缓冲，音频走 `waveOut`，输入来自键盘与 XInput 手柄。

use crate::app::{self, Paths, RomEntry, Session};
use crate::audio::AudioOut;
use crate::gamepad;
use corememo_core::CORES;
use std::fs;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreateSolidBrush,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC, GetDeviceCaps, GetMonitorInfoW,
    GetStockObject, InvalidateRect, MonitorFromRect, MonitorFromWindow, ReleaseDC,
    SelectObject, SetBkMode, SetStretchBltMode, SetTextColor, StretchDIBits,
    UpdateWindow, BITMAPINFO, BITMAPINFOHEADER, COLORONCOLOR, DEFAULT_GUI_FONT, DIB_RGB_COLORS,
    DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, DT_WORDBREAK, HDC, HFONT, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OPENFILENAMEW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
    OFN_PATHMUSTEXIST,
};
use windows_sys::Win32::UI::Shell::{
    DragAcceptFiles, DragFinish, DragQueryFileW, ShellExecuteW, HDROP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, AppendMenuW, CheckMenuItem, CreateMenu, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyWindow, DispatchMessageW, EnableMenuItem, GetClientRect,
    GetMessageW, GetWindowLongPtrW, GetWindowPlacement, IsWindow, LoadCursorW, LoadIconW,
    MessageBoxW, PeekMessageW, SetForegroundWindow,
    PostMessageW, PostQuitMessage, RegisterClassExW, SetMenu, SetProcessDPIAware,
    SetWindowLongPtrW, SetWindowPlacement, SetWindowPos, SetWindowTextW, ShowWindow,
    TranslateMessage, CREATESTRUCTW, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT,
    GWLP_USERDATA, GWL_STYLE, IDC_ARROW, IDI_APPLICATION, MB_ICONINFORMATION, MB_OK,
    MF_BYCOMMAND, MF_CHECKED, MF_ENABLED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, MINMAXINFO, MSG, PM_REMOVE, SWP_FRAMECHANGED, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SW_SHOW, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_DESTROY,
    WM_DROPFILES, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEWHEEL, WM_NCCREATE, WM_PAINT, WM_QUIT, WM_SIZE,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSEXW, WINDOWPLACEMENT, WS_EX_ACCEPTFILES,
    WS_OVERLAPPEDWINDOW, WS_POPUP, WS_VISIBLE,
};

#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(uperiod: u32) -> u32;
    fn timeEndPeriod(uperiod: u32) -> u32;
}

#[link(name = "user32")]
extern "system" {
    fn EnableWindow(hwnd: HWND, enable: i32) -> i32;
}

// 菜单命令 ID
const ID_OPEN_ROM: u32 = 1001;
const ID_BACK_LIBRARY: u32 = 1002;
const ID_EXIT: u32 = 1003;
const ID_REFRESH: u32 = 1004;
const ID_SAVE_BASE: u32 = 1101;
const ID_LOAD_BASE: u32 = 1201;
const ID_RESET: u32 = 1301;
const ID_MUTE: u32 = 1302;
const ID_FULLSCREEN: u32 = 1303;
const ID_HUD: u32 = 1304;
const ID_COIN: u32 = 1305;
const ID_PLAYER_BASE: u32 = 1310;
const ID_HELP: u32 = 1401;
const ID_ABOUT: u32 = 1402;
const ID_DISCLAIMER: u32 = 1403;

/// GitHub Releases API：启动时检查是否有更新。
const UPDATE_CHECK_URL: &str = "https://api.github.com/repos/NanxiTech/CoreMemoEmulator/releases/latest";
/// 没有 Release 时回退到仓库根目录的 VERSION 文件（纯文本版本号）。
const VERSION_URL: &str = "https://raw.githubusercontent.com/NanxiTech/CoreMemoEmulator/main/VERSION";

/// 60.099 fps（NTSC FC 帧率），使 48 kHz 音频的产出与 waveOut 的消费速率一致。
const FRAME_NS: u64 = 16_639_000;
const VK_ESCAPE: u32 = 0x1B;
const VK_RETURN: u32 = 0x0D;
const VK_UP: u32 = 0x26;
const VK_DOWN: u32 = 0x28;
const VK_F1: u32 = 0x70;
const VK_F4: u32 = 0x73;
const VK_F5: u32 = 0x74;
const VK_F8: u32 = 0x77;
const VK_F9: u32 = 0x78;
const VK_F10: u32 = 0x79;
const VK_F11: u32 = 0x7A;
const VK_F12: u32 = 0x7B;
const VK_O: u32 = b'O' as u32;

type Rgb = (u8, u8, u8);

const C_BG: Rgb = (15, 17, 23);
const C_LINE: Rgb = (38, 45, 62);
const C_CARD: Rgb = (25, 31, 45);
const C_CARD_UNAVAILABLE: Rgb = (21, 24, 33);
const C_CARD_SELECTED: Rgb = (37, 84, 178);
const C_TEXT: Rgb = (236, 240, 247);
const C_MUTED: Rgb = (140, 150, 170);
const C_DIM: Rgb = (100, 108, 126);
const C_ACCENT: Rgb = (94, 234, 168);
const C_BADGE_OK_BG: Rgb = (26, 66, 54);
const C_BADGE_NA_BG: Rgb = (44, 45, 54);
const C_BADGE_NA_FG: Rgb = (168, 170, 182);
const C_FOOTER: Rgb = (19, 23, 32);
const C_TOAST_BG: Rgb = (10, 12, 16);
const C_BLACK: Rgb = (0, 0, 0);
const C_WHITE: Rgb = (255, 255, 255);

// ---------------------------------------------------------------------------
// 小工具
// ---------------------------------------------------------------------------

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wr(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// 更新检查结果。
#[derive(Debug)]
enum UpdateStatus {
    Newer(String),
    UpToDate,
    Failed,
}

/// 从 GitHub Releases 的 JSON 中取出 tag_name。
fn parse_tag_name(json: &str) -> Option<String> {
    let key = "\"tag_name\"";
    let start = json.find(key)? + key.len();
    let rest = &json[start..];
    let colon = rest.find(':')?;
    let rest = rest[colon + 1..].trim_start();
    let quote = rest.find('"')?;
    let rest = &rest[quote + 1..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// 解析 `v0.1.0` / `0.1.0-beta` 为可比较的三元组。
fn version_tuple(s: &str) -> Option<(u64, u64, u64)> {
    let s = s
        .trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()?;
    let mut it = s.split('.');
    let major = it.next()?.parse().ok()?;
    let minor = it.next().unwrap_or("0").parse().ok()?;
    let patch = it.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

fn is_newer_version(remote: &str, local: &str) -> bool {
    match (version_tuple(remote), version_tuple(local)) {
        (Some(r), Some(l)) => r > l,
        _ => false,
    }
}

fn fetch_text(url: &str) -> Option<String> {
    let mut resp = match ureq::get(url)
        .header(
            "User-Agent",
            &format!("CoreMemoEmulator/{}", env!("CARGO_PKG_VERSION")),
        )
        .header("Accept", "application/vnd.github+json, text/plain")
        .call()
    {
        Ok(r) => r,
        Err(_) => return None,
    };
    resp.body_mut().read_to_string().ok()
}

/// 后台线程检查 GitHub：优先 Releases，失败时回退仓库 VERSION 文件；网络失败静默。
fn check_github_update() -> UpdateStatus {
    let latest = fetch_text(UPDATE_CHECK_URL)
        .and_then(|body| parse_tag_name(&body))
        .or_else(|| {
            fetch_text(VERSION_URL)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
    match latest {
        Some(tag) if is_newer_version(&tag, env!("CARGO_PKG_VERSION")) => {
            UpdateStatus::Newer(tag)
        }
        Some(_) => UpdateStatus::UpToDate,
        None => UpdateStatus::Failed,
    }
}

fn spawn_update_check() -> Receiver<UpdateStatus> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(check_github_update());
    });
    rx
}

/// 关于窗口位置的持久化文件（数据根目录），跨进程记住上次关闭位置。
fn about_placement_path(paths: &Paths) -> PathBuf {
    paths.root.join("about-window.txt")
}

/// 解析 `left top right bottom showCmd` 文本为窗口位置。
fn parse_about_placement(text: &str) -> Option<WINDOWPLACEMENT> {
    let mut it = text.split_whitespace();
    let left: i32 = it.next()?.parse().ok()?;
    let top: i32 = it.next()?.parse().ok()?;
    let right: i32 = it.next()?.parse().ok()?;
    let bottom: i32 = it.next()?.parse().ok()?;
    let show_cmd: u32 = it.next()?.parse().ok()?;
    if right <= left || bottom <= top {
        return None;
    }
    let mut pl: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
    pl.length = size_of::<WINDOWPLACEMENT>() as u32;
    // 最小化 / 隐藏状态不适合作为“打开位置”，统一按普通显示恢复。
    pl.showCmd = if show_cmd == 0 || show_cmd == 6 {
        SW_SHOW as u32
    } else {
        show_cmd
    };
    pl.rcNormalPosition = RECT {
        left,
        top,
        right,
        bottom,
    };
    Some(pl)
}

fn load_about_placement(path: &Path) -> Option<WINDOWPLACEMENT> {
    let text = fs::read_to_string(path).ok()?;
    parse_about_placement(&text)
}

/// 将保存的位置限制到最接近的显示器工作区，避免分辨率变化后窗口跑出屏幕。
fn clamp_about_placement(mut pl: WINDOWPLACEMENT) -> WINDOWPLACEMENT {
    unsafe {
        let rc = pl.rcNormalPosition;
        let mon = MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) != 0 {
            let work = mi.rcWork;
            let work_w = (work.right - work.left).max(1);
            let work_h = (work.bottom - work.top).max(1);
            let w = (rc.right - rc.left).clamp(1, work_w);
            let h = (rc.bottom - rc.top).clamp(1, work_h);
            let left = if w >= work_w {
                work.left
            } else {
                rc.left.max(work.left).min(work.right - w)
            };
            let top = if h >= work_h {
                work.top
            } else {
                rc.top.max(work.top).min(work.bottom - h)
            };
            pl.rcNormalPosition = RECT {
                left,
                top,
                right: left + w,
                bottom: top + h,
            };
        }
    }
    pl
}

fn save_about_placement(path: &Path, hwnd: HWND) {
    unsafe {
        let mut pl: WINDOWPLACEMENT = std::mem::zeroed();
        pl.length = size_of::<WINDOWPLACEMENT>() as u32;
        if GetWindowPlacement(hwnd, &mut pl) == 0 {
            return;
        }
        let rc = pl.rcNormalPosition;
        if rc.right <= rc.left || rc.bottom <= rc.top {
            return;
        }
        let text = format!(
            "{} {} {} {} {}\n",
            rc.left, rc.top, rc.right, rc.bottom, pl.showCmd
        );
        let _ = fs::write(path, text);
    }
}

fn rgb(c: Rgb) -> u32 {
    (c.0 as u32) | ((c.1 as u32) << 8) | ((c.2 as u32) << 16)
}

unsafe fn fill_rect(hdc: HDC, x: i32, y: i32, w: i32, h: i32, color: Rgb) {
    if w <= 0 || h <= 0 {
        return;
    }
    let brush = CreateSolidBrush(rgb(color));
    let rc = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    FillRect(hdc, &rc, brush);
    DeleteObject(brush as HGDIOBJ);
}

unsafe fn draw_text(
    hdc: HDC,
    font: HFONT,
    text: &str,
    color: Rgb,
    rc: &mut RECT,
    flags: u32,
) -> i32 {
    let old = SelectObject(hdc, font as HGDIOBJ);
    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, rgb(color));
    let buf = wr(text);
    let r = DrawTextW(hdc, buf.as_ptr(), buf.len() as i32, rc, flags);
    SelectObject(hdc, old);
    r
}

/// 在 (x, y) 处绘制一行文本并把 y 推进行高。
unsafe fn draw_about_line(
    hdc: HDC,
    font: HFONT,
    x: i32,
    width: i32,
    y: &mut i32,
    lh: i32,
    text: &str,
    color: Rgb,
    flags: u32,
) {
    let mut r = RECT {
        left: x,
        top: *y,
        right: x + width,
        bottom: *y + lh,
    };
    draw_text(hdc, font, text, color, &mut r, flags);
    *y += lh;
}

unsafe fn measure_text(hdc: HDC, font: HFONT, text: &str) -> (i32, i32) {
    let old = SelectObject(hdc, font as HGDIOBJ);
    let buf = wr(text);
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    DrawTextW(
        hdc,
        buf.as_ptr(),
        buf.len() as i32,
        &mut rc,
        DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
    );
    SelectObject(hdc, old);
    (rc.right - rc.left, rc.bottom - rc.top)
}

/// 4:3 等比适配：能整数倍放大时优先整数倍（像素清晰），否则浮点适配。
fn fit_rect(cw: i32, ch: i32, fw: i32, fh: i32) -> (i32, i32, i32, i32) {
    if cw <= 0 || ch <= 0 || fw <= 0 || fh <= 0 {
        return (0, 0, 0, 0);
    }
    let s = (cw / fw).min(ch / fh);
    if s >= 1 {
        let dw = fw * s;
        let dh = fh * s;
        ((cw - dw) / 2, (ch - dh) / 2, dw, dh)
    } else {
        let scale = (cw as f32 / fw as f32).min(ch as f32 / fh as f32);
        let dw = (fw as f32 * scale).round().max(1.0) as i32;
        let dh = (fh as f32 * scale).round().max(1.0) as i32;
        ((cw - dw) / 2, (ch - dh) / 2, dw, dh)
    }
}

unsafe fn append_item(menu: windows_sys::Win32::UI::WindowsAndMessaging::HMENU, flags: u32, id: u32, text: &str) {
    let t = w(text);
    AppendMenuW(menu, flags, id as usize, t.as_ptr());
}

unsafe fn append_popup(menu: windows_sys::Win32::UI::WindowsAndMessaging::HMENU, popup: windows_sys::Win32::UI::WindowsAndMessaging::HMENU, text: &str) {
    let t = w(text);
    AppendMenuW(menu, MF_POPUP, popup as usize, t.as_ptr());
}

unsafe fn build_menu() -> windows_sys::Win32::UI::WindowsAndMessaging::HMENU {
    let menu = CreateMenu();

    let file = CreatePopupMenu();
    append_item(file, MF_STRING, ID_OPEN_ROM, "打开 ROM 文件…\tCtrl+O");
    append_item(file, MF_STRING, ID_REFRESH, "刷新游戏列表\tF5");
    AppendMenuW(file, MF_SEPARATOR, 0, ptr::null());
    append_item(file, MF_STRING, ID_EXIT, "退出\tAlt+F4");
    append_popup(menu, file, "文件(&F)");

    let emu = CreatePopupMenu();
    append_item(emu, MF_STRING, ID_SAVE_BASE, "存档到槽位 1\tF5");
    append_item(emu, MF_STRING, ID_SAVE_BASE + 1, "存档到槽位 2");
    append_item(emu, MF_STRING, ID_SAVE_BASE + 2, "存档到槽位 3");
    AppendMenuW(emu, MF_SEPARATOR, 0, ptr::null());
    append_item(emu, MF_STRING, ID_LOAD_BASE, "读取槽位 1\tF8");
    append_item(emu, MF_STRING, ID_LOAD_BASE + 1, "读取槽位 2");
    append_item(emu, MF_STRING, ID_LOAD_BASE + 2, "读取槽位 3");
    AppendMenuW(emu, MF_SEPARATOR, 0, ptr::null());
    append_item(emu, MF_STRING, ID_RESET, "重置游戏\tF9");
    append_item(emu, MF_STRING, ID_MUTE, "静音\tF10");
    append_item(emu, MF_STRING, ID_FULLSCREEN, "全屏\tF11");
    append_item(emu, MF_STRING, ID_HUD, "显示 HUD\tF12");
    AppendMenuW(emu, MF_SEPARATOR, 0, ptr::null());
    append_item(emu, MF_STRING, ID_COIN, "投币（街机）\t5");
    let players = CreatePopupMenu();
    append_item(players, MF_STRING, ID_PLAYER_BASE, "P1（键盘 / 投币）");
    append_item(players, MF_STRING, ID_PLAYER_BASE + 1, "P2");
    append_item(players, MF_STRING, ID_PLAYER_BASE + 2, "P3");
    append_item(players, MF_STRING, ID_PLAYER_BASE + 3, "P4");
    let player_title = w("当前玩家（键盘 / 投币）");
    AppendMenuW(emu, MF_POPUP, players as usize, player_title.as_ptr());
    AppendMenuW(emu, MF_SEPARATOR, 0, ptr::null());
    append_item(emu, MF_STRING, ID_BACK_LIBRARY, "返回游戏列表\tEsc");
    append_popup(menu, emu, "模拟器(&E)");

    let help = CreatePopupMenu();
    append_item(help, MF_STRING, ID_HELP, "快捷键\tF1");
    append_item(help, MF_STRING, ID_ABOUT, "关于 核忆模拟器");
    append_item(help, MF_STRING, ID_DISCLAIMER, "免责声明");
    append_popup(menu, help, "帮助(&H)");

    menu
}

unsafe fn detect_scale() -> f32 {
    SetProcessDPIAware();
    let hdc = GetDC(ptr::null_mut());
    let dpi = if hdc.is_null() {
        96
    } else {
        let d = GetDeviceCaps(hdc, 88 /* LOGPIXELSX */);
        ReleaseDC(ptr::null_mut(), hdc);
        if d > 0 {
            d
        } else {
            96
        }
    };
    (dpi as f32 / 96.0).clamp(1.0, 2.5)
}

// ---------------------------------------------------------------------------
// 字体缓存
// ---------------------------------------------------------------------------

struct Fonts {
    title: HFONT,
    heading: HFONT,
    body: HFONT,
    small: HFONT,
    badge: HFONT,
    hud: HFONT,
    hud_small: HFONT,
}

impl Fonts {
    fn new(scale: f32) -> Self {
        let make = |px: f32, weight: i32| -> HFONT {
            unsafe {
                let face = w("Microsoft YaHei UI");
                CreateFontW(
                    -(px * scale).round() as i32,
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    1, // DEFAULT_CHARSET
                    0,
                    0,
                    5, // CLEARTYPE_QUALITY
                    0,
                    face.as_ptr(),
                )
            }
        };
        Self {
            title: make(30.0, 700),
            heading: make(17.0, 700),
            body: make(14.0, 400),
            small: make(12.5, 400),
            badge: make(12.0, 700),
            hud: make(14.0, 600),
            hud_small: make(11.5, 400),
        }
    }

    fn destroy(&self) {
        unsafe {
            for f in [
                self.title,
                self.heading,
                self.body,
                self.small,
                self.badge,
                self.hud,
                self.hud_small,
            ] {
                DeleteObject(f as HGDIOBJ);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 界面状态
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Library,
    Emulator,
}

struct ListMetrics {
    header_h: i32,
    footer_h: i32,
    list_top: i32,
    row_h: i32,
    gap: i32,
    left: i32,
    width: i32,
    visible: usize,
}

struct Ui {
    hwnd: HWND,
    paths: Paths,
    roms: Vec<RomEntry>,
    selected: usize,
    scroll: usize,
    status: String,
    mode: Mode,
    session: Option<Session>,
    audio: Option<AudioOut>,
    audio_rate: u32,
    muted: bool,
    fullscreen: bool,
    saved_placement: Option<WINDOWPLACEMENT>,
    menu: windows_sys::Win32::UI::WindowsAndMessaging::HMENU,
    fonts: Fonts,
    scale: f32,
    client_w: i32,
    client_h: i32,
    /// 键盘 P1 按键表与对应掩码（键盘默认只控制 P1，可切换玩家）。
    keys: [bool; 256],
    input_mask: u32,
    /// 当前键盘 / 菜单投币所作用的玩家（0–3，对应 P1–P4）。
    active_player: usize,
    /// 各玩家的投币脉冲截止时刻（按下即松，一次点击只投一枚币）。
    coin_release_at: [Option<Instant>; 4],
    /// 上一帧各物理手柄的 COIN 电平（用于检测上升沿，避免按住连投）。
    pad_coin_prev: [bool; 4],
    /// 上一帧键盘 / 菜单各玩家的 COIN 电平（同样只认上升沿）。
    kb_coin_prev: [bool; 4],
    show_hud: bool,
    frame_count: u64,
    fps: f32,
    fps_frames: u32,
    fps_start: Instant,
    next_frame: Instant,
    toast: Option<(String, Instant)>,
    // 双缓冲：所有绘制先落到离屏 DC，再一次性 BitBlt 到窗口，避免逐帧涂黑闪烁。
    buf_dc: HDC,
    buf_bitmap: HGDIOBJ,
    buf_old_bitmap: HGDIOBJ,
    buf_w: i32,
    buf_h: i32,
}

impl Ui {
    fn new(paths: Paths, scale: f32, menu: windows_sys::Win32::UI::WindowsAndMessaging::HMENU) -> Self {
        let roms = app::scan_roms(&paths);
        Self {
            hwnd: ptr::null_mut(),
            paths,
            roms,
            selected: 0,
            scroll: 0,
            status: String::new(),
            mode: Mode::Library,
            session: None,
            audio: None,
            audio_rate: 0,
            muted: false,
            fullscreen: false,
            saved_placement: None,
            menu,
            fonts: Fonts::new(scale),
            scale,
            client_w: (1200.0 * scale) as i32,
            client_h: (800.0 * scale) as i32,
            keys: [false; 256],
            input_mask: 0,
            active_player: 0,
            coin_release_at: [None; 4],
            pad_coin_prev: [false; 4],
            kb_coin_prev: [false; 4],
            show_hud: true,
            frame_count: 0,
            fps: 0.0,
            fps_frames: 0,
            fps_start: Instant::now(),
            next_frame: Instant::now(),
            toast: None,
            buf_dc: ptr::null_mut(),
            buf_bitmap: ptr::null_mut(),
            buf_old_bitmap: ptr::null_mut(),
            buf_w: 0,
            buf_h: 0,
        }
    }

    /// 确保离屏缓冲尺寸与当前客户区一致，尺寸变化时重建兼容位图。
    unsafe fn ensure_buffer(&mut self, hdc: HDC, w: i32, h: i32) {
        if self.buf_dc != ptr::null_mut() && self.buf_w == w && self.buf_h == h {
            return;
        }
        if self.buf_dc != ptr::null_mut() {
            // 先把旧位图选回 DC，再安全删除资源。
            SelectObject(self.buf_dc, self.buf_old_bitmap);
            DeleteObject(self.buf_bitmap);
            DeleteDC(self.buf_dc);
        }
        let mem = CreateCompatibleDC(hdc);
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old = SelectObject(mem, bmp);
        self.buf_dc = mem;
        self.buf_bitmap = bmp;
        self.buf_old_bitmap = old;
        self.buf_w = w;
        self.buf_h = h;
    }

    unsafe fn destroy_buffer(&mut self) {
        if self.buf_dc != ptr::null_mut() {
            SelectObject(self.buf_dc, self.buf_old_bitmap);
            DeleteObject(self.buf_bitmap);
            DeleteDC(self.buf_dc);
            self.buf_dc = ptr::null_mut();
            self.buf_bitmap = ptr::null_mut();
            self.buf_old_bitmap = ptr::null_mut();
            self.buf_w = 0;
            self.buf_h = 0;
        }
    }

    fn invalidate(&self) {
        unsafe {
            InvalidateRect(self.hwnd, ptr::null(), 0);
        }
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
        self.invalidate();
    }

    // ---- 游戏库 ----------------------------------------------------------

    fn metrics(&self) -> ListMetrics {
        let s = self.scale;
        let header_h = (112.0 * s).round() as i32;
        let footer_h = (52.0 * s).round() as i32;
        let left = (28.0 * s).round() as i32;
        let width = (self.client_w - left * 2).max(0);
        let list_top = header_h + (6.0 * s) as i32;
        let row_h = (76.0 * s).round() as i32;
        let gap = (10.0 * s).round() as i32;
        let bottom = self.client_h - footer_h;
        let visible = (((bottom - list_top) + gap) / (row_h + gap)).max(1) as usize;
        ListMetrics {
            header_h,
            footer_h,
            list_top,
            row_h,
            gap,
            left,
            width,
            visible,
        }
    }

    fn update_scroll(&mut self, visible: usize) {
        if self.roms.is_empty() {
            self.selected = 0;
            self.scroll = 0;
            return;
        }
        if self.selected >= self.roms.len() {
            self.selected = self.roms.len() - 1;
        }
        if self.selected < self.scroll {
            self.scroll = self.selected;
        }
        if visible > 0 && self.selected >= self.scroll + visible {
            self.scroll = self.selected + 1 - visible;
        }
        let max_scroll = self.roms.len().saturating_sub(visible);
        if self.scroll > max_scroll {
            self.scroll = max_scroll;
        }
    }

    fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        if self.roms.is_empty() {
            return None;
        }
        let m = self.metrics();
        if x < m.left || x >= m.left + m.width || y < m.list_top {
            return None;
        }
        let unit = m.row_h + m.gap;
        let rel = y - m.list_top;
        if rel % unit >= m.row_h {
            return None;
        }
        let idx = self.scroll + (rel / unit) as usize;
        if idx < self.roms.len() {
            Some(idx)
        } else {
            None
        }
    }

    fn refresh_library(&mut self, keep_name: Option<&str>) {
        let prev = keep_name
            .map(|s| s.to_string())
            .or_else(|| self.roms.get(self.selected).map(|e| e.file_name.clone()));
        self.roms = app::scan_roms(&self.paths);
        if let Some(name) = prev {
            if let Some(pos) = self.roms.iter().position(|e| e.file_name == name) {
                self.selected = pos;
            }
        }
        if self.selected >= self.roms.len() {
            self.selected = self.roms.len().saturating_sub(1);
        }
        self.scroll = 0;
        let vis = self.metrics().visible;
        self.update_scroll(vis);
    }

    fn move_selection(&mut self, delta: i32) {
        if self.roms.is_empty() {
            return;
        }
        let max = self.roms.len() as i32 - 1;
        self.selected = (self.selected as i32 + delta).clamp(0, max) as usize;
        let vis = self.metrics().visible;
        self.update_scroll(vis);
        self.invalidate();
    }

    fn scroll_by(&mut self, rows: i32) {
        if self.roms.is_empty() {
            return;
        }
        let vis = self.metrics().visible.max(1);
        let max_scroll = self.roms.len().saturating_sub(vis) as i32;
        let new_scroll = (self.scroll as i32 + rows).clamp(0, max_scroll) as usize;
        if new_scroll == self.scroll {
            return;
        }
        self.scroll = new_scroll;
        if self.selected < self.scroll {
            self.selected = self.scroll;
        }
        if self.selected >= self.scroll + vis {
            self.selected = self.scroll + vis - 1;
        }
        if self.selected >= self.roms.len() {
            self.selected = self.roms.len() - 1;
        }
        self.invalidate();
    }

    fn launch_selected(&mut self) {
        let Some(entry) = self.roms.get(self.selected).cloned() else {
            return;
        };
        self.start_entry(&entry);
    }

    fn start_entry(&mut self, entry: &RomEntry) {
        match Session::open(&self.paths, entry) {
            Ok(sess) => {
                let rate = sess.core.audio_rate();
                if self.audio.is_none() || self.audio_rate != rate {
                    self.audio = AudioOut::open(rate);
                    self.audio_rate = rate;
                }
                if let Some(audio) = self.audio.as_mut() {
                    audio.reset();
                }
                self.session = Some(sess);
                self.mode = Mode::Emulator;
                self.keys = [false; 256];
                self.input_mask = 0;
                self.active_player = 0;
                self.coin_release_at = [None; 4];
                self.frame_count = 0;
                self.fps_frames = 0;
                self.fps = 0.0;
                self.fps_start = Instant::now();
                self.next_frame = Instant::now();
                self.toast = None;
                self.status.clear();
                self.update_title();
                self.update_menu();
                self.invalidate();
            }
            Err(msg) => {
                self.status = msg;
                self.invalidate();
            }
        }
    }

    /// 导入一个 ROM（或文件夹）到游戏库；文件会自动启动，文件夹只导入。
    fn start_path(&mut self, path: &Path) {
        if path.is_dir() {
            let (count, errors) = app::import_directory(&self.paths, path);
            self.refresh_library(None);
            self.status = if count > 0 {
                format!("已从文件夹导入 {count} 个游戏")
            } else if let Some(e) = errors.first() {
                e.clone()
            } else {
                "文件夹里没有可识别的 ROM".to_string()
            };
            self.invalidate();
            return;
        }
        match app::import_rom(&self.paths, path) {
            Ok(dest) => {
                let name = dest
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.refresh_library(Some(&name));
                if let Some(idx) = self.roms.iter().position(|e| e.file_name == name) {
                    self.selected = idx;
                    let vis = self.metrics().visible;
                    self.update_scroll(vis);
                    self.launch_selected();
                }
            }
            Err(msg) => {
                self.status = msg;
                self.invalidate();
            }
        }
    }

    fn leave_game(&mut self) {
        if self.fullscreen {
            self.apply_fullscreen(false);
        }
        self.flush_sram();
        if let Some(audio) = self.audio.as_mut() {
            audio.reset();
        }
        self.session = None;
        self.mode = Mode::Library;
        self.keys = [false; 256];
        self.input_mask = 0;
        self.active_player = 0;
        self.coin_release_at = [None; 4];
        self.refresh_library(None);
        self.update_title();
        self.update_menu();
        self.invalidate();
    }

    fn flush_sram(&self) {
        if let Some(sess) = &self.session {
            sess.flush_sram(&self.paths);
        }
    }

    fn save_slot(&mut self, slot: u32) {
        let Some(sess) = self.session.as_mut() else {
            return;
        };
        let res = sess.save_state(&self.paths, slot);
        let msg = match res {
            Ok(n) => format!("已存档到槽位 {slot}（{n} 字节）"),
            Err(e) => e,
        };
        self.toast(msg);
    }

    fn load_slot(&mut self, slot: u32) {
        let Some(sess) = self.session.as_mut() else {
            return;
        };
        let res = sess.load_state(&self.paths, slot);
        let msg = match res {
            Ok(()) => format!("已读取槽位 {slot}"),
            Err(e) => e,
        };
        self.toast(msg);
    }

    fn reset_game(&mut self) {
        if let Some(sess) = self.session.as_mut() {
            sess.core.reset();
            sess.audio.clear();
            let mut sink = Vec::new();
            sess.core.take_audio(&mut sink);
        }
        if let Some(audio) = self.audio.as_mut() {
            audio.reset();
        }
        self.next_frame = Instant::now();
        self.toast("已重置游戏");
    }

    fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        if self.muted {
            if let Some(audio) = self.audio.as_mut() {
                audio.reset();
            }
        }
        self.update_menu();
        self.toast(if self.muted { "静音：开" } else { "静音：关" });
    }

    fn toggle_hud(&mut self) {
        self.show_hud = !self.show_hud;
        self.update_menu();
        self.toast(if self.show_hud { "HUD：显示" } else { "HUD：隐藏" });
    }

    fn toggle_fullscreen(&mut self) {
        self.apply_fullscreen(!self.fullscreen);
        if self.mode == Mode::Emulator {
            self.toast(if self.fullscreen { "全屏：开" } else { "全屏：关" });
        }
    }

    fn apply_fullscreen(&mut self, on: bool) {
        if on == self.fullscreen {
            return;
        }
        let hwnd = self.hwnd;
        if hwnd.is_null() {
            self.fullscreen = on;
            return;
        }
        unsafe {
            if on {
                let mut pl: WINDOWPLACEMENT = std::mem::zeroed();
                pl.length = size_of::<WINDOWPLACEMENT>() as u32;
                GetWindowPlacement(hwnd, &mut pl);
                self.saved_placement = Some(pl);
                SetMenu(hwnd, ptr::null_mut());
                let style = (WS_POPUP | WS_VISIBLE) as isize;
                SetWindowLongPtrW(hwnd, GWL_STYLE, style);
                let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut mi: MONITORINFO = std::mem::zeroed();
                mi.cbSize = size_of::<MONITORINFO>() as u32;
                if GetMonitorInfoW(mon, &mut mi) != 0 {
                    let rc = mi.rcMonitor;
                    SetWindowPos(
                        hwnd,
                        ptr::null_mut(),
                        rc.left,
                        rc.top,
                        rc.right - rc.left,
                        rc.bottom - rc.top,
                        SWP_FRAMECHANGED | SWP_SHOWWINDOW | SWP_NOZORDER,
                    );
                }
                self.fullscreen = true;
            } else {
                SetMenu(hwnd, self.menu);
                let style = (WS_OVERLAPPEDWINDOW | WS_VISIBLE) as isize;
                SetWindowLongPtrW(hwnd, GWL_STYLE, style);
                if let Some(pl) = &self.saved_placement {
                    SetWindowPlacement(hwnd, pl);
                }
                SetWindowPos(
                    hwnd,
                    ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_SHOWWINDOW,
                );
                self.fullscreen = false;
            }
        }
        self.update_menu();
        self.invalidate();
    }

    fn update_menu(&self) {
        if self.menu.is_null() {
            return;
        }
        let playing = self.mode == Mode::Emulator && self.session.is_some();
        let is_arcade = self.session.as_ref().map(|s| s.info.family == corememo_core::CoreFamily::Arcade).unwrap_or(false);
        let items = [
            (ID_BACK_LIBRARY, playing),
            (ID_SAVE_BASE, playing),
            (ID_SAVE_BASE + 1, playing),
            (ID_SAVE_BASE + 2, playing),
            (ID_LOAD_BASE, playing),
            (ID_LOAD_BASE + 1, playing),
            (ID_LOAD_BASE + 2, playing),
            (ID_RESET, playing),
            (ID_MUTE, playing),
            (ID_FULLSCREEN, playing),
            (ID_HUD, playing),
            (ID_COIN, playing && is_arcade),
            (ID_PLAYER_BASE, playing),
            (ID_PLAYER_BASE + 1, playing),
            (ID_PLAYER_BASE + 2, playing),
            (ID_PLAYER_BASE + 3, playing),
            (ID_REFRESH, !playing),
        ];
        unsafe {
            for (id, enabled) in items {
                EnableMenuItem(
                    self.menu,
                    id,
                    MF_BYCOMMAND | if enabled { MF_ENABLED } else { MF_GRAYED },
                );
            }
            CheckMenuItem(
                self.menu,
                ID_MUTE,
                MF_BYCOMMAND | if self.muted { MF_CHECKED } else { MF_UNCHECKED },
            );
            CheckMenuItem(
                self.menu,
                ID_FULLSCREEN,
                MF_BYCOMMAND | if self.fullscreen { MF_CHECKED } else { MF_UNCHECKED },
            );
            CheckMenuItem(
                self.menu,
                ID_HUD,
                MF_BYCOMMAND | if self.show_hud { MF_CHECKED } else { MF_UNCHECKED },
            );
            for p in 0..4u32 {
                CheckMenuItem(
                    self.menu,
                    ID_PLAYER_BASE + p,
                    MF_BYCOMMAND
                        | if self.active_player == p as usize {
                            MF_CHECKED
                        } else {
                            MF_UNCHECKED
                        },
                );
            }
        }
    }

    fn update_title(&self) {
        let ver = env!("CARGO_PKG_VERSION");
        let title = match (&self.mode, &self.session) {
            (Mode::Emulator, Some(s)) => {
                format!("核忆模拟器 v{} — {} ({})", ver, s.rom_name, s.info.short_name)
            }
            _ => format!("核忆模拟器 v{}", ver),
        };
        unsafe {
            let t = w(&title);
            SetWindowTextW(self.hwnd, t.as_ptr());
        }
    }

    // ---- 输入 ------------------------------------------------------------

    fn clear_keys(&mut self) {
        self.keys = [false; 256];
        self.input_mask = 0;
        self.coin_release_at = [None; 4];
    }

    fn recompute_mask(&mut self) {
        let mut mask = 0u32;
        for (vk, &down) in self.keys.iter().enumerate() {
            if down {
                mask |= app::mask_for_vk(vk as u32);
            }
        }
        self.input_mask = mask;
    }

    fn handle_key_down(&mut self, vk: u32, repeat: bool, alt: bool) -> bool {
        if vk == VK_F4 && alt {
            return false;
        }
        match self.mode {
            Mode::Library => self.library_key_down(vk, repeat),
            Mode::Emulator => self.emulator_key_down(vk, repeat),
        }
    }

    fn handle_key_up(&mut self, vk: u32) -> bool {
        if self.mode == Mode::Emulator {
            if (vk as usize) < self.keys.len() {
                self.keys[vk as usize] = false;
                self.recompute_mask();
            }
            app::mask_for_vk(vk) != 0
        } else {
            false
        }
    }

    fn library_key_down(&mut self, vk: u32, repeat: bool) -> bool {
        if vk == VK_UP {
            self.move_selection(-1);
            true
        } else if vk == VK_DOWN {
            self.move_selection(1);
            true
        } else if vk == VK_RETURN {
            if !repeat {
                self.launch_selected();
            }
            true
        } else if vk == VK_O {
            if !repeat {
                self.open_rom_dialog();
            }
            true
        } else if vk == VK_F5 {
            if !repeat {
                self.refresh_library(None);
                self.status = format!("已刷新：共 {} 个游戏", self.roms.len());
                self.invalidate();
            }
            true
        } else if vk == VK_F1 {
            if !repeat {
                self.show_shortcuts();
            }
            true
        } else {
            false
        }
    }

    fn emulator_key_down(&mut self, vk: u32, repeat: bool) -> bool {
        if !repeat {
            if vk == VK_ESCAPE {
                self.leave_game();
                return true;
            } else if vk == VK_F1 {
                self.show_shortcuts();
                return true;
            } else if vk == VK_F5 {
                self.save_slot(1);
                return true;
            } else if vk == VK_F8 {
                self.load_slot(1);
                return true;
            } else if vk == VK_F9 {
                self.reset_game();
                return true;
            } else if vk == VK_F10 {
                self.toggle_mute();
                return true;
            } else if vk == VK_F11 {
                self.toggle_fullscreen();
                return true;
            } else if vk == VK_F12 {
                self.toggle_hud();
                return true;
            }
        }
        if (vk as usize) < self.keys.len() {
            self.keys[vk as usize] = true;
            self.recompute_mask();
        }
        app::mask_for_vk(vk) != 0
    }

    // ---- 命令 / 对话框 ----------------------------------------------------

    unsafe fn on_command(&mut self, id: u32) {
        if id == ID_OPEN_ROM {
            if self.mode == Mode::Emulator {
                self.leave_game();
            }
            self.open_rom_dialog();
        } else if id == ID_REFRESH {
            if self.mode == Mode::Library {
                self.refresh_library(None);
                self.status = format!("已刷新：共 {} 个游戏", self.roms.len());
                self.invalidate();
            }
        } else if id == ID_BACK_LIBRARY {
            if self.mode == Mode::Emulator {
                self.leave_game();
            }
        } else if id == ID_EXIT {
            self.flush_sram();
            PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
        } else if id == ID_RESET {
            self.reset_game();
        } else if id == ID_MUTE {
            self.toggle_mute();
        } else if id == ID_FULLSCREEN {
            self.apply_fullscreen(!self.fullscreen);
        } else if id == ID_HUD {
            self.toggle_hud();
        } else if id == ID_COIN {
            self.press_coin();
        } else if (ID_PLAYER_BASE..ID_PLAYER_BASE + 4).contains(&id) {
            let who = (id - ID_PLAYER_BASE) as usize;
            if self.mode == Mode::Emulator && self.session.is_some() {
                self.active_player = who;
                self.clear_keys();
                self.toast(format!("键盘 / 投币控制 P{}", who + 1));
                self.update_menu();
                self.invalidate();
            }
        } else if id == ID_HELP {
            self.show_shortcuts();
        } else if id == ID_ABOUT {
            self.show_about();
        } else if id == ID_DISCLAIMER {
            self.show_disclaimer();
        } else if (ID_SAVE_BASE..ID_SAVE_BASE + 3).contains(&id) {
            self.save_slot(id - ID_SAVE_BASE + 1);
        } else if (ID_LOAD_BASE..ID_LOAD_BASE + 3).contains(&id) {
            self.load_slot(id - ID_LOAD_BASE + 1);
        }
    }

    fn open_rom_dialog(&mut self) {
        let picked: Option<PathBuf> = unsafe {
            let filter = w("FC / NES / PS / 街机 ROM (*.nes;*.unf;*.fds;*.zip;*.bin;*.iso;*.img;*.exe)\0*.nes;*.unf;*.fds;*.zip;*.bin;*.iso;*.img;*.exe\0所有文件 (*.*)\0*.*\0");
            let mut file_buf = vec![0u16; 1024];
            let init_dir = w(&self.paths.roms.to_string_lossy());
            let title = w("选择 ROM 文件");
            let mut ofn: OPENFILENAMEW = std::mem::zeroed();
            ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
            ofn.hwndOwner = self.hwnd;
            ofn.lpstrFilter = filter.as_ptr();
            ofn.nFilterIndex = 1;
            ofn.lpstrFile = file_buf.as_mut_ptr();
            ofn.nMaxFile = file_buf.len() as u32;
            ofn.lpstrInitialDir = init_dir.as_ptr();
            ofn.lpstrTitle = title.as_ptr();
            ofn.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
            if GetOpenFileNameW(&mut ofn) != 0 {
                let len = file_buf
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(file_buf.len());
                Some(PathBuf::from(String::from_utf16_lossy(&file_buf[..len])))
            } else {
                None
            }
        };
        if let Some(path) = picked {
            self.start_path(&path);
        }
    }

    unsafe fn handle_drop(&mut self, hdrop: HDROP) {
        let mut paths: Vec<PathBuf> = Vec::new();
        let count = DragQueryFileW(hdrop, u32::MAX, ptr::null_mut(), 0);
        for i in 0..count {
            let len = DragQueryFileW(hdrop, i, ptr::null_mut(), 0) as usize;
            if len == 0 {
                continue;
            }
            let mut buf = vec![0u16; len + 1];
            DragQueryFileW(hdrop, i, buf.as_mut_ptr(), buf.len() as u32);
            buf.truncate(len);
            paths.push(PathBuf::from(String::from_utf16_lossy(&buf)));
        }
        DragFinish(hdrop);

        if self.mode == Mode::Emulator {
            self.toast("请先按 Esc 返回游戏列表后再导入");
            return;
        }
        let mut last: Option<PathBuf> = None;
        let mut imported = 0usize;
        let mut errors: Vec<String> = Vec::new();
        for p in paths {
            if p.is_dir() {
                let (count, errs) = app::import_directory(&self.paths, &p);
                imported += count;
                errors.extend(errs);
                continue;
            }
            match app::import_rom(&self.paths, &p) {
                Ok(dest) => {
                    imported += 1;
                    last = Some(dest);
                }
                Err(e) => errors.push(e),
            }
        }
        if imported == 0 {
            self.status = errors
                .into_iter()
                .next()
                .unwrap_or_else(|| "没有可导入的 ROM".to_string());
            self.invalidate();
            return;
        }
        self.refresh_library(None);
        if let Some(dest) = last {
            if let Some(name) = dest.file_name().map(|n| n.to_string_lossy().into_owned()) {
                if let Some(idx) = self.roms.iter().position(|e| e.file_name == name) {
                    self.selected = idx;
                }
            }
            let vis = self.metrics().visible;
            self.update_scroll(vis);
            self.status = format!("已导入 {imported} 个游戏");
            self.launch_selected();
        } else {
            self.status = format!("已导入 {imported} 个游戏");
            self.invalidate();
        }
    }

    fn show_shortcuts(&mut self) {
        let text = "【游戏列表】\n↑ / ↓　选择游戏\nEnter　启动游戏\nO / Ctrl+O　打开 ROM 文件\nF5　刷新列表\nF1　查看本帮助\n把文件或文件夹拖进窗口　导入并启动\n\n【游戏中】\n方向键 / WASD　十字键\nZ / J　A 键　　X / K　B 键\nC / U　X 键　　V / I　Y 键\nShift　SELECT　　Enter / 空格　START\nQ / E　L1 / R1　　1 / 3　L2 / R2\n5　投币（街机，投给当前玩家）\n模拟器 → 当前玩家　切换键盘 / 投币控制的 P1–P4\nF5　存档到槽位 1（菜单可选 1–3）\nF8　读取槽位 1（菜单可选 1–3）\nF9　重置游戏　　F10　静音\nF11　全屏　　F12　显示 / 隐藏 HUD\nEsc　返回游戏列表\n\n【物理手柄】\nXInput 手柄（Xbox 布局）自动识别，最多 4 个手柄分别控制 P1–P4：\n十字键、左摇杆、A/B/X/Y、START/BACK、肩键与扳机；\n左 / 右摇杆按下（L3 / R3）投币（街机，对应手柄所控玩家），按住不会连投。\n\n【免责声明】\n本软件仅供学习、研究、开发测试及个人备份等合法非商业用途，\n不包含、不提供、不分发任何游戏 ROM 或 BIOS；相关游戏与商标版权归各自权利人所有。\n详见「帮助 → 免责声明」。";
        unsafe {
            let t = w(text);
            let cap = w("核忆模拟器 快捷键");
            MessageBoxW(self.hwnd, t.as_ptr(), cap.as_ptr(), MB_OK | MB_ICONINFORMATION);
        }
        self.next_frame = Instant::now();
    }

    fn show_disclaimer(&mut self) {
        let text = "免责声明\n\n\
1. 本软件为跨平台开源模拟器，仅供学习、研究、开发测试及个人备份等合法非商业用途，不得用于任何侵权、盗版或其它违法活动。\n\n\
2. 本软件不包含、不提供、不分发任何游戏 ROM、BIOS 或其它受版权保护的内容。游戏 ROM 须由用户自行通过合法途径取得，例如由本人拥有的正版卡带 / 光盘制作备份，或使用已获授权的免费 / 自制内容。\n\n\
3. 本软件与任天堂（Nintendo）、卡普空（Capcom）、索尼（Sony）等游戏厂商及平台无任何关联、合作或背书；相关商标、游戏名称与版权归各自权利人所有。\n\n\
4. 用户须自行确认在其所在国家或地区使用本软件及加载 ROM 的合法性，并自行承担因下载、使用来源不明的 ROM 或违反当地法律法规而产生的一切责任。\n\n\
5. 本软件按「现状」提供，不附带任何明示或暗示的担保（包括但不限于适销性、特定用途适用性及不侵权）；作者不对因使用或无法使用本软件而造成的任何直接或间接损失承担责任。\n\n\
6. 本软件以 Apache License 2.0 开源；如不同意上述条款，请停止使用并删除本软件。";
        unsafe {
            let t = w(text);
            let cap = w("核忆模拟器 免责声明");
            MessageBoxW(self.hwnd, t.as_ptr(), cap.as_ptr(), MB_OK | MB_ICONINFORMATION);
        }
        self.next_frame = Instant::now();
    }

    fn show_about(&mut self) {
        unsafe {
            let placement_path = about_placement_path(&self.paths);
            let placement = load_about_placement(&placement_path).map(clamp_about_placement);
            let (x, y, cx, cy) = match placement.as_ref() {
                Some(pl) => {
                    let rc = pl.rcNormalPosition;
                    (
                        rc.left,
                        rc.top,
                        rc.right - rc.left,
                        rc.bottom - rc.top,
                    )
                }
                None => (CW_USEDEFAULT, CW_USEDEFAULT, 640, 400),
            };
            let st = Box::new(AboutState {
                url: w(env!("CARGO_PKG_REPOSITORY")),
                data_dir: self.paths.root.display().to_string(),
                placement_path,
                link_rect: RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                font: GetStockObject(DEFAULT_GUI_FONT) as HFONT,
            });
            let st_ptr = Box::into_raw(st);
            let cap = w("关于 核忆模拟器");
            let cls = w("CoreMemoEmulatorAbout");
            let hinst = GetModuleHandleW(ptr::null());
            let hwnd = CreateWindowExW(
                0,
                cls.as_ptr(),
                cap.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                x,
                y,
                cx,
                cy,
                self.hwnd,
                ptr::null_mut(),
                hinst,
                st_ptr as *const _,
            );
            if hwnd.is_null() {
                drop(Box::from_raw(st_ptr));
                // 回退：无法创建自绘窗口时用普通消息框（链接不可点，但信息完整）
                let text = format!(
                    "核忆模拟器（CoreMemoEmulator）Windows 前端 v{}\n\n项目地址：{}\n作者：{}\n协议：Apache-2.0\n\n免责声明：仅供学习、研究、开发测试及个人备份等合法非商业用途，不包含、不提供、不分发任何游戏 ROM / BIOS；相关游戏与商标版权归各自权利人所有。",
                    env!("CARGO_PKG_VERSION"),
                    env!("CARGO_PKG_REPOSITORY"),
                    env!("CARGO_PKG_AUTHORS")
                );
                let t = w(&text);
                MessageBoxW(self.hwnd, t.as_ptr(), cap.as_ptr(), MB_OK | MB_ICONINFORMATION);
            } else {
                if let Some(pl) = placement.as_ref() {
                    SetWindowPlacement(hwnd, pl);
                }
                EnableWindow(self.hwnd, 0);
                SetForegroundWindow(hwnd);
                ShowWindow(hwnd, SW_SHOW);
                UpdateWindow(hwnd);
                let mut msg: MSG = std::mem::zeroed();
                while IsWindow(hwnd) != 0 {
                    if GetMessageW(&mut msg, ptr::null_mut(), 0, 0) <= 0 {
                        break;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                EnableWindow(self.hwnd, 1);
                SetForegroundWindow(self.hwnd);
            }
        }
        self.next_frame = Instant::now();
    }

    // ---- 帧循环 ----------------------------------------------------------

    /// 投币：把 COIN 位保持约 3 帧后自动松开，一次点击只投一枚币。
    fn press_coin(&mut self) {
        if self.mode != Mode::Emulator || self.session.is_none() {
            return;
        }
        let is_arcade = self
            .session
            .as_ref()
            .map(|s| s.info.family == corememo_core::CoreFamily::Arcade)
            .unwrap_or(false);
        if !is_arcade {
            return;
        }
        let who = self.active_player.min(3);
        self.coin_release_at[who] = Some(Instant::now() + Duration::from_millis(50));
        self.toast(format!("P{} 已投币", who + 1));
    }

    fn tick_frame(&mut self) {
        let gp = gamepad::poll_players();
        let mut buttons = [0u32; 4];
        let now = Instant::now();
        for (p, slot) in buttons.iter_mut().enumerate() {
            let mut m = gp[p];
            // 手柄投币：只在 COIN 从松到按的上升沿触发脉冲，按住不会连续投币。
            let pad_coin = (gp[p] & corememo_core::button::COIN) != 0;
            if pad_coin && !self.pad_coin_prev[p] {
                self.coin_release_at[p] = Some(now + Duration::from_millis(50));
            }
            self.pad_coin_prev[p] = pad_coin;
            m &= !corememo_core::button::COIN;
            if p == self.active_player {
                m |= self.input_mask;
            }
            // 键盘 / 菜单的 COIN 也按上升沿处理：按住 5 只投一枚币。
            let manual_coin = (m & corememo_core::button::COIN) != 0;
            if manual_coin && !self.kb_coin_prev[p] {
                self.coin_release_at[p] = Some(now + Duration::from_millis(50));
            }
            self.kb_coin_prev[p] = manual_coin;
            m &= !corememo_core::button::COIN;
            if let Some(until) = self.coin_release_at[p] {
                if now < until {
                    m |= corememo_core::button::COIN;
                } else {
                    self.coin_release_at[p] = None;
                }
            }
            *slot = m;
        }
        if let Some(sess) = self.session.as_mut() {
            sess.run_frame_players(buttons);
            if !self.muted {
                if let Some(audio) = self.audio.as_mut() {
                    audio.push(&sess.audio);
                }
            }
        }
        self.frame_count += 1;
        self.fps_frames += 1;
        let elapsed = self.fps_start.elapsed();
        if elapsed >= Duration::from_secs(1) {
            self.fps = self.fps_frames as f32 / elapsed.as_secs_f32();
            self.fps_frames = 0;
            self.fps_start = Instant::now();
        }
        self.invalidate();
    }

    // ---- 绘制 ------------------------------------------------------------

    unsafe fn paint(&mut self, hdc: HDC) {
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(self.hwnd, &mut rc);
        self.client_w = rc.right - rc.left;
        self.client_h = rc.bottom - rc.top;
        let w = self.client_w.max(1);
        let h = self.client_h.max(1);

        // 全部绘制先落到离屏 DC，最后一次性拷贝，杜绝闪烁。
        self.ensure_buffer(hdc, w, h);
        let mem = self.buf_dc;
        match self.mode {
            Mode::Library => self.paint_library(mem),
            Mode::Emulator => self.paint_emulator(mem),
        }
        BitBlt(hdc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
    }

    unsafe fn paint_library(&mut self, hdc: HDC) {
        let cw = self.client_w.max(1);
        let ch = self.client_h.max(1);
        let s = self.scale;
        fill_rect(hdc, 0, 0, cw, ch, C_BG);
        let m = self.metrics();

        // 标题区
        let mut title_rc = RECT {
            left: m.left,
            top: (14.0 * s) as i32,
            right: cw - m.left,
            bottom: (14.0 * s) as i32 + (44.0 * s) as i32,
        };
        draw_text(
            hdc,
            self.fonts.title,
            "核忆模拟器",
            C_TEXT,
            &mut title_rc,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );

        let ready: Vec<&str> = CORES
            .iter()
            .filter(|c| c.available)
            .map(|c| c.short_name)
            .collect();
        let sub = format!(
            "Windows 桌面前端 · 已就绪：{} · FFI API v1",
            if ready.is_empty() {
                "—".to_string()
            } else {
                ready.join(" / ")
            }
        );
        let mut sub_rc = RECT {
            left: m.left,
            top: (60.0 * s) as i32,
            right: cw - m.left,
            bottom: (60.0 * s) as i32 + (26.0 * s) as i32,
        };
        draw_text(
            hdc,
            self.fonts.small,
            &sub,
            C_MUTED,
            &mut sub_rc,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        let stat = format!("游戏库 {} 个", self.roms.len());
        let mut stat_rc = RECT {
            left: cw / 2,
            top: (14.0 * s) as i32,
            right: cw - m.left,
            bottom: (14.0 * s) as i32 + (32.0 * s) as i32,
        };
        draw_text(
            hdc,
            self.fonts.body,
            &stat,
            C_ACCENT,
            &mut stat_rc,
            DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
        fill_rect(hdc, 0, m.header_h - 1, cw, 1, C_LINE);

        let list_bottom = ch - m.footer_h;
        if self.roms.is_empty() {
            let cy = (m.list_top + list_bottom) / 2;
            let mut r = RECT {
                left: 0,
                top: cy - (70.0 * s) as i32,
                right: cw,
                bottom: cy - (18.0 * s) as i32,
            };
            draw_text(
                hdc,
                self.fonts.heading,
                "游戏库还是空的",
                C_TEXT,
                &mut r,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
            );
            let mut r1 = RECT {
                left: m.left * 2,
                top: cy - (6.0 * s) as i32,
                right: cw - m.left * 2,
                bottom: cy + (34.0 * s) as i32,
            };
            draw_text(
                hdc,
                self.fonts.body,
                "点击「文件 → 打开 ROM 文件…」选择 .nes / 街机 .zip / PS 光盘镜像（.bin/.iso/.img）或 PS-X EXE，或直接把文件拖进窗口",
                C_MUTED,
                &mut r1,
                DT_CENTER | DT_WORDBREAK | DT_NOPREFIX,
            );
            let mut r2 = RECT {
                left: m.left * 2,
                top: cy + (40.0 * s) as i32,
                right: cw - m.left * 2,
                bottom: cy + (80.0 * s) as i32,
            };
            draw_text(
                hdc,
                self.fonts.small,
                "也可以把游戏放进「文档\\CoreMemoEmulator\\roms」文件夹，然后按 F5 刷新",
                C_DIM,
                &mut r2,
                DT_CENTER | DT_WORDBREAK | DT_NOPREFIX,
            );
        } else {
            let vis = m.visible;
            self.update_scroll(vis);
            let ready_rows = (((list_bottom - m.list_top) + m.gap) / (m.row_h + m.gap)).max(0)
                as usize;
            let draw_n = vis.min(ready_rows);
            let row_w = m.width - (14.0 * s) as i32;
            for i in 0..draw_n {
                let idx = self.scroll + i;
                if idx >= self.roms.len() {
                    break;
                }
                let y = m.list_top + i as i32 * (m.row_h + m.gap);
                self.draw_row(hdc, idx, m.left, y, row_w, m.row_h);
            }

            // 滚动条
            if self.roms.len() > draw_n && draw_n > 0 {
                let track_x = m.left + m.width - (6.0 * s) as i32;
                let track_w = (5.0 * s).max(3.0) as i32;
                let track_top = m.list_top;
                let track_h = draw_n as i32 * (m.row_h + m.gap) - m.gap;
                fill_rect(hdc, track_x, track_top, track_w, track_h, (34, 40, 54));
                let total = self.roms.len();
                let max_scroll = total - draw_n;
                let thumb_h = ((track_h as f32) * (draw_n as f32 / total as f32))
                    .max((28.0 * s) as f32) as i32;
                let thumb_y = track_top
                    + if max_scroll > 0 {
                        ((track_h - thumb_h) as f32 * (self.scroll as f32 / max_scroll as f32))
                            as i32
                    } else {
                        0
                    };
                fill_rect(hdc, track_x, thumb_y, track_w, thumb_h, (96, 110, 140));
            }
        }

        // 底部状态栏
        let fy = ch - m.footer_h;
        fill_rect(hdc, 0, fy, cw, m.footer_h, C_FOOTER);
        fill_rect(hdc, 0, fy, cw, 1, C_LINE);
        let hint =
            "↑/↓ 选择 · Enter 启动 · O 打开 ROM 文件 · F5 刷新 · 拖入 ROM 可直接导入 · F1 快捷键";
        let (text, color) = if self.status.is_empty() {
            (hint, C_MUTED)
        } else {
            (self.status.as_str(), C_TEXT)
        };
        let mut fr = RECT {
            left: m.left,
            top: fy,
            right: cw - m.left - (86.0 * s) as i32,
            bottom: ch,
        };
        draw_text(
            hdc,
            self.fonts.small,
            text,
            color,
            &mut fr,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        let ver = format!("v{}", env!("CARGO_PKG_VERSION"));
        let mut vr = RECT {
            left: cw - m.left - (80.0 * s) as i32,
            top: fy,
            right: cw - m.left,
            bottom: ch,
        };
        draw_text(
            hdc,
            self.fonts.small,
            &ver,
            C_DIM,
            &mut vr,
            DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
    }

    unsafe fn draw_row(&self, hdc: HDC, idx: usize, x: i32, y: i32, w: i32, h: i32) {
        let e = &self.roms[idx];
        let selected = idx == self.selected;
        let s = self.scale;
        let bg = if selected {
            C_CARD_SELECTED
        } else if e.available {
            C_CARD
        } else {
            C_CARD_UNAVAILABLE
        };
        fill_rect(hdc, x, y, w, h, bg);
        if selected {
            fill_rect(hdc, x, y, (5.0 * s) as i32, h, C_ACCENT);
        }

        let name_color = if selected {
            C_WHITE
        } else if e.available {
            C_TEXT
        } else {
            C_DIM
        };
        let sub_color = if selected {
            (220, 230, 250)
        } else {
            C_MUTED
        };

        let badge_w_est = (128.0 * s) as i32;
        let mut nr = RECT {
            left: x + (20.0 * s) as i32,
            top: y + (10.0 * s) as i32,
            right: x + w - badge_w_est,
            bottom: y + (10.0 * s) as i32 + (30.0 * s) as i32,
        };
        draw_text(
            hdc,
            self.fonts.heading,
            &e.name,
            name_color,
            &mut nr,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        let sub = if e.available {
            format!(
                "{} · {} · {}",
                e.file_name,
                app::human_size(e.size),
                e.core.name
            )
        } else {
            format!("{} · {} 核心即将支持", e.file_name, e.core.short_name)
        };
        let mut sr = RECT {
            left: x + (20.0 * s) as i32,
            top: y + (42.0 * s) as i32,
            right: x + w - badge_w_est,
            bottom: y + (42.0 * s) as i32 + (22.0 * s) as i32,
        };
        draw_text(
            hdc,
            self.fonts.small,
            &sub,
            sub_color,
            &mut sr,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        let (badge_text, badge_bg, badge_fg) = if e.available {
            (e.core.short_name.to_string(), C_BADGE_OK_BG, C_ACCENT)
        } else {
            (
                format!("{} 即将支持", e.core.short_name),
                C_BADGE_NA_BG,
                C_BADGE_NA_FG,
            )
        };
        let (tw, _th) = measure_text(hdc, self.fonts.badge, &badge_text);
        let bw = tw + (22.0 * s) as i32;
        let bh = (26.0 * s).max(20.0) as i32;
        let bx = x + w - bw - (18.0 * s) as i32;
        let by = y + (h - bh) / 2;
        fill_rect(hdc, bx, by, bw, bh, badge_bg);
        let mut br = RECT {
            left: bx,
            top: by,
            right: bx + bw,
            bottom: by + bh,
        };
        draw_text(
            hdc,
            self.fonts.badge,
            &badge_text,
            badge_fg,
            &mut br,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
    }

    unsafe fn paint_emulator(&mut self, hdc: HDC) {
        let cw = self.client_w.max(1);
        let ch = self.client_h.max(1);
        let s = self.scale;
        fill_rect(hdc, 0, 0, cw, ch, C_BLACK);

        if let Some(sess) = self.session.as_mut() {
            if sess.prepare_frame() {
                let (fw, fh) = sess.frame_size();
                let (dx, dy, dw, dh) = fit_rect(cw, ch, fw, fh);
                if dw > 0 && dh > 0 {
                    let mut bmi: BITMAPINFO = std::mem::zeroed();
                    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                    bmi.bmiHeader.biWidth = fw;
                    bmi.bmiHeader.biHeight = -fh; // 自上而下
                    bmi.bmiHeader.biPlanes = 1;
                    bmi.bmiHeader.biBitCount = 32;
                    bmi.bmiHeader.biCompression = 0; // BI_RGB
                    SetStretchBltMode(hdc, COLORONCOLOR);
                    StretchDIBits(
                        hdc,
                        dx,
                        dy,
                        dw,
                        dh,
                        0,
                        0,
                        fw,
                        fh,
                        sess.frame_copy.as_ptr() as *const _,
                        &bmi,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    );
                }
            }
        }

        if self.show_hud {
            if let Some(sess) = self.session.as_ref() {
                let line = format!(
                    "{} · {:.1} FPS · {}×{}",
                    sess.info.short_name,
                    self.fps,
                    sess.core.frame_width(),
                    sess.core.frame_height()
                );
                let top = (12.0 * s) as i32;
                let height = (26.0 * s).max(18.0) as i32;
                let mut rc = RECT {
                    left: (16.0 * s) as i32,
                    top,
                    right: cw / 2,
                    bottom: top + height,
                };
                let mut shadow = RECT {
                    left: rc.left + 1,
                    top: rc.top + 1,
                    right: rc.right + 1,
                    bottom: rc.bottom + 1,
                };
                draw_text(
                    hdc,
                    self.fonts.hud,
                    &line,
                    C_BLACK,
                    &mut shadow,
                    DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
                draw_text(
                    hdc,
                    self.fonts.hud,
                    &line,
                    C_WHITE,
                    &mut rc,
                    DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
            }
            let arcade = self
                .session
                .as_ref()
                .map(|s| s.info.family == corememo_core::CoreFamily::Arcade)
                .unwrap_or(false);
            let hint = if arcade {
                "5 投币 · F5 存档 · F8 读档 · F9 重置 · F10 静音 · F11 全屏 · F12 HUD · Esc 返回"
            } else {
                "F5 存档 · F8 读档 · F9 重置 · F10 静音 · F11 全屏 · F12 HUD · Esc 返回"
            };
            let mut rc = RECT {
                left: cw / 4,
                top: (12.0 * s) as i32,
                right: cw - (16.0 * s) as i32,
                bottom: (12.0 * s) as i32 + (24.0 * s).max(16.0) as i32,
            };
            let mut shadow = RECT {
                left: rc.left + 1,
                top: rc.top + 1,
                right: rc.right + 1,
                bottom: rc.bottom + 1,
            };
            draw_text(
                hdc,
                self.fonts.hud_small,
                hint,
                C_BLACK,
                &mut shadow,
                DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            draw_text(
                hdc,
                self.fonts.hud_small,
                hint,
                (214, 218, 228),
                &mut rc,
                DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }

        if let Some((msg, t0)) = &self.toast {
            if t0.elapsed() < Duration::from_secs(2) {
                let (tw, th) = measure_text(hdc, self.fonts.hud, msg);
                let padx = (22.0 * s) as i32;
                let pady = (12.0 * s) as i32;
                let bw = tw + padx * 2;
                let bh = th + pady * 2;
                let bx = (cw - bw) / 2;
                let by = ch - bh - (56.0 * s) as i32;
                fill_rect(hdc, bx, by, bw, bh, C_TOAST_BG);
                fill_rect(hdc, bx, by, bw, (2.0 * s).max(1.0) as i32, C_ACCENT);
                let mut rc = RECT {
                    left: bx,
                    top: by,
                    right: bx + bw,
                    bottom: by + bh,
                };
                draw_text(
                    hdc,
                    self.fonts.hud,
                    msg,
                    C_WHITE,
                    &mut rc,
                    DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 窗口过程
// ---------------------------------------------------------------------------

/// 关于对话框状态：URL 命中矩形 + 数据目录文本 + 位置存储路径 + 默认字体。
struct AboutState {
    url: Vec<u16>,
    data_dir: String,
    placement_path: PathBuf,
    link_rect: RECT,
    font: HFONT,
}

/// 关于对话框窗口过程：自绘文本，URL 绘制为蓝色下划线，点击时用 ShellExecuteW 打开浏览器。
unsafe extern "system" fn about_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam as *const CREATESTRUCTW);
        let st = cs.lpCreateParams as *mut AboutState;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, st as isize);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AboutState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let st = &mut *ptr;
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            fill_rect(hdc, 0, 0, rc.right, rc.bottom, C_BG);

            let x = 24;
            let width = rc.right - 48;
            let font = st.font;
            let flag = DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
            let mut y = 22;
            let lh = 30;

            draw_about_line(
                hdc, font, x, width, &mut y, lh,
                &format!("核忆模拟器（CoreMemoEmulator）Windows 前端 v{}", env!("CARGO_PKG_VERSION")),
                C_TEXT, flag,
            );
            draw_about_line(hdc, font, x, width, &mut y, lh, "跨平台多主机模拟器：Rust 核心 + 平台原生前端。", C_MUTED, flag);
            draw_about_line(hdc, font, x, width, &mut y, lh, "当前已支持 FC（NES）。", C_MUTED, flag);
            y += 6;
            draw_about_line(hdc, font, x, width, &mut y, lh, "项目地址（点击下方链接在浏览器中打开）：", C_MUTED, flag);

            // 链接：蓝色 + 下划线，记录命中矩形
            let url = env!("CARGO_PKG_REPOSITORY");
            let (tw, _) = measure_text(hdc, font, url);
            draw_about_line(hdc, font, x, width, &mut y, lh, url, (79, 141, 253), flag);
            fill_rect(hdc, x, y - 6, tw, 1, (79, 141, 253));
            st.link_rect = RECT {
                left: x,
                top: y - lh,
                right: x + tw,
                bottom: y,
            };

            draw_about_line(hdc, font, x, width, &mut y, lh, &format!("作者：{}", env!("CARGO_PKG_AUTHORS")), C_MUTED, flag);
            draw_about_line(hdc, font, x, width, &mut y, lh, "协议：Apache-2.0", C_MUTED, flag);
            draw_about_line(hdc, font, x, width, &mut y, lh, "免责声明：仅供学习研究，不含游戏 ROM / BIOS；详见「帮助 → 免责声明」", C_MUTED, flag | DT_END_ELLIPSIS);
            y += 6;
            draw_about_line(hdc, font, x, width, &mut y, lh, &format!("数据目录：{}", st.data_dir), C_DIM, flag | DT_END_ELLIPSIS);

            EndPaint(hwnd, &ps);
            0
        }
        WM_LBUTTONDOWN => {
            let px = (lparam & 0xFFFF) as i32;
            let py = ((lparam >> 16) & 0xFFFF) as i32;
            let r = st.link_rect;
            if px >= r.left && px <= r.right && py >= r.top && py <= r.bottom {
                let op = w("open");
                ShellExecuteW(
                    hwnd,
                    op.as_ptr(),
                    st.url.as_ptr(),
                    ptr::null(),
                    ptr::null(),
                    SW_SHOW,
                );
            }
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if wparam as u32 == VK_ESCAPE {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            // 关闭（Esc / 点 X / Alt+F4）时记录位置，下次从同一位置打开。
            save_about_placement(&st.placement_path, hwnd);
            drop(Box::from_raw(ptr));
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam as *const CREATESTRUCTW);
        let ui = cs.lpCreateParams as *mut Ui;
        if !ui.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ui as isize);
            (*ui).hwnd = hwnd;
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Ui;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let ui = &mut *ptr;

    match msg {
        WM_ERASEBKGND => 1,
        WM_CREATE => 0,
        WM_SIZE => {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            ui.client_w = rc.right - rc.left;
            ui.client_h = rc.bottom - rc.top;
            ui.invalidate();
            0
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam as *mut MINMAXINFO);
            let s = ui.scale;
            mmi.ptMinTrackSize.x = (940.0 * s) as i32;
            mmi.ptMinTrackSize.y = (620.0 * s) as i32;
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            ui.paint(hdc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam as u32;
            let repeat = (lparam & (1 << 30)) != 0;
            let alt = (lparam & (1 << 29)) != 0;
            if msg == WM_SYSKEYDOWN && vk == VK_F4 && alt {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            if ui.handle_key_down(vk, repeat, alt) {
                0
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_KEYUP | WM_SYSKEYUP => {
            let vk = wparam as u32;
            if ui.handle_key_up(vk) {
                0
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_KILLFOCUS => {
            ui.clear_keys();
            0
        }
        WM_LBUTTONDOWN => {
            if ui.mode == Mode::Library {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                if let Some(idx) = ui.row_at(x, y) {
                    ui.selected = idx;
                    ui.invalidate();
                }
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            if ui.mode == Mode::Library {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                if let Some(idx) = ui.row_at(x, y) {
                    ui.selected = idx;
                    ui.launch_selected();
                }
            }
            0
        }
        WM_MOUSEWHEEL => {
            if ui.mode == Mode::Library {
                let delta = ((wparam >> 16) & 0xFFFF) as i16 as i32;
                if delta != 0 {
                    ui.scroll_by(-(delta / 120) * 2);
                }
            }
            0
        }
        WM_DROPFILES => {
            ui.handle_drop(wparam as HDROP);
            0
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as u32;
            ui.on_command(id);
            0
        }
        WM_CLOSE => {
            ui.flush_sram();
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            ui.flush_sram();
            ui.fonts.destroy();
            ui.destroy_buffer();
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ---------------------------------------------------------------------------
// 入口：创建窗口并运行消息 / 帧循环
// ---------------------------------------------------------------------------

pub fn run(initial_rom: Option<PathBuf>) -> i32 {
    unsafe {
        timeBeginPeriod(1);
        let scale = detect_scale();
        let hinst = GetModuleHandleW(ptr::null());
        let app_icon = LoadIconW(hinst, 1 as *const u16);
        let icon = if app_icon.is_null() {
            LoadIconW(ptr::null_mut(), IDI_APPLICATION)
        } else {
            app_icon
        };
        let app_icon_sm = LoadIconW(hinst, 2 as *const u16);
        let icon_sm = if app_icon_sm.is_null() { icon } else { app_icon_sm };
        let class_name = w("CoreMemoEmulatorWindow");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: icon,
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: icon_sm,
        };
        RegisterClassExW(&wc);

        let about_class = w("CoreMemoEmulatorAbout");
        let about_wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(about_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: icon,
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: about_class.as_ptr(),
            hIconSm: icon_sm,
        };
        RegisterClassExW(&about_wc);

        let menu = build_menu();
        let ui = Box::new(Ui::new(Paths::discover(), scale, menu));
        let ui_ptr = Box::into_raw(ui);

        let mut rc = RECT {
            left: 0,
            top: 0,
            right: (1200.0 * scale) as i32,
            bottom: (800.0 * scale) as i32,
        };
        AdjustWindowRectEx(&mut rc, WS_OVERLAPPEDWINDOW, 1, WS_EX_ACCEPTFILES);
        let initial_title = format!("核忆模拟器 v{}", env!("CARGO_PKG_VERSION"));
        let title = w(&initial_title);
        let hwnd = CreateWindowExW(
            WS_EX_ACCEPTFILES,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rc.right - rc.left,
            rc.bottom - rc.top,
            ptr::null_mut(),
            menu,
            hinst,
            ui_ptr as *const _,
        );
        if hwnd.is_null() {
            drop(Box::from_raw(ui_ptr));
            timeEndPeriod(1);
            return 1;
        }

        (*ui_ptr).hwnd = hwnd;
        DragAcceptFiles(hwnd, 1);
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        (*ui_ptr).update_menu();
        (*ui_ptr).update_title();
        if let Some(path) = initial_rom {
            (*ui_ptr).start_path(&path);
        }
        (*ui_ptr).invalidate();

        // 启动后异步检查 GitHub Release，结果通过 channel 回到 UI 线程显示 toast。
        let update_rx = spawn_update_check();

        let mut msg: MSG = std::mem::zeroed();
        let mut running = true;
        while running {
            while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    running = false;
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if !running {
                break;
            }
            if let Ok(status) = update_rx.try_recv() {
                if let UpdateStatus::Newer(tag) = status {
                    (*ui_ptr).toast(format!("发现新版本 {tag}，请到 GitHub 下载更新"));
                }
            }
            let ui = &mut *ui_ptr;
            if ui.mode == Mode::Emulator && ui.session.is_some() {
                let now = Instant::now();
                if now >= ui.next_frame {
                    ui.tick_frame();
                    ui.next_frame += Duration::from_nanos(FRAME_NS);
                    let after = Instant::now();
                    // 落后超过 40 ms（例如拖动窗口 / 弹出对话框）时重新对齐节拍，避免追帧风暴
                    if ui.next_frame + Duration::from_millis(40) < after {
                        ui.next_frame = after;
                    }
                } else {
                    let wait = (ui.next_frame - now).min(Duration::from_millis(3));
                    if !wait.is_zero() {
                        std::thread::sleep(wait);
                    }
                }
            } else {
                std::thread::sleep(Duration::from_millis(4));
            }
        }

        let ui = Box::from_raw(ui_ptr);
        ui.flush_sram();
        drop(ui);
        timeEndPeriod(1);
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_about_placement_roundtrip_fields() {
        let pl = parse_about_placement("120 80 760 420 3\n").expect("应解析成功");
        assert_eq!(pl.length, size_of::<WINDOWPLACEMENT>() as u32);
        assert_eq!(pl.showCmd, 3);
        assert_eq!(pl.rcNormalPosition.left, 120);
        assert_eq!(pl.rcNormalPosition.top, 80);
        assert_eq!(pl.rcNormalPosition.right, 760);
        assert_eq!(pl.rcNormalPosition.bottom, 420);
    }

    #[test]
    fn parse_about_placement_rejects_invalid_and_normalizes_minimized() {
        assert!(parse_about_placement("10 20 10 20 1").is_none());
        assert!(parse_about_placement("10 20 100 80").is_none());
        let pl = parse_about_placement("10 20 100 80 6").expect("应解析成功");
        assert_eq!(pl.showCmd, SW_SHOW as u32);
    }

    #[test]
    fn parse_github_tag_name_from_release_json() {
        let json = r#"{"url":"...","tag_name":"v0.2.0","name":"Release"}"#;
        assert_eq!(parse_tag_name(json).as_deref(), Some("v0.2.0"));
        assert_eq!(parse_tag_name(r#"{"draft":false}"#), None);
    }

    #[test]
    fn version_comparison_ignores_prefix_and_prerelease() {
        assert_eq!(version_tuple("v0.1.0"), Some((0, 1, 0)));
        assert_eq!(version_tuple("1.2.3-beta"), Some((1, 2, 3)));
        assert!(is_newer_version("v0.2.0", "0.1.0"));
        assert!(!is_newer_version("v0.1.0", "0.1.0"));
        assert!(!is_newer_version("0.1.0-beta", "0.1.0"));
    }
}
