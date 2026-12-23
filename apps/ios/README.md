# CoreMemoEmulator iOS 前端（`apps/ios`，占位）

当前仅为**占位骨架**：包含 SwiftUI 外壳与 C ABI 的 Swift 封装示例，尚未在 Xcode 中编译验证
（占位骨架的开发环境为 Windows，没有 Xcode / iOS SDK）。在 macOS 上可直接基于本目录补齐工程。

```
apps/ios/
├── README.md
├── project.yml                          # XcodeGen 工程描述（占位，可用 xcodegen generate 生成 .xcodeproj）
└── Sources/
    ├── CoreMemoEmulator-Bridging-Header.h  # 引入 crates/corememo-ffi/include/corememo.h
    ├── EmulatorBridge.swift             # 对 cm_* 的 Swift 薄封装：核心注册表 / 会话 / 帧 / 音频 / 存档
    └── CoreMemoEmulatorApp.swift           # SwiftUI 入口与占位页面（展示核心注册表）
```

## 后续接入步骤

1. **编译静态库**（macOS 上执行）：

   ```bash
   rustup target add aarch64-apple-ios aarch64-apple-ios-sim
   # 规划脚本：scripts/build-ios.sh 会分别构建并合并为 CoreMemoEmulator.xcframework
   cargo build -p corememo-ffi --release --target aarch64-apple-ios
   cargo build -p corememo-ffi --release --target aarch64-apple-ios-sim
   ```

   把 `libcorememo.a`（或合并后的 `CoreMemoEmulator.xcframework`）链接进 App target（`EmulatorBridge` 已按
   `cm_*` C ABI 写调用）。`project.yml` 中的 `LIBRARY_SEARCH_PATHS` 与 `OTHER_LDFLAGS` 为占位值，
   按实际产物路径调整。

2. **生成并打开工程**（macOS + XcodeGen）：

   ```bash
   cd apps/ios
   xcodegen generate
   open CoreMemoEmulator.xcodeproj
   ```

   `Sources/CoreMemoEmulator-Bridging-Header.h` 已通过相对路径引入 `crates/corememo-ffi/include/corememo.h`。

3. **替换渲染 / 音频 / 手柄为原生实现**：

   | 模块 | 方案 |
   | --- | --- |
   | 画面 | `CADisplayLink` 驱动，每帧 `cm_run_frame` → `cm_framebuffer`（RGBA8888）上传 `MTLTexture` 或 `CGImage`（`CGDataProvider` 注意 `byteOrderDefault` 的通道顺序，可直接用 `byteOrder32Big` + premultipliedLast 调整） |
   | 音频 | `AVAudioEngine` / `AVAudioSourceNode`，48 kHz 立体声 Int16 → Float32 转换；或 `AudioUnit` 直接输出 PCM16 |
   | 手柄 | `GCController`（`extendedGamepad` 十字键 / 摇杆 / 按钮、`microGamepad`），映射到统一按键位（见 `corememo_core::button` / `corememo.h`） |
   | 虚拟手柄 | SwiftUI / UIKit 叠加层，多点触控与 Android `VirtualGamepadView` 对应 |
   | 存档 | `Documents/CoreMemoEmulator/{roms,states,saves}`（与 Android 应用私有目录语义一致）；`cm_save_state` / `cm_load_state` / `cm_sram` / `cm_load_sram` |

4. **已预留的 FFI 能力**（见 [crates/corememo-ffi/include/corememo.h](../../crates/corememo-ffi/include/corememo.h)）：
   核心注册表枚举、会话创建 / 销毁、`cm_load_rom`、`cm_run_frame`、零拷贝帧缓冲指针、`cm_take_audio`、
   即时存档、SRAM、`cm_debug_read`；所有函数由 `catch_unwind` 守卫并通过 `CM_ERR_*` 返回错误。

> 占位说明：`EmulatorBridge.swift` / `CoreMemoEmulatorApp.swift` 是**未经编译验证的骨架代码**，用于确定类边界与调用方式；
> 在 macOS 上首次构建时可能需要小幅调整 Swift 与 C 指针类型（如 `UnsafePointer` 可选性、`CmStr` 长度类型）。
