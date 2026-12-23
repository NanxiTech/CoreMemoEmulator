# CoreMemoEmulator（核忆模拟器）

跨平台多主机模拟器（类「RetroArch」形态）：**Rust 编写可移植的模拟器核心，前端按平台分层**。

- 已支持核心：**FC（Famicom / NES）**、**PS1（PlayStation）**、**街机（CPS-1 / QSound）**
- 已支持前端：**Android**（手机 / 平板版 `com.corememo.app` 与 **Android TV 版** `com.corememo.app.tv`：ROM 库、触屏虚拟手柄、多物理手柄、音频、即时存档 / 电池存档、4 人输入与投币）、**Windows** 桌面前端（Win32 原生：游戏库、键盘 / XInput 多手柄、waveOut 音频、全屏、即时存档 / 电池存档、启动时 GitHub 更新检查）
- 占位骨架：**iOS**（`apps/ios`，SwiftUI + C ABI 桥接示例）、**Linux**（`apps/linux`，仅占位说明）

> 当前版本：v0.1.0（FFI API v1，核心注册表含 FC=1、PS=2、PSP=3、街机=4，其中仅 PSP 为“即将支持”的注册条目）

---

## 1. 仓库结构

```
CoreMemoEmulator/
├── Cargo.toml                     # Rust workspace（统一依赖与 release 配置）
├── VERSION                        # 纯文本版本号，供 GitHub 更新检查回退使用
├── crates/
│   ├── corememo-core/             # 统一核心抽象：Core trait、按键位（含 COIN）、错误类型、核心注册表 CORES、存档读写器
│   ├── corememo-fc/               # FC（NES）核心：6502 CPU、2C02 PPU、APU、Mapper 0/1/2/3/4/5/7/25/119/140、Nes 主机
│   ├── corememo-ps/               # PS1（PlayStation）核心：MIPS R3000A（COP0）+ GTE（COP2）、GPU（GP0/GP1）、SPU（24 声道 ADPCM）、CD-ROM（ISO9660 / SYSTEM.CNF）、DMA、3 定时器、HLE BIOS
│   ├── corememo-arcade/           # 街机核心（CPS-1）：68000（r68k）、CPS-1 总线 / 视频 / 精灵卷轴渲染、QSound HLE、4 人输入
│   └── corememo-ffi/              # FFI 桥接：C ABI（cm_*）+ JNI（com.corememo.app.emu.NativeCore），产物 libcorememo
│       └── include/corememo.h     # C 头文件（iOS / Linux / 外部 C 前端使用；Windows 前端直接依赖核心 crate）
├── apps/
│   ├── android/                   # Android 前端（Kotlin，Gradle 8.2 / AGP 8.1.2 / JDK 17；mobile / tv 两个 productFlavor）
│   │   └── app/src/
│   │       ├── main/java/com/corememo/app/
│   │       │   ├── emu/           # NativeCore(JNI 声明)、CoreRegistry、EmulatorSession、EmulatorEngine、GamepadMapper
│   │       │   └── ui/            # MainActivity(ROM 库)、EmulatorActivity、VirtualGamepadView、RomStore
│   │       ├── main/res/          # 图标、焦点态 selector（bg_*_focusable）、drawable-xhdpi/tv_banner.png
│   │       └── tv/                # TV 版清单覆盖（LEANBACK_LAUNCHER / banner / 横屏）与资源（is_tv、应用名「核忆模拟器 TV」）
│   ├── windows/                   # Windows 桌面前端（Rust，包 corememo-windows → CoreMemoEmulator.exe，分发名 CoreMemoEmulator-v<版本>-<架构>.exe）
│   │   ├── build.rs               # 生成 VERSIONINFO（版本随 workspace，替换 app.rc 占位符）并以 windres 嵌入
│   │   ├── resources/app.rc       # 图标 + 版本资源（LegalCopyright: NanxiTech）
│   │   └── src/                   # main.rs、app.rs(库/会话/存档/自检)、win32.rs(Win32 界面/关于/免责声明)、audio.rs(waveOut)、gamepad.rs(XInput)
│   ├── linux/                     # Linux 桌面前端占位（corememo-linux，仅打印规划说明）
│   └── ios/                       # iOS 前端占位（SwiftUI 骨架 + CoreMemoEmulator-Bridging-Header.h + project.yml）
├── scripts/
│   ├── build-windows.sh           # 构建 Windows 前端 → CoreMemoEmulator.exe + CoreMemoEmulator-v<版本>-<架构>.exe（target/release 与项目根）
│   ├── build-android.sh           # 交叉编译 Rust 核心为各 ABI 的 libcorememo.so 并拷贝到 jniLibs
│   ├── gen_demo_rom.py            # 生成 FC 冒烟测试 ROM（彩色砖块 + 可移动精灵 + 方波音）
│   ├── gen_demo_psx.py            # 生成 PS 冒烟测试 PS-X EXE / ISO（banner、GP0/GP1 绘制、ADPCM 音、手柄移动精灵）
│   └── gen_tv_banner.py           # 生成 Android TV 横幅（应用图标 + 点阵字，纯标准库 PNG 编码）
├── docs/
│   └── architecture.md            # 架构与接口说明（核心抽象 / FFI / JNI / 线程与渲染管线）
├── DISCLAIMER.md                  # 免责声明（仅供学习研究，不含 ROM / BIOS）
└── LICENSE                        # Apache-2.0
```

命名规范：

| 类别 | 规范 | 示例 |
| --- | --- | --- |
| Rust crate | `corememo-<模块>`，目录 `crates/corememo-<模块>` | `corememo-core`、`corememo-fc`、`corememo-ffi` |
| 原生库 | 统一产物名 `corememo` | `libcorememo.so` / `libcorememo.a` |
| C ABI | 前缀 `cm_*`，类型 `Cm*`，常量 `CM_*` | `cm_session_create`、`CmCoreInfo` |
| Android 包 | `com.corememo.app`，模拟器桥接类 `com.corememo.app.emu.NativeCore` | `Java_com_corememo_app_emu_NativeCore_*` |
| 前端目录 / crate | `apps/<平台>`，Rust 桌面前端包名 `corememo-<平台>` | `apps/windows`（`corememo-windows` → 分发名 `CoreMemoEmulator-v0.1.0-x86_64.exe`，cargo 原始名 `CoreMemoEmulator.exe`）、`apps/linux`（`corememo-linux`）、`apps/ios`、`apps/android` |
| 用户数据目录 | Windows：`文档\CoreMemoEmulator\{roms,states,saves}`；Android：应用私有 `files/{roms,states,saves}` | `%USERPROFILE%\Documents\CoreMemoEmulator` |
| 外部依赖边界 | 核心 crate 不依赖 FFI / 平台代码；FFI 只依赖 `corememo-core` 的 `Core` trait | 后续 `corememo-psp` 同构接入 |
| 存档文件 | `<romKey>.slot<N>.state`（即时存档）、`<romKey>.sram`（电池存档） | `demo.slot1.state` |

---

## 2. 架构总览

```
┌───────────────────────────── 前端（每个平台一份，薄壳） ───────────────────────────────┐
│  Android (Kotlin)        Windows (Rust + Win32)        iOS (Swift，占位)   Linux (占位)      │
│  JNI: NativeCore         直接依赖核心 Rust crate        C ABI: corememo.h   C ABI / 核心 crate│
│  （外部 C 前端经 C ABI: corememo.h → crates/corememo-ffi）                               │
└───────────────┬──────────────────────────────┬────────────────────────────────────────────┘
                ▼（Android / 外部 C 前端）       ▼（Windows / 后续桌面端）
   crates/corememo-ffi (libcorememo)     直接依赖核心 crate
   统一管理 Session：按键、逐帧运行、
   帧缓冲零拷贝、音频队列、即时存档、SRAM
                ▼                                ▼
                         crates/corememo-core  (Core trait + CORES 注册表)
             ┌──────────────────┼──────────────────┬──────────────────┐
             ▼                  ▼                  ▼                  ▼
     crates/corememo-fc   crates/corememo-ps  crates/corememo-psp  crates/corememo-arcade
     CPU/PPU/APU/Mapper   R3000A/GTE/GPU/SPU  Allegrex/GE/Media   68000/CPS-1 视频/QSound HLE
     （已实现）            （已实现，HLE BIOS） （规划中）            （已实现，恐龙快打）
```

- 所有核心实现 `corememo_core::Core`（`Send`），由 `CORES` 静态注册表描述（ID、名称、可用性、扩展名）。
- 前端从 `CORES` 注册表（经 FFI 或直接依赖）枚举核心，**不硬编码核心列表**（“即将支持”的 PSP 也来自同一注册表）。
- 画面：RGBA8888 帧缓冲（Android 通过 `DirectByteBuffer` 零拷贝到 `Bitmap`；Windows 用 GDI `StretchDIBits` 最近邻整数倍缩放并做 RGBA→BGRA 字节序交换）。
- 声音：交错立体声 `i16`，由核心在 `run_frame` 中产生，前端 `take_audio` 取走；采样率由核心 `audio_rate()` 提供（FC / 街机 48 kHz，PS 44.1 kHz），前端音频设备按该采样率打开。
- 输入：统一的 `u32` 按键位掩码（A/B/X/Y/SELECT/START/方向/L1/R1/L2/R2/L3/R3/GUIDE/COIN），每个玩家一个（`buttons[0..4]` 对应 P1–P4）；街机支持最多 4 人同时游玩，每玩家的 `COIN` 分别映射 COIN1–COIN4（5 键 / 虚拟手柄投币键 / 菜单投币 / 手柄摇杆按下）；PS 已复用该掩码（A/B/X/Y 对应 ✕/○/□/△，肩键与摇杆按下对应 L1/R1/L2/R2/L3/R3），PSP 可直接复用。

详见 [docs/architecture.md](docs/architecture.md)。

---

## 3. 核心能力

### 3.1 FC（corememo-fc）

| 模块 | 说明 |
| --- | --- |
| CPU | 6502（2A03，禁用十进制），全部 151 条官方指令 + 常见非官方指令；精确到指令的周期计数（跨页 / 分支惩罚）；NMI/IRQ/BRK/RTI；`JMP ($xxFF)` 页回绕 bug |
| PPU | 2C02 dot 级时序（341×262，3 PPU dot / CPU 周期）；vblank/NMI、sprite 0 hit、8×8 与 8×16 精灵、翻转、优先级、灰度、emphasis、左 8 像素裁剪、奇数帧跳 dot、loopy v/t/fine_x 滚动、名称表镜像（水平/垂直/单屏×2/四屏）、调色板镜像 |
| APU | Pulse×2（envelope/sweep/length）、Triangle、Noise、DMC（取样 + IRQ）、帧计数器 4/5 步模式与 IRQ、非线性混音 + 高通滤波、48 kHz 输出 |
| 卡带 / Mapper | NROM(0)、MMC1(1)、UxROM(2)、CNROM(3)、MMC3(4，含 IRQ)、MMC5(5：PRG/CHR 模式、`$5105` 名称表映射、ExRAM 扩展属性、扫描线 IRQ、乘法器)、AxROM(7)、VRC2/VRC4(25：组合译码、CPU 周期 IRQ)、TQROM(119：CHR ROM/RAM 混合)、Jaleco JF-11/14(140)；iNES 与 NES 2.0 头；trainer 跳过；CHR RAM；CHR 截断时按头大小宽松加载补 0；按 PRG hash 精确匹配的 ROM 兼容性补丁（`cart/patches.rs`）；8KB PRG RAM 电池存档（MMC5 为 64KB）；PAL 明确拒绝（`UnsupportedSystem`） |
| 主机 | `Nes`：2KB RAM、PPU 寄存器镜像、OAM DMA（513/514 周期）、手柄串行读取（$4016 strobe）、NMI 轮询时序（指令最后周期才拉高的 NMI 延迟一条指令响应，避免轮询 `$2002` 被抢先清标志）、即時存档（magic `CMFC`） |

测试：`cargo test --workspace` 共 **114** 个测试（core 3、FC：CPU 16 / APU 7 / Mapper 18 / NES 10、PS 32、街机 15、FFI C ABI 5、Windows 前端 8），全部通过。

### 3.2 PS1（corememo-ps）

| 模块 | 说明 |
| --- | --- |
| CPU | MIPS R3000A（MIPS I 指令集，含 LWL/LWR/SWL/SWR、COP0、COP2/GTE 传送指令）；延迟槽、分支/跳转、异常与中断（I_STAT/I_MASK、`SR` IE/IM2）、`SYSCALL`/`BREAK`；每帧 564,480 周期（60 Hz） |
| COP0 / GTE | COP0（BPC/BDA/JUMP/DCIC/BADVADDR/SR/CAUSE/EPC/PRID=2、`RFE`）；COP2 = GTE（32×32 数据/控制寄存器，RTPS/NCLIP/OP/DPCS/INTPL/MVMVA/NCDS/CDP/NCDT/NCS/NCT/SQR/DCPL/DPCT/AVSZ3/AVSZ4/RTPT/GPF/GPL/NCCT，16 位饱和与 FLAG 寄存器） |
| GPU | 1MB VRAM（1024×512×16bit），GP0（填充矩形 / 多边形 / 线段 / 精灵 / 纹理页与 CLUT / 绘制区域 / 显示区域 / 遮罩 / 清屏 / 图像传输）与 GP1（复位 / 显示区域 / 显示模式 / DMA 方向 / 显示启停）；纹理 4/8/15bit、半透明、抖动、分辨率 256×240 / 320×240 等；输出 RGBA8888 |
| SPU | 24 声道 ADPCM 解码 + ADSR 包络、音量/音高/起始地址/循环、512KB SPU RAM、传输地址/数据端口（0x1A6/0x1A8，2 字节步进）、主音量与混响/静音、44.1 kHz 立体声输出（每帧 735 立体声帧） |
| CD-ROM / 光盘 | 1F801800–1F801803 bank 切换；ISO9660 解析（PVD 扇区 16、根目录、`SYSTEM.CNF` 的 `BOOT = cdrom:\PSX.EXE;1` 自动定位启动可执行文件），支持 `.iso` / `.img` / `.bin` / `.cue`（原始 2352 扇区）；直接载入 PS-X EXE（`.exe` / 带 `PS-X EXE` 头的镜像） |
| 总线 / DMA / 定时器 | 2MB 主 RAM、1KB scratchpad、BIOS ROM 区、KSEG0/KSEG1 映射、内存控制寄存器；DMA 通道 2（GPU，含链表模式）、3（CD-ROM）、4（SPU）、6（OTC）及 DICR 中断；3 个定时器（dotclock / hblank / sysclk，模式与目标中断）；手柄 SIO（`01 42 00 00 00` → `41 5A lo hi`，低有效按钮字） |
| HLE BIOS | 不依赖真实 BIOS 镜像：A0 向量（文件、`putchar`/`puts`/`printf`、字符串 / `mem*` 系列、`setjmp`/`longjmp`、`InitHeap`、`FlushCache`、`exit`）、B0 向量（事件、`InitPAD2`/`StartPAD2`/`StopPAD2`、CARD 初始化、文件/控制台别名）、C0 向量（`ChangeClearRCnt`）；`HookEntryInt` 中断钩子、`SYSCALL` 临界区（SR IE 栈）、异常向量 0x80/0x180（RFE 恢复 / 自动确认）；未映射访问与异常风暴保护 |
| 输入 | 统一按键位映射：A→✕、B→○、X→□、Y→△、方向键、SELECT/START、L1/R1/L2/R2/L3/R3（低有效按钮字）；支持 4 个玩家槽（当前读取 P1） |
| 存档 | 即时存档 magic `CPS1`（CPU/COP0/GTE、RAM/scratch、GPU、SPU、CD-ROM、定时器、DMA、手柄、IRQ 等全部状态，约 3.6 MB） |

### 3.3 街机核心能力（corememo-arcade）

| 模块 | 说明 |
| --- | --- |
| 机架 | CPS-1（Dash）+ QSound：恐龙快打（`dinoxa.zip`，zip 内各芯片 ROM 按 MAME 规则重组：程序 ROM 16 位字交换、图形 ROM 4 片按 64 位字交错、Z80 程序 Kabuki 解密、QSound 采样 ROM 4×512KB 拼接） |
| CPU | 68000（`r68k` / Musashi 移植），12 MHz 主频，每帧约 20 万周期，VBlank 触发 IRQ2；I/O 端口 `0xF1C000`（IN1/IN2：P1/P2/P3）、`0xF1C002`（IN3：P4），低电平有效 |
| 视频 | CPS-1 视频寄存器、滚动层（卷轴 / 固定层）、精灵渲染（缩放 / 翻转 / 优先级 / 调色板），输出 384×224 RGBA8888 |
| 音频 | QSound HLE（16 声道立体声）：Z80 写 `D000/D001` 数据与 `D002` 命令驱动，采样率 24096 Hz → 48 kHz 输出，每帧 800 个立体声帧；`examples/sound_probe.rs` 冒烟验证有非零音频 |
| 输入 | 4 人：每玩家一个掩码，方向 + A/B + X（P3/P4 第三键）+ START；`COIN` 按玩家索引映射 COIN1–COIN4（P1 另兼容 L1/SELECT），前端做约 50 ms 上升沿脉冲（一次点击投一枚币，按住不连投）；EEPROM 默认 0xFF |
| 存档 | 即时存档 magic `CMARCADE`（CPU / 总线 / 视频 / QSound 状态） |

---

## 4. 构建与运行

### 4.1 环境

- Rust（stable，已验证 1.92）与 `cargo`
- 构建 Windows 桌面前端：仅需 Rust 与 MSVC 链接器（`x86_64-pc-windows-msvc` host），无额外 SDK 依赖；GUI 用 Win32 / GDI / WinMM 系统 DLL，手柄用 XInput（Windows 8+ 自带 `xinput1_4.dll`）
- 运行 Android 应用：JDK 17、Android SDK（platform 33、build-tools 30.0.3+ 或 33.0.1、NDK 27）、Gradle 8.2（已带 wrapper）
- Rust Android 目标：`rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android`
- 街机测试 ROM：`Roms/Arcade/dinoxa.zip`（`corememo-arcade` 的示例与冒烟测试默认读取该路径）

### 4.2 Rust 核心测试

```bash
cargo test --workspace
cargo check -p corememo-ffi
```

### 4.3 构建 Windows 桌面版

```bash
# 推荐：构建 release 并生成带版本/架构的分发文件
#   target/release/CoreMemoEmulator.exe                    cargo 原始产物
#   target/release/CoreMemoEmulator-v0.1.0-x86_64.exe      带版本/架构的可分发文件
#   CoreMemoEmulator-v0.1.0-x86_64.exe                     项目根目录副本
bash scripts/build-windows.sh

# 也可直接 cargo 构建（只生成 CoreMemoEmulator.exe，不带版本/架构文件名）
cargo build -p corememo-windows --release

# 无窗口自检：载入 ROM、运行 120 帧、校验渲染 / 音频 / 即时存档往返
./target/release/CoreMemoEmulator.exe --selftest target/demo.nes

# 生成 PS 冒烟测试程序（PS-X EXE 与 ISO，含 banner / 绘制 / ADPCM 音频 / 手柄移动精灵）
python scripts/gen_demo_psx.py target/demo_psx.exe
python scripts/gen_demo_psx.py target/demo_psx.iso
./target/release/CoreMemoEmulator.exe --selftest target/demo_psx.iso

# 启动图形界面（可用 python scripts/gen_demo_rom.py target/demo.nes 生成测试 ROM）
./target/release/CoreMemoEmulator.exe --rom target/demo.nes
```

桌面版功能与快捷键（↑/↓ 选择、Enter 启动、O 打开 ROM 文件、拖入文件导入；游戏中方向键 / WASD、Z/J = A、X/K = B、
Shift = SELECT、Enter = START、5 = 投币（街机，投给当前玩家，菜单「当前玩家」可切换 P1–P4）、F5 存档、F8 读档、F9 重置、F10 静音、F11 全屏、F12 HUD、Esc 返回游戏库；
XInput 手柄最多 4 个分别控制 P1–P4，左 / 右摇杆按下（L3 / R3）投币且按住不连投）详见 [apps/windows/README.md](apps/windows/README.md)。
ROM（`.nes` 等 FC ROM、`.zip` 街机 ROM、`.iso` / `.bin` / `.img` PS 光盘镜像或 `.exe` PS-X EXE）与存档位于 `文档\CoreMemoEmulator\`。exe 内嵌版本资源（版本随 workspace 自动生成），
启动时后台请求 GitHub Releases 检查更新（失败回退 `VERSION`），发现新版本在游戏库显示 toast。菜单「帮助」含快捷键、关于 核忆模拟器、免责声明。

### 4.4 构建 Android

```bash
# 1) 交叉编译原生库到 apps/android/app/src/main/jniLibs/<abi>/libcorememo.so
#    可选环境变量：ANDROID_NDK_HOME、ANDROID_API（默认 21）、ANDROID_ABIS
bash scripts/build-android.sh release

# 2) 构建 APK（Windows 下在 Git Bash / PowerShell 均可，确保 JAVA_HOME 指向 JDK 17）
cd apps/android
./gradlew :app:assembleDebug
# 产物：apps/android/app/build/outputs/apk/debug/app-debug.apk
```

手机 / 平板版与 Android TV 版共用同一套代码，通过 `productFlavors` 区分：

```bash
cd apps/android
./gradlew :app:assembleRelease      # 手机 / 平板版（com.corememo.app）
./gradlew :app:assembleTvRelease    # Android TV 版（com.corememo.app.tv，含 Leanback 入口与横幅）
```

> TV 版：`apps/android/app/src/tv/` 覆盖清单（`LEANBACK_LAUNCHER`、`android:banner`、`android:isGame`、不要求触摸屏、横屏）与资源（应用名「核忆模拟器 TV」、`is_tv=true`）。界面针对遥控器 / 手柄做了焦点导航：主界面方向键切换焦点、OK 启动，游戏行上按 `DEL` / 手柄 Y 删除；游戏中遥控器的方向键 / OK 直接作为游戏输入（也可手柄 / 虚拟手柄），**BACK 或 MENU 键开关顶部菜单**（走菜单「退出」回到游戏库）；TV 设备默认隐藏触屏虚拟手柄，可在菜单「显示手柄 / 隐藏手柄」切换并记忆。TV 版与手机版 `applicationId` 不同，可同时安装。
>
> 横幅图标由 `python scripts/gen_tv_banner.py` 生成（取应用图标 + 点阵字，纯标准库），产物 `res/drawable-xhdpi/tv_banner.png`。

> 分发 / 签名：`./gradlew :app:assembleRelease` / `:app:assembleTvRelease` 产出 `.../outputs/apk/{mobile,tv}/release/app-*-release-unsigned.apk`；用 build-tools 的 `zipalign -f 4` 对齐后以 debug keystore（`apksigner sign --ks ~/.android/debug.keystore --ks-pass pass:android --key-pass pass:android --ks-key-alias androiddebugkey`）签名即可安装，产物如根目录 `CoreMemoEmulator-v0.1.0-release.apk`、`CoreMemoEmulator-v0.1.0-tv-release.apk`；`.idsig` 可删除。

> `apps/android/local.properties` 中的 `sdk.dir` 指向本机 Android SDK；`apps/android/gradle.properties`
> 的 `org.gradle.java.home` 可按本机路径调整（AGP 8.1 需要 JDK 17）。
> `local.properties` 与 `jniLibs/**/*.so` 均为本地产物，不入库。

### 4.5 安装与冒烟验证（Android）

```bash
adb install -r apps/android/app/build/outputs/apk/debug/app-debug.apk
python scripts/gen_demo_rom.py target/demo.nes     # 生成测试 ROM
adb push target/demo.nes /sdcard/Download/demo.nes # 之后在应用内点「导入游戏（ROM）」选择它
python scripts/gen_demo_psx.py target/demo_psx.iso # 生成 PS 测试镜像
adb push target/demo_psx.iso /sdcard/Download/demo_psx.iso
```

真机 / 模拟器上：导入 ROM → 点击列表项进入 → 方向键移动精灵、按住 A 音调升高（验证渲染 / 输入 / 音频）→ 菜单「存档 / 读档 / 重置 / 声音 / 退出」。
PS1 镜像（`.iso` / `.bin` / `.img`）或 `.exe` 同法导入：`demo_psx.iso` 进入后显示彩带 / 三角形 / 纹理精灵，方向键移动精灵、按住 ✕（A）开关方波音，验证 GPU 绘制、手柄 SIO 与 SPU 输出。
街机（`.zip`）同法导入后进入：菜单或虚拟手柄「投币」、键盘 `5`、手柄 L3 / R3 投币；菜单「P1–P4」切换当前玩家，多手柄按设备 ID 各自控制对应玩家。
主界面底部有「关于 核忆模拟器」与「免责声明」入口，游戏内菜单含当前玩家切换与街机投币。

### 4.6 iOS / Linux（占位）

- `apps/ios`：SwiftUI 占位工程 + `CoreMemoEmulator-Bridging-Header.h`（引入 `corememo.h`）+ `EmulatorBridge.swift`（C ABI 的 Swift 封装示例）+ `project.yml`（XcodeGen）。需在 macOS 上按 [apps/ios/README.md](apps/ios/README.md) 构建 `staticlib` 并用 Xcode 打开，尚未在本机编译验证。
- `apps/linux`：`cargo run -p corememo-linux` 仅打印核心注册表与规划说明；平台壳待实现（详见 [apps/linux/README.md](apps/linux/README.md)）。

---

## 5. 新增核心 / 平台的扩展方式

- **新增核心**：新建 `crates/corememo-psp`，实现 `Core` trait 并在 `corememo-core` 的 `CORES` 中把对应条目的 `available` 置为 `true`；在 `corememo-ffi` 的 `Session::create` 与 `apps/windows/src/app.rs` 的 `create_core` 中加入该 ID 的分支（并视需要导出内部状态调试接口）。前端（ROM 匹配、核心列表、扩展名）自动生效。
- **新增前端平台**：Rust 桌面端（如 `apps/windows`、未来 Linux 共享逻辑）可直接依赖 `corememo-core` / 各核心 crate；C / Swift / Kotlin 等外部前端则链接 `libcorememo` 并包含 `crates/corememo-ffi/include/corememo.h`，按「枚举核心 → 创建会话 → 载入 ROM → 循环 run_frame/take_audio/取帧缓冲」接入；所有函数都有 `CM_ERR_*` 错误码，且不会因核心 panic 崩溃。

## 6. 项目信息与许可

- 项目地址：https://github.com/NanxiTech/CoreMemoEmulator
- 作者：NanxiTech
- 许可：Apache License 2.0，见 [LICENSE](LICENSE)。
- Windows exe 内嵌 `VERSIONINFO`（文件版本 / 产品版本随 workspace 版本自动生成）；启动后异步请求 GitHub Releases 检查更新（无 Release 时回退仓库根目录 `VERSION` 文件），发现新版本在游戏库显示 toast。

以上信息同样写入各 crate 的 `Cargo.toml`（`authors` / `repository`），并可在 Windows「帮助 → 关于 核忆模拟器」与 Android 主界面「关于 核忆模拟器」中查看。

## 7. 免责声明

1. 本软件为跨平台开源模拟器，**仅供学习、研究、开发测试及个人备份等合法非商业用途**，不得用于任何侵权、盗版或其它违法活动。
2. 本软件**不包含、不提供、不分发任何游戏 ROM、BIOS 或其它受版权保护的内容**。游戏 ROM 须由用户自行通过合法途径取得（如由本人拥有的正版卡带 / 光盘制作备份，或使用已获授权的免费 / 自制内容）。
3. 本软件与任天堂（Nintendo）、卡普空（Capcom）、索尼（Sony）等游戏厂商及平台**无任何关联、合作或背书**；相关商标、游戏名称与版权归各自权利人所有。
4. 用户须自行确认在其所在国家或地区使用本软件及加载 ROM 的合法性，并自行承担因下载、使用来源不明的 ROM 或违反当地法律法规而产生的一切责任。
5. 本软件按「现状」提供，**不附带任何明示或暗示的担保**（包括但不限于适销性、特定用途适用性及不侵权）；作者不对因使用或无法使用本软件而造成的任何直接或间接损失承担责任。
6. 本软件以 Apache License 2.0 开源；如不同意上述条款，请停止使用并删除本软件。完整声明见 [DISCLAIMER.md](DISCLAIMER.md)。
