# CoreMemoEmulator Windows 前端（`apps/windows`）

Windows 原生桌面端：**Win32 + GDI + WinMM + XInput**，零 UI 框架、零 C++ 运行时。
窗口与音频仅借助 `windows-sys`（~0.61）声明系统调用；模拟器核心直接在进程内以 Rust 依赖方式使用
（`corememo-core` / `corememo-fc` / `corememo-ps` / `corememo-arcade`），无需经过 C ABI。手机端的 FFI（`corememo-ffi`）仍保留给
iOS / Linux 及其它外部前端。

- 包名：`corememo-windows`，cargo 原始产物：`CoreMemoEmulator.exe`
- 分发产物：`CoreMemoEmulator-v<版本>-<架构>.exe`（如 `CoreMemoEmulator-v0.1.0-x86_64.exe`），由 `scripts/build-windows.sh` 生成到 `target/release/` 与项目根目录
- 版本：随 workspace（v0.1.0），Apache-2.0

## 功能

| 模块 | 说明 |
| --- | --- |
| 游戏库 | 扫描 `文档\CoreMemoEmulator\roms`（以及 exe 目录、当前目录下的 `roms\`）；菜单 / `O` / `Ctrl+O` 打开文件对话框；支持把 ROM 文件或文件夹**拖进窗口**导入；按扩展名匹配 `CORES` 注册表，可用的核心优先，未实现的 PSP 显示“即将支持”且拒绝启动；导入大小上限按核心区分（FC / 街机 64 MB，PS 光盘镜像 `.bin/.iso/.img` 2 GiB） |
| 画面 | GDI `StretchDIBits` 最近邻缩放：优先整数倍（256×240 → 4× = 1024×960，PS 320×240 同理），4:3 等比居中、其余区域黑边；HUD（核心、FPS、分辨率）可在游戏内用 `F12` 隐藏 |
| 全屏 | `F11` 切到 `WS_POPUP` 覆盖当前显示器并隐藏菜单栏，再按 `F11` 恢复原位置 / 大小 / 菜单 |
| 音频 | WinMM `waveOut`：按核心 `audio_rate()` 打开（FC / 街机 48 kHz、PS 44.1 kHz）、立体声、16-bit PCM，4 块 × 2048 i16 缓冲轮换；`F10` 静音（立即 `waveOutReset` 清空队列）；无音频设备时静默运行 |
| 输入 | 键盘（方向键 / WASD 十字键、Z/J = A、X/K = B、C/U = X、V/I = Y、Shift = SELECT、Enter/Space = START、Q/E = L1/R1、1/3 = L2/R2 等，详见 `--help`）；物理手柄轮询 XInput（最多 4 个手柄分别控制 P1–P4；十字键、左摇杆、A/B/X/Y、START/BACK、肩键、扳机、摇杆按下），每玩家掩码独立合并；PS 下 A/B/X/Y 对应 ✕/○/□/△ |
| 菜单栏 | **文件**：打开 ROM 文件… / 刷新游戏列表 / 退出；**模拟器**：存档到槽位 1–3、读取槽位 1–3、重置、静音、全屏、显示 HUD、返回游戏列表（游戏库中自动置灰）；**帮助**：快捷键、关于、免责声明 |
| 存档 | 即时存档 3 槽 `<romKey>.slot<N>.state`；电池存档 `<romKey>.sram`（进入游戏时载入，返回列表 / 退出 / 关窗时写回） |
| 节拍 | 60.099 fps（与 NTSC FC 的 60.0988 Hz 一致），使 48 kHz 音频产出与 `waveOut` 消费速率平衡；单线程消息循环内按 `Instant` 调度，不追帧 |
| 版本与更新 | exe 内嵌 `VERSIONINFO`（随 workspace 版本生成）；启动时后台请求 GitHub Releases（无 Release 时回退仓库 `VERSION` 文件），发现新版本在游戏库显示 toast，网络失败静默 |

## 数据目录

```
%USERPROFILE%\Documents\CoreMemoEmulator\
├── roms\     导入的 ROM（游戏库）
├── states\   即时存档  <romKey>.slot1.state / .slot2 / .slot3
└── saves\    电池存档  <romKey>.sram
```

`romKey` 为文件名去扩展名并清洗非法字符（保留字母数字、`-`、`_`、`.`，其余替换为 `_`），与 Android 端命名规则一致。

## 构建与运行

需要：Rust stable（已验证 1.92）+ MSVC 工具链（`x86_64-pc-windows-msvc` 默认 host 即可）。无其它 SDK 依赖。

```bash
# 推荐：构建 release 并生成带版本/架构的分发文件
#   target/release/CoreMemoEmulator.exe                    cargo 原始产物
#   target/release/CoreMemoEmulator-v0.1.0-x86_64.exe      带版本/架构的可分发文件
#   CoreMemoEmulator-v0.1.0-x86_64.exe                     项目根目录副本
bash scripts/build-windows.sh

# 也可直接 cargo 构建（只生成 CoreMemoEmulator.exe，不带版本/架构文件名）
cargo build -p corememo-windows --release

# 单元测试
cargo test -p corememo-windows

# 无窗口自检：载入 ROM、运行 120 帧、校验渲染 / 音频 / 即时存档往返
./target/release/CoreMemoEmulator.exe --selftest target/demo.nes
./target/release/CoreMemoEmulator.exe --selftest target/demo_psx.iso

# 启动图形界面；给出 ROM 路径会用「导入并启动」流程（复制进游戏库后进入游戏）
./target/release/CoreMemoEmulator.exe --rom target/demo.nes
```

`target/demo.nes` 可由 `python scripts/gen_demo_rom.py target/demo.nes` 生成；
`target/demo_psx.iso` / `target/demo_psx.exe` 可由 `python scripts/gen_demo_psx.py target/demo_psx.iso` 生成（PS-X EXE 与 ISO9660 镜像，内含 SYSTEM.CNF）。

命令行参数：

| 参数 | 说明 |
| --- | --- |
| `--rom <路径>` / 直接给出路径 | 导入到游戏库并直接启动 |
| `--selftest [rom]` | 无窗口自检（默认依次查找 `target/demo.nes`、`demo.nes`、`target/demo_psx.iso`、`target/demo_psx.exe`） |
| `--version` / `-V` | 版本与核心注册表 |
| `--help` / `-h` | 用法与按键说明 |

## 快捷键

| 场景 | 按键 | 功能 |
| --- | --- | --- |
| 游戏库 | `↑` / `↓`、鼠标单击、滚轮 | 选择游戏（自动滚动） |
| 游戏库 | `Enter` / 双击 | 启动所选游戏 |
| 游戏库 | `O` / `Ctrl+O` | 打开 ROM 文件对话框 |
| 游戏库 | `F5` | 重新扫描游戏列表 |
| 游戏库 | `F1` | 快捷键帮助 |
| 游戏库 | 拖入文件 / 文件夹 | 导入（文件会直接启动，文件夹只导入并刷新） |
| 游戏中 | 方向键 / WASD | 十字键 |
| 游戏中 | `Z` / `J`、`X` / `K` | A、B |
| 游戏中 | `C` / `U`、`V` / `I` | X、Y（PS：□ / △） |
| 游戏中 | `Shift`、`Enter` / `空格` | SELECT、START |
| 游戏中 | `Q` / `E`、`1` / `3` | L1 / R1、L2 / R2（PS 肩键） |
| 游戏中 | `5` / 「模拟器 → 投币（街机）」 | 投币（街机核心，投给当前玩家；一次点击投一枚币） |
| 游戏中 | 「模拟器 → 当前玩家 → P1–P4」 | 切换键盘 / 投币菜单控制的玩家 |
| 游戏中 | 手柄左摇杆按下（L3） | 手柄投币（街机，投给该手柄对应的玩家，按住不会连投） |
| 游戏中 | `F5`、`F8` | 存档到槽位 1、读取槽位 1（其它槽位走「模拟器」菜单） |
| 游戏中 | `F9`、`F10`、`F11`、`F12` | 重置、静音、全屏、显示/隐藏 HUD |
| 游戏中 | `F1`、`Esc` | 快捷键帮助、返回游戏库（自动写回 SRAM） |
| 全局 | `Alt+F4` | 关闭窗口（写回 SRAM 后退出） |

## 源码结构

```
apps/windows/
├── Cargo.toml          # 包 corememo-windows，[[bin]] name = "CoreMemoEmulator"
├── README.md
└── src/
    ├── main.rs         # 入口：命令行参数、--version / --help / --selftest 分发
    ├── app.rs          # 平台无关逻辑：Paths、RomEntry、扫描 / 导入、Session、rom_key、mask_for_vk、selftest
    ├── win32.rs        # Win32 窗口、消息循环、游戏库与游戏绘制、菜单、全屏、键盘 / 拖放 / 文件对话框
    ├── audio.rs        # WinMM waveOut 多缓冲输出（采样率随核心，stereo i16）
    └── gamepad.rs      # XInput 轮询 → 统一按键位
```

实现要点：

- **帧缓冲格式转换**：核心输出 RGBA8888（内存字节 R,G,B,A），GDI 32bpp `BI_RGB` 需要 B,G,R,X；每帧在 `Session::prepare_frame` 中做 `u32::swap_bytes()` 拷贝到 `frame_copy`，再交给 `StretchDIBits`。`BITMAPINFOHEADER.biHeight` 取负值表示自上而下，避免额外翻转。
- **DPI**：启动时 `SetProcessDPIAware()` 并按系统 DPI 计算缩放系数（96 DPI 为 1.0，上限 2.5），字体、行高、边距、初始窗口尺寸统一按系数缩放。
- **节拍**：`timeBeginPeriod(1)` 提升定时器精度；消息循环用 `PeekMessageW` 抽干消息后，若在游戏中且到达下一帧时间则 `run_frame` 并 `InvalidateRect`，否则睡眠至多 3 ms。落后超过 40 ms（拖动窗口、弹出对话框）时重新对齐，不追帧。
- **音频**：`push` 累积到 2048 个 i16 后找空闲 / 已完成（`WHDR_DONE`）的 `WAVEHDR` 写入驱动；驱动长时间不可写时丢弃最旧数据，避免延迟累积。
- **物理手柄**：`XInputGetState(0)` 轮询；摇杆死区 12000，扳机阈值 100。

## 已完成的验证（2026-12-21，本机 Windows）

- `cargo test --workspace`：52 个测试全部通过（含本 crate 3 个单元测试）。
- `CoreMemoEmulator.exe --selftest target/demo.nes`：120 帧渲染非背景像素 56320 个、音频 191684 个 i16 样本、即时存档 12761 字节往返一致。
- 实机窗口运行（`--rom target/demo.nes`，界面截图见 `target/shots/`）：
  - 渲染：背景砖块 + 4 个精灵清晰显示，整数 3 倍放大（768×720）居中，HUD 显示「FC · 60.1 FPS · 第 N 帧 · 256×240」；
  - 输入：按住 `→` 后精灵整体右移；F8 读档后回到存档时位置（画面与存档帧一致）；
  - 存档：F5 生成 `demo.slot1.state`（12761 字节）并显示 toast「已存档到槽位 1（12761 字节）」；
  - 菜单 / 窗口：`Esc` 返回游戏库（列表显示 demo，`FC` 徽标）；`Enter` 重新进入；`F11` 全屏 `(0,0,2560,1440)` → 再按恢复 `(156,156,1216,859)`；`F12` 隐藏 HUD；`Alt+F4` / `WM_CLOSE` 正常退出；
  - 音频：进程已加载 `WINMM.dll` / `winmmbase.dll`（`waveOutOpen` 成功；本机 3 个 waveOut 设备）。

## PS1 自检（2026-12-23）

- `CoreMemoEmulator-v0.1.0-x86_64.exe --selftest target/demo_psx.iso` 与 `--selftest target/demo_psx.exe`：
  - 核心 `PlayStation [PS]`，320×240，测试帧非背景像素 21571 个；
  - 音频 120 帧共 176400 个 i16 样本（44100 Hz 立体声）；
  - 即时存档往返一致（3674864 字节）；`result: PASS`。
- `target/demo_psx.exe` / `target/demo_psx.iso` 由 `python scripts/gen_demo_psx.py <输出路径>` 生成。
