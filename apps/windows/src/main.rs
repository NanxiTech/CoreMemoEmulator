//! CoreMemoEmulator Windows 桌面前端入口。
//!
//! 用法：
//!   CoreMemoEmulator.exe                 启动图形界面（游戏库）
//!   CoreMemoEmulator.exe <rom>           导入并直接启动指定 ROM（也支持 `--rom <rom>`）
//!   CoreMemoEmulator.exe --selftest [rom]  无窗口冒烟自检（核心 / 渲染 / 音频 / 即时存档）
//!   CoreMemoEmulator.exe --version       版本与核心注册表信息

mod app;

#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod gamepad;
#[cfg(windows)]
mod win32;

use corememo_core::CORES;
use std::path::PathBuf;

fn print_version() {
    println!("核忆模拟器 CoreMemoEmulator Windows v{} (FFI API v1)", env!("CARGO_PKG_VERSION"));
    for core in CORES {
        println!(
            "  [{}] {:<4} {:<26} {}  ({})",
            core.id,
            core.short_name,
            core.name,
            core.description,
            if core.available { "可用" } else { "即将支持" }
        );
    }
}

fn print_help() {
    println!(
        "核忆模拟器 CoreMemoEmulator Windows v{} — FC / NES / PS1 / 街机 模拟器\n\n\
用法：\n  CoreMemoEmulator.exe [选项] [ROM 路径]\n\n\
选项：\n  --rom <路径>        导入并启动指定 ROM\n  --selftest [rom]    无窗口自检：运行 120 帧并校验渲染 / 音频 / 即时存档往返\n  --version, -V       显示版本与核心注册表\n  --help, -h          显示本帮助\n\n\
游戏中按键：\n  方向键 / WASD  十字键\n  Z / J          A 键        X / K   B 键\n  C / U          X 键        V / I   Y 键\n  Shift          SELECT      Enter / 空格  START\n  Q / E          L1 / R1     1 / 3   L2 / R2\n  F5 / F8        存档 / 读档（槽位 1；菜单可选 1–3）\n  F9 重置   F10 静音   F11 全屏   F12 HUD   F1 帮助   Esc 返回游戏库\n\n\
游戏库：\n  ↑/↓ 选择，Enter 启动，O 打开 ROM 文件，F5 刷新；也可把 ROM 文件或文件夹拖进窗口。\n  PS 支持 .bin / .iso / .img 光盘镜像（SYSTEM.CNF 引导）与 PS-X EXE 自制程序，\n  使用 HLE BIOS（无需真实 BIOS 文件）；PS 存档位于同一 saves 目录。\n  ROM 与存档位于：文档\\CoreMemoEmulator\\（roms / states / saves）\n\n\
免责声明：\n  本软件仅供学习、研究、开发测试及个人备份等合法非商业用途，不包含、不提供、\n  不分发任何游戏 ROM / BIOS；相关游戏与商标版权归各自权利人所有。\n  完整声明见项目根目录 DISCLAIMER.md 或菜单「帮助 → 免责声明」。",
        env!("CARGO_PKG_VERSION")
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut rom: Option<PathBuf> = None;
    let mut selftest: Option<Option<PathBuf>> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--version" | "-V" => {
                print_version();
                return;
            }
            "--help" | "-h" => {
                print_help();
                return;
            }
            "--selftest" => {
                if i + 1 < args.len() && !args[i + 1].starts_with("--") {
                    selftest = Some(Some(PathBuf::from(&args[i + 1])));
                    i += 1;
                } else {
                    selftest = Some(None);
                }
            }
            "--rom" => {
                i += 1;
                if i < args.len() {
                    rom = Some(PathBuf::from(&args[i]));
                } else {
                    eprintln!("--rom 需要一个 ROM 路径");
                    std::process::exit(2);
                }
            }
            other if !other.starts_with('-') => rom = Some(PathBuf::from(other)),
            other => {
                eprintln!("未知参数：{other}（使用 --help 查看用法）");
                std::process::exit(2);
            }
        }
        i += 1;
    }

    if let Some(opt) = selftest {
        std::process::exit(app::selftest(opt));
    }
    launch_gui(rom);
}

#[cfg(windows)]
fn launch_gui(rom: Option<PathBuf>) {
    std::process::exit(win32::run(rom));
}

#[cfg(not(windows))]
fn launch_gui(_rom: Option<PathBuf>) {
    eprintln!("corememo-windows 仅支持 Windows 平台；Linux / iOS 前端见 apps/linux、apps/ios 的占位说明。");
    std::process::exit(1);
}
