//! CoreMemoEmulator Linux 桌面前端（占位）。
//!
//! 目前仅打印规划说明：Linux 前端计划复用 `corememo-core` / `corememo-fc`，
//! 使用原生 X11/Wayland 窗口（或 winit）与 ALSA/PipeWire（或 cpal）输出，参见 `apps/linux/README.md`。

use corememo_core::CORES;

fn main() {
    println!("CoreMemoEmulator Linux 前端尚未实现（占位）。");
    println!("已注册的模拟器核心：");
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
    println!();
    println!("规划：X11 / Wayland + OpenGL/Vulkan 或 GDI 等价软件渲染，ALSA / PipeWire 音频，evdev / SDL GameController 手柄。");
    println!("详见 apps/linux/README.md。");
}
