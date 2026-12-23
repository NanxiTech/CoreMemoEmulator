# CoreMemoEmulator 架构说明

本文描述从核心到前端的四层结构、统一接口、FFI 约定、Android 与 Windows 两端的线程与渲染 / 音频 / 输入管线，以及存档格式。

## 1. 分层

```
corememo-core    统一抽象：Core trait、button 位掩码、CoreError、CORES 注册表、StateWriter/StateReader
corememo-fc      FC 核心实现
corememo-ps      PS1 核心实现（R3000A/GTE/GPU/SPU/CD-ROM/HLE BIOS）
corememo-arcade  街机核心实现（CPS-1 + QSound HLE）
corememo-psp     PSP 核心（规划中，遵循同一接口）
corememo-ffi     C ABI（cm_*）+ JNI（Java_com_corememo_app_emu_NativeCore_*），产物 libcorememo
apps/android     Kotlin 前端（ROM 库、模拟器界面、虚拟手柄、音频输出）
apps/windows     Windows 原生前端（Rust + Win32/GDI/WinMM/XInput；直接依赖核心 crate）
apps/ios         iOS 占位骨架（SwiftUI + corememo.h，待 macOS 编译验证）
apps/linux       Linux 占位（corememo-linux，仅规划说明）
```

依赖方向严格单向：`corememo-fc` / `corememo-ps` / `corememo-arcade` → `corememo-core`，`corememo-ffi → corememo-core + 各核心 crate`。Android 经 JNI、iOS / 外部 C 前端经 C ABI 使用 `corememo-ffi`；Windows（以及后续 Rust 桌面端）与核心同进程，直接依赖 `corememo-core` / 各核心 crate，不经 FFI。核心 crate 不含任何平台 / FFI / unsafe 代码（平台相关代码集中在 `corememo-ffi` 与各 `apps/*`）。

## 2. 统一核心接口（`corememo_core::Core`）

```rust
pub trait Core: Send {
    fn info(&self) -> CoreInfo;
    fn load_rom(&mut self, rom: &[u8]) -> Result<(), CoreError>;
    fn reset(&mut self);
    fn run_frame(&mut self, buttons: &[u32; 4]);      // 每个玩家一个按键位掩码
    fn framebuffer(&self) -> &[u32];                   // RGBA8888，width*height
    fn frame_width(&self) -> usize;
    fn frame_height(&self) -> usize;
    fn audio_rate(&self) -> u32;                       // 48000（FC/街机）或 44100（PS）
    fn take_audio(&mut self, out: &mut Vec<i16>);      // 追加交错立体声采样
    fn save_state(&mut self) -> Result<Vec<u8>, CoreError>;
    fn load_state(&mut self, data: &[u8]) -> Result<(), CoreError>;
    fn sram(&self) -> Option<&[u8]> { None }           // 电池存档（可选）
    fn set_sram(&mut self, _data: &[u8]) -> bool { false }
    fn debug_read(&self, _addr: u32) -> Option<u8> { None }
}
```

### 2.1 核心注册表 `CORES`

`CoreInfo { family, id, name, short_name, description, available, extensions }`：

| id | family | short_name | available | extensions |
| --- | --- | --- | --- | --- |
| 1 | Fc(1) | FC | true | nes, fds, unf, unif |
| 2 | Ps(2) | PS | true | bin, iso, img, exe |
| 3 | Psp(3) | PSP | false | iso, cso |
| 4 | Arcade(4) | 街机 | true | zip |

前端通过注册表动态生成「我的游戏」与「即将支持」列表，核心实现完成后只需把 `available` 置 `true` 并在 FFI 的 `Session::create` 增加分支。

### 2.2 按键位（`button` 模块 / `NativeCore.BTN_*` / `CM_BUTTON_*`）

```
bit 0..3   A B X Y
bit 4..5   SELECT START
bit 6..9   UP DOWN LEFT RIGHT
bit 10..13 L1 R1 L2 R2
bit 14..15 L3 R3
bit 16     GUIDE（呼出模拟器菜单，不传给核心）
bit 17     COIN（街机投币：按玩家索引映射 COIN1–COIN4 / 5 键 / 手柄摇杆按下；FC 等主机忽略）
```

FC 只消费 A/B/SELECT/START/方向；街机（CPS-1）最多 4 人：`buttons[0]`/`buttons[1]` 对应 IN1 的 P1/P2，`buttons[2]`/`buttons[3]` 对应 IN2/IN3 的 P3/P4（方向 + A/B + COIN + START，P3/P4 另支持 X 作为第三键）；每玩家的 `COIN` 按索引映射 COIN1–COIN4，P1 另兼容 `L1/SELECT` 投币 1。PS（PS1）复用同一掩码：A→✕、B→○、X→□、Y→△、SELECT/START、方向键、L1/R1/L2/R2/L3/R3（低有效按钮字，经手柄 SIO 返回给软件）；其余位预留给 PSP。前端（虚拟手柄、物理手柄、键盘映射）为每个玩家合并掩码后通过 `set_buttons(player, mask)` 传入；街机前端对 COIN 做约 50 ms 上升沿脉冲（一次点击投一枚币，按住不连投）。

### 2.3 帧与音频约定

- `run_frame` 运行一帧（FC：约 29780 CPU 周期 / 60.0988 Hz；PS：564,480 周期 / 60 Hz；街机：CPS-1 60 Hz），帧内产生的音频追加到内部缓冲。
- `take_audio` 返回交错立体声 `i16`（`[L,R,...]`）并清空内部缓冲；采样率由 `audio_rate()` 提供：FC / 街机 48 kHz（FC 每帧约 1598 个 i16，含帧边界 ±1 抖动），PS 44.1 kHz（每帧 735 个立体声帧 = 1470 个 i16）。
- 帧缓冲为 packed `u32`，内存字节序 R,G,B,A（小端机值 `0xAABBGGRR`），与 Android `Bitmap.Config.ARGB_8888`、iOS `CGImage`（RGBA8888 + byteOrderDefault 需注意）兼容。

### 2.4 错误类型 → FFI 错误码

| CoreError | C 错误码 | 含义 |
| --- | --- | --- |
| — | `CM_OK` (0) | 成功 |
| `Other` / 非法参数 | `CM_ERR_INVALID_ARG` (-1) | 参数无效 |
| `UnsupportedCore` | `CM_ERR_UNSUPPORTED_CORE` (-2) | 核心未实现 |
| `InvalidRom` | `CM_ERR_INVALID_ROM` (-3) | ROM 非法 |
| `UnsupportedFeature` | `CM_ERR_UNSUPPORTED_FEATURE` (-4) | 未实现的 mapper / 特性 |
| `UnsupportedSystem` | `CM_ERR_UNSUPPORTED_SYSTEM` (-5) | 制式不支持（PAL） |
| `NoRom` | `CM_ERR_NO_ROM` (-6) | 未载入 ROM |
| `InvalidState` | `CM_ERR_INVALID_STATE` (-7) | 存档损坏 / 版本不匹配 |
| panic | `CM_ERR_PANIC` (-100) | 被 `catch_unwind` 捕获 |

## 3. FFI 层（`corememo-ffi`）

- `src/lib.rs`：C ABI，全部函数用 `catch_unwind` 包裹；`Session` 持有 `Box<dyn Core>`、4 个玩家按键与待取音频队列（上限约 4 秒，防止前端不取音频导致内存增长）。
- `src/jni_bridge.rs`：仅在 `target_os = "android"` 编译，与 C ABI 共用 `Session` 与错误码；对应 Kotlin 类 `com.corememo.app.emu.NativeCore`。
- `include/corememo.h`：C 头文件（iOS / Windows / Linux 使用），与 `lib.rs` 导出的符号一一对应。

### 3.1 C ABI 函数一览

| 分组 | 函数 |
| --- | --- |
| 版本/注册表 | `cm_api_version`, `cm_core_count`, `cm_core_info(index)`, `cm_core_find(id)`, `cm_core_info_text(index, buf, len)` |
| 会话 | `cm_session_create(core_id)`, `cm_session_destroy` |
| 运行 | `cm_load_rom`, `cm_reset`, `cm_set_buttons(player, mask)`, `cm_run_frame(buttons, count)`, `cm_run_frame_current`, `cm_frame_width/height`, `cm_framebuffer`, `cm_audio_rate`, `cm_take_audio`, `cm_audio_pending` |
| 即时存档 | `cm_save_state(&out, &len)`（缓冲由 `cm_free_buffer` 释放）, `cm_load_state` |
| 电池存档 | `cm_sram(&len)`, `cm_load_sram` |
| 调试 | `cm_debug_read(addr, &val)` |

`cm_core_info_text` 的文本格式：`id\tshort_name\tavailable\tname\text1,ext2\tdescription`，JNI 的 `nativeCoreInfoText` 复用同一格式（Kotlin 侧 `CoreInfo.parse` 解析）。

### 3.2 JNI 方法（`com.corememo.app.emu.NativeCore`）

`nativeApiVersion`, `nativeCoreCount`, `nativeCoreInfoText(index)`, `nativeCreate(coreId): Long`, `nativeDestroy(handle)`, `nativeLoadRom(handle, ByteArray): Int`, `nativeReset`, `nativeSetButtons(handle, player, mask)`, `nativeRunFrame(handle): Int`, `nativeFrameWidth/Height`, `nativeAudioRate`, `nativeFramebuffer(handle): ByteBuffer`（DirectByteBuffer，零拷贝指向核心帧缓冲）, `nativeTakeAudio(handle, ShortArray): Int`, `nativeAudioPending`, `nativeSaveState: ByteArray?`, `nativeLoadState(handle, ByteArray): Int`, `nativeSram: ByteArray?`, `nativeLoadSram(handle, ByteArray): Int`, `nativeDebugRead(handle, addr): Int`。

句柄为 `Long`（0 表示无效）；所有返回 `Int` 状态的方法使用同一套错误码。

## 4. Android 前端

### 4.1 模块

| 文件 | 职责 |
| --- | --- |
| `emu/NativeCore.kt` | `System.loadLibrary("corememo")`、external 声明、错误码与按键位常量 |
| `emu/CoreRegistry.kt` | 从原生注册表解析 `CoreInfo` 列表，按扩展名匹配核心 |
| `emu/EmulatorSession.kt` | 会话句柄包装：载入 ROM、尺寸/采样率缓存、按键、取帧/音频、存档、SRAM、释放 |
| `emu/EmulatorEngine.kt` | 模拟线程：每帧「命令队列 → 4 玩家按键合并（虚拟 / 物理掩码 + 各玩家投币脉冲）→ runFrame → 音频写出 → 渲染回调 → 节流」 |
| `emu/GamepadMapper.kt` | 物理手柄 / 键盘 → 按键位掩码（键码 + 摇杆/扳机/HAT 轴） |
| `ui/MainActivity.kt` | ROM 库（SAF 导入、列表、删除确认）、核心列表 |
| `ui/RomStore.kt` | 私有目录管理：`files/roms`、`files/saves`、`files/states`；SAF 复制导入 |
| `ui/EmulatorActivity.kt` | 模拟器界面：Surface 渲染、菜单（当前玩家 P1–P4 / 街机投币 / 存档 / 读档 / 重置 / 声音 / 退出）、生命周期与 SRAM 写回、按设备 ID 的多手柄输入分发 |
| `ui/VirtualGamepadView.kt` | 触屏虚拟手柄（多点触控、十字键 8 向、A/B/SELECT/START/投币） |

### 4.2 线程模型

- UI 线程：`EmulatorSession` 创建、载入 ROM、载入 SRAM（引擎启动前）；之后仅通过 `AtomicInteger`（虚拟/物理掩码）与 `callOnThread` 命令队列与引擎交互。
- 引擎线程 `corememo-emu`（`THREAD_PRIORITY_DISPLAY`）：独占原生会话——所有 `run_frame`、`save_state`、`load_state`、`reset`、`sram` 调用都在这条线程执行。
- `EmulatorEngine.callOnThread { ... }`：投递命令并通过 `CountDownLatch` 等待（至多 1.5s），供 UI 线程触发存档 / 读档 / 重置。
- 暂停 / 销毁：`engine.stop()` 等待线程退出后，当前线程再读 SRAM 写文件，避免并发访问核心。

引擎循环节拍：每帧以 `1e9 / 60` ns 为目标用 `LockSupport.parkNanos` 节流；启用声音时 `AudioTrack.write` 的阻塞写同时承担实时节流。

### 4.3 画面渲染

1. `nativeFramebuffer(handle)` 返回指向核心 `Vec<u32>` 的 DirectByteBuffer（零拷贝）。
2. 引擎线程每帧 `framebuffer.rewind(); bitmap.copyPixelsFromBuffer(fb)`（Bitmap 为 ARGB_8888，内存布局 RGBA，与核心一致）。
3. `holder.lockCanvas()` → 涂黑 → 计算等比缩放目标矩形（保持 256:240）→ `drawBitmap(bitmap, null, dst, paint)`（`isFilterBitmap = false`，最近邻像素风）→ `unlockCanvasAndPost`。
4. 500ms 更新一次 HUD 帧率文本（`runOnUiThread`）。

> 后续可替换为 `SurfaceControl` / `ImageReader` + GLES 纹理上传，以降低 4K 屏下软件缩放开销。

### 4.4 音频输出

- `AudioAttributes.USAGE_GAME + CONTENT_TYPE_MUSIC`，`PCM_16BIT`，`CHANNEL_OUT_STEREO`，采样率取 `session.audioRate`（FC / 街机 48000，PS 44100）。
- 缓冲约 200ms（`max(minBufferSize, rate/5*4)` 字节），`MODE_STREAM`；每帧把 `audioPending` 的全部采样取到 `ShortArray(8192)` 后阻塞写入。
- 菜单可切换静音：引擎线程释放 / 重建 `AudioTrack`，同时清空待取音频。
- 在模拟器（软件 GPU、无硬件加速）上帧率低于 60 时会出现音频欠载；真机 60 FPS 下产出与消费平衡。

### 4.5 输入

- 虚拟手柄：`VirtualGamepadView` 按触点多点跟踪，D-pad 取相对圆心的方向（含斜向），松开自动清除；掩码变化回调 `engine.setVirtualMask(mask, activePlayer)`。
- 物理手柄 / 键盘：`EmulatorActivity.dispatchKeyEvent` / `dispatchGenericMotionEvent` 交给 `GamepadMapper`，按设备 ID 分配玩家（每个手柄稳定占一个玩家槽位，键盘归当前玩家），`keyMask | axisMask` 以 `engine.setPhysicalMask(mask, player)` 写入；引擎按玩家分别保存虚拟 / 物理掩码并按位或。
- 手柄投币：L3/R3（或 AXIS_RZ）映射 COIN，在 `EmulatorActivity` 按键上升沿调用 `engine.triggerCoin(player)`；菜单「P1–P4」可切换虚拟手柄 / 键盘 / 投币菜单控制的玩家。
- `GUIDE`（手柄 MODE 键）用于呼出 / 收起菜单；其余按键位当前由 FC 核心按需消费。
- Android TV：同一份代码通过 product flavor `tv` 构建（包名 `com.corememo.app.tv`），`src/tv` 覆盖清单（`LEANBACK_LAUNCHER`、横幅、不要求触摸屏、主界面横屏）与资源（`is_tv=true`）。TV 上主界面使用焦点导航（`bg_*_focusable` selector）；游戏中顶栏打开时焦点交给系统导航（`dispatchKeyEvent` 检测 `topBar.hasFocus()` 后直接放行），`MENU` 或 `BACK` 键开关菜单，执行菜单项后自动收起；`hasSystemFeature("android.hardware.touchscreen")` 决定虚拟手柄默认显隐（菜单可切换并记忆）。

### 4.6 存档

| 类型 | 位置 | 触发 |
| --- | --- | --- |
| 即时存档（3 档） | `files/states/<romKey>.slot<N>.state` | 菜单「存档 / 读档」，经 `callOnThread` 在引擎线程执行 |
| 电池存档 SRAM | `files/saves/<romKey>.sram` | 进入游戏时若有则载入；`onPause` / `surfaceDestroyed` / `onDestroy` / 退出时写回 |

`romKey` 为导入后文件名（去扩展名）；删除游戏时一并删除其存档。

## 5. Windows 桌面前端（`apps/windows`）

Windows 端是纯 Rust 桌面壳（包 `corememo-windows`，cargo 原始产物 `CoreMemoEmulator.exe`，分发产物 `CoreMemoEmulator-v<版本>-<架构>.exe`），**直接依赖 `corememo-core` / `corememo-fc` / `corememo-ps` / `corememo-arcade`** 而非 C ABI（同进程、无 FFI 边界），系统调用仅通过 `windows-sys` 声明。

| 文件 | 职责 |
| --- | --- |
| `src/main.rs` | 参数解析（`--rom`、`--selftest`、`--version`、`--help`），非 Windows 平台给出提示 |
| `src/app.rs` | 平台无关逻辑：`Paths`（`文档\CoreMemoEmulator\{roms,states,saves}`）、ROM 扫描 / 导入、`entry_for_path`（按 `CORES` 匹配核心）、`Session`（核心 + 帧副本 + 音频 + 存档 / SRAM）、`rom_key`、`mask_for_vk`、`selftest` |
| `src/win32.rs` | 窗口类 `CoreMemoEmulatorWindow`、消息循环（PeekMessage 抽干 + 帧调度）、菜单栏、游戏库 / 游戏双模式自绘（GDI）、全屏、拖放、文件对话框、键盘 / 鼠标输入、toast 与 HUD |
| `src/audio.rs` | `AudioOut`：WinMM `waveOut`，48 kHz 双声道 16-bit，4 块 × 2048 i16 环形缓冲，`WHDR_DONE` 复用，`reset()` 清空 |
| `src/gamepad.rs` | `poll_players`：轮询 0–3 号 XInput 手柄分别控制 P1–P4；`poll_mask(player)` 映射十字键 / 左摇杆 / A/B/X/Y / START/BACK / 肩键 / 扳机；左摇杆按下同时映射 COIN（街机投币） |

### 5.1 模式与线程模型

- 单线程 GUI：消息循环在 UI 线程内直接运行模拟帧（`tick_frame`），无独立模拟线程与锁。
- `Mode::Library`：`↑/↓`、鼠标、滚轮选择；`Enter` / 双击启动；`O` / `Ctrl+O` 文件对话框；`F5` 刷新；拖入文件 / 文件夹导入。
- `Mode::Emulator`：切换后菜单栏「模拟器」项启用；`Esc` 或菜单「返回游戏列表」触发 `leave_game`：退出全屏 → 写回 SRAM → 清空音频队列 → 释放会话 → 回到游戏库。
- 帧调度：`FRAME_NS = 16_639_000`（≈60.099 fps，与 NTSC FC 帧率匹配，使 48 kHz 音频产出与消费平衡）；每次循环抽干窗口消息后，若 `Instant::now() >= next_frame` 则 `tick_frame` 并 `next_frame += FRAME_NS`；落后 >40 ms 时把 `next_frame` 重置为当前时间（不追帧）。空闲时 `sleep` 至多 3 ms（`timeBeginPeriod(1)` 保证定时器精度）。
- `tick_frame`：`XInput` 4 路掩码（各玩家独立）| 当前玩家键盘掩码（菜单可切换 P1–P4）| 各玩家投币上升沿脉冲 → `Core::run_frame(&buttons[0..4])` → `take_audio` → `AudioOut::push`（静音时丢弃）→ 更新 1 秒窗口 FPS → `InvalidateRect` 触发重绘。

### 5.2 渲染管线

1. `Session::prepare_frame`：核心帧缓冲 RGBA8888（小端 `0xAABBGGRR`，内存 R,G,B,A）逐像素 `u32::swap_bytes()` → GDI 32bpp `BI_RGB` 所需字节序（B,G,R,X）。
2. 计算目标矩形：优先整数倍放大（256×240 在 1200×800 客户区为 3× = 768×720），保持 4:3 居中；窗口小于一帧时浮点适配。
3. `SetStretchBltMode(COLORONCOLOR)` + `StretchDIBits`（`biHeight = -fh` 表示自上而下），最近邻输出；其余区域填黑。
4. HUD 与 toast 用 GDI 文字绘制（`CreateFontW` 微软雅黑、负高度按 DPI 缩放；`DrawTextW` 透明背景 + 偏移阴影）。

### 5.3 存档 / 路径

| 内容 | 路径 |
| --- | --- |
| ROM 库 | `%USERPROFILE%\Documents\CoreMemoEmulator\roms`（同时扫描 exe 目录与当前目录下的 `roms\`） |
| 即时存档 | `states\<romKey>.slot1.state` ~ `.slot3.state`（`F5` / `F8` 操作槽位 1，菜单可选 1–3） |
| 电池存档 | `saves\<romKey>.sram`（启动会话时载入；返回列表 / `WM_CLOSE` / `WM_DESTROY` 时写回） |

存档格式与 Android 完全相同（见第 6 节）。`romKey` 与 Android 端规则一致：文件名去扩展名，非字母数字 / `-` / `_` / `.` 的字符替换为 `_`。

## 6. 存档数据格式

### 6.1 即时存档（FC / PS / 街机）

- FC：`magic "CMFC"` + `version(u32=1)` + 各子模块状态（CPU、PPU、APU、卡带、RAM、按键移位寄存器、PPU 温度/总线锁存等）。载入采用「克隆 → 在克隆上反序列化校验 → 成功后整体提交」策略，失败不会破坏当前运行状态。反序列化会校验 `chr_is_ram` 与 mapper 种类，不匹配返回 `InvalidState`。
- PS：`magic "CPS1"` + `version(u32=1)` + CPU（GPR/HI/LO/PC/COP0/延迟槽/停机状态）、GTE（数据/控制寄存器/MAC）、2MB RAM、scratchpad、GPU（VRAM 1MB + 寄存器）、SPU（512KB RAM + 24 声道 + 寄存器）、CD-ROM、3 定时器、DMA、手柄、IRQ/内存控制等；总大小约 3.6 MB。
- 街机：`magic "CMARCADE"`（CPU / 总线 / 视频 / QSound 状态）。

### 6.2 状态读写辅助

`corememo_core::StateWriter` / `StateReader`：小端 `u8/bool/u16/u32/u64/bytes`，读取越界返回 `InvalidState("unexpected end of state")`。

## 7. FC 核心实现要点（corememo-fc）

- `nes.rs`：`Nes` 聚合 `Cpu`、`Ppu`、`Apu`、`Cart`、2KB 工作 RAM、手柄移位寄存器；`NesBus` 实现 `Bus`（PPU 寄存器镜像、`$4014` OAM DMA 计 513/514 周期、`$4016` 手柄 strobe/串行读、`$4020+` 卡带）。
- `run_frame`：每个 CPU 周期推进 3 个 PPU dot 和 1 个 APU 周期；NMI 在指令边界响应，若 NMI 锁存在某条指令的最后一个周期才拉高，则延迟一条指令再响应（贴近 6502 中断轮询时序，防止等待 VBlank 的 `$2002` 轮询被 NMI 抢先清标志）。
- `cpu/`：`step(opcode)` 指令级实现（`exec.rs` 256 项分发），周期精确到页跨越与分支。
- `ppu.rs`：逐 dot 状态机；扫描线 261 预渲染行清标志并 `v = t`；0–239 渲染；241 dot1 置 vblank；逐行合成背景 + 精灵；sprite 0 hit 记录触发 dot。
- `apu.rs`：帧计数器（4/5 步，可 IRQ）、Pulse×2、Triangle、Noise、DMC（CPU 周期取样），非线性混音 + 一阶高通，按 `48000 / 1789773` 累加生成采样。
- `cart/`：头解析（iNES / NES 2.0、trainer、PAL 拒绝、CHR RAM、CHR 截断宽松补 0）与 `Mapper` 枚举（Nrom / Mmc1 / UxRom / CnRom / Mmc3 / Mmc5 / AxRom / Vrc(25) / TqRom(119) / Jaleco140）各自实现 CPU/PPU 映射、镜像、IRQ（MMC3/TQROM 扫描线、MMC5 扫描线比较、VRC CPU 周期）、扩展属性与状态存档。`cart/patches.rs` 在加载时按 PRG 的 FNV-1a hash 精确匹配 ROM 并应用最小字节补丁（当前用于《激龟忍者传》汉化版绕过裁剪版 CHR 完整性校验），补丁先校验全部原字节再写入，避免误伤其它 ROM。

## 7.1 PS 核心实现要点（corememo-ps）

- `cpu.rs`：MIPS R3000A 指令级解释器（MIPS I 全量 + LWL/LWR/SWL/SWR、COP0、COP2/GTE 传送），通过 `Bus` trait 访问内存与外设；处理延迟槽、分支/跳转、`SYSCALL`/`BREAK`、中断（`SR` IE&IM2，非延迟槽才响应）；异常入口 0x80 / 0x180 与 HLE BIOS 向量 0xA0 / 0xB0 / 0xC0 由总线 `hle_exception` / `hle_bios` 接管；`pc == 0` 或未对齐跳转时停机，连续异常超过 100000 次触发异常风暴保护，避免空转。
- `gte.rs`：COP2 协处理器（32 个数据寄存器 + 32 个控制寄存器 + MAC 累加器），实现 RTPS/NCLIP/OP/DPCS/INTPL/MVMVA/NCDS/CDP/NCDT/NCS/NCT/SQR/DCPL/DPCT/AVSZ3/AVSZ4/RTPT/GPF/GPL/NCCT，含 16 位饱和与 FLAG 计算。
- `gpu.rs`：1MB VRAM 与 GP0/GP1 命令状态机；支持矩形/多边形/线段/精灵绘制、纹理页与 CLUT、4/8/15bit 纹理、半透明、抖动、绘制区域裁剪、显示区域与显示模式（256×240 / 320×240 等）；`render` 输出 RGBA8888 帧缓冲（320×240），`save/load` 序列化 VRAM 与寄存器。
- `spu.rs`：24 声道 ADPCM 解码 + ADSR 包络；SPU RAM 512KB、0x1A6 传输地址 / 0x1A8 传输数据（按 2 字节步进并回写地址）、主音量/混响/静音寄存器；按 44.1 kHz 混音输出交错立体声（每帧 735 帧）。
- `cdrom.rs`：1F801800–1F801803 bank 切换命令 / 参数 / 响应 FIFO；`Disc` 解析 ISO9660（PVD 扇区 16、根目录记录、`SYSTEM.CNF` 中 `BOOT = cdrom:\PSX.EXE;1`），支持 2048 字节用户扇区与 2352 原始扇区（`.bin`/`.cue`/`.img`）。
- `bus.rs`：`BusState` 聚合 2MB RAM、512KB BIOS 占位、1KB scratchpad、GPU/SPU/CD-ROM、IRQ（I_STAT 写 1 清除 / I_MASK）、3 定时器（dotclock / hblank / sysclk）、DMA（通道 2 GPU 含链表、3 CD-ROM、4 SPU、6 OTC）、手柄 SIO；`load_exe` 解析 PS-X EXE 头（pc/gp/t_addr/t_size/sp，负载自 0x800 起），`load_disc` 解析光盘并定位启动可执行文件；HLE BIOS 的 A0（文件、`putchar`/`puts`/`printf`、字符串与 `mem*` 函数、`setjmp`/`longjmp`、`InitHeap`、`FlushCache`、`exit`）、B0（事件、`InitPAD2`/`StartPAD2`/`StopPAD2`、CARD 函数、文件/控制台别名、`HookEntryInt`/`ReturnFromException`）、C0（`ChangeClearRCnt`）；异常向量 0x80/0x180 支持 `RFE` 恢复、硬件中断自动确认、`HookEntryInt` 中断钩子（按 jmp_buf 切入游戏 hook 并在 `ReturnFromException` 恢复上下文）与 `SYSCALL` 临界区（SR IEc/IEp/IEo 栈）；`System` 负责每帧 `run_frame`（564,480 周期、VBLANK、手柄缓冲、SPU 渲染）与 `save_state`/`load_state`。
- `lib.rs`：`PsCore` 按 `PS-X EXE` 魔数区分 EXE 与光盘镜像；`load_rom`、`run_frame`、`load_state` 后重渲染帧缓冲；`load_state` 失败不会破坏当前状态。

## 8. 扩展新平台 / 新核心的检查清单

新增核心（以 PSP 为例）：
1. 新建 `crates/corememo-psp`，实现 `Core`（`info` 返回注册表同款描述；扩展名与注册表一致）。
2. 在 `corememo-core` 的 `CORES` 将 id=3 的 `available` 改为 `true`。
3. 在 `corememo-ffi` 的 `Session::create` 增加 `3 => Box::new(PspCore::new())`；在 `apps/windows/src/app.rs` 的 `create_core` 增加同款分支（Rust 桌面前端直接创建核心）。
4. Android / Windows 端无需改核心列表：两端都从注册表动态匹配扩展名与可用性；如需专属按键布局（L/R 肩键、双摇杆等），Android 在 `VirtualGamepadView` 按核心能力追加控件，Windows 复用统一按键位掩码（键盘 `mask_for_vk` 与 XInput `poll_mask` 已覆盖肩键 / 扳机 / 摇杆按下等全部位）并按需在 HUD / 帮助中补充提示。

新增平台前端：
1. Rust 桌面端（Windows / 未来 Linux）：直接依赖 `corememo-core` / 各核心 crate；C / Swift / Kotlin 外部前端：引入 `libcorememo`（iOS：`staticlib` + `corememo.h` 放入 bridging header；桌面：`staticlib`/`cdylib`）。
2. 实现「核心选择 → 载入 ROM → 渲染线程循环（run_frame → 取帧 → take_audio → 音频设备）→ 输入采集」四步，错误信息用 `cm_*` 返回码或 `CoreError`；参考 `apps/windows/src/{app,win32,audio,gamepad}.rs` 的最小实现（约 2600 行，零外部 UI 依赖）。
