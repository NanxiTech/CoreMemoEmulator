# CoreMemoEmulator Linux 前端（`apps/linux`，占位）

当前仅为**占位骨架**：`corememo-linux` 可编译运行，但只打印核心注册表与规划说明，不提供图形界面。

```bash
cargo run -p corememo-linux
```

## 规划

与 Windows 前端保持同构的分层：平台壳（窗口 / 音频 / 手柄）+ 共享的 `app` 逻辑层（可复用
`apps/windows/src/app.rs` 的 Paths / Session / 扫描导入 / 存档逻辑，抽为 `crates/corememo-desktop` 或直接引入）。

| 模块 | 计划方案 |
| --- | --- |
| 窗口 / 渲染 | X11 / Wayland 原生（或 `winit`），像素缓冲最近邻缩放输出到 OpenGL / Vulkan（或纯软件 XPutImage + Shm 起步） |
| 音频 | ALSA（`libasound`）或 PipeWire，48 kHz 立体声 S16；必要时用 `cpal` 统一封装 |
| 输入 | 键盘 XKB 键码映射（同 Windows `mask_for_vk`）；手柄走 `evdev` / `/dev/input/js*`（或 SDL3 GameController 兼容层） |
| 打包 | `.desktop` 文件 + AppImage / Flatpak 清单；数据目录遵循 XDG：`~/.config/corememo`、`~/.local/share/corememo/{roms,states,saves}` |
| 存档格式 | 与 Android / Windows 完全一致：`<romKey>.slot<N>.state`（即时存档）、`<romKey>.sram`（电池存档） |

## 目录约定

- 包名 `corememo-linux`，可执行文件 `corememo-linux`（与 `apps/windows` 的 `corememo-windows` / `CoreMemoEmulator-v<版本>-<架构>.exe` 对应）。
- 后续实现时：本目录放平台壳文件（`src/main.rs`、`src/x11.rs`、`src/audio.rs`、`src/gamepad.rs`），共享逻辑优先上移到 `crates/corememo-desktop` 以避免与 Windows 重复维护。
- 前端同样只依赖 `corememo-core` / 各核心 crate（或经 `corememo-ffi`），不直接依赖核心内部模块。
