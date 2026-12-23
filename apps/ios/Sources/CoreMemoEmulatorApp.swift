import SwiftUI

/// CoreMemoEmulator iOS 前端（占位骨架）。
///
/// 当前只展示 C ABI 接口版本与核心注册表，用于验证 `libcorememo.a` 链接与 bridging header；
/// 正式实现时替换为：ROM 库（文件导入 / 列表）→ 模拟器界面（Metal / CADisplayLink 渲染、
/// AVAudioEngine 音频、GCController + 虚拟手柄）。
@main
struct CoreMemoEmulatorApp: App {
    var body: some Scene {
        WindowGroup {
            ContentView()
        }
    }
}

struct ContentView: View {
    private var cores: [EmulatorBridge.CoreSummary] {
        guard EmulatorBridge.coreCount > 0 else { return [] }
        return (0..<EmulatorBridge.coreCount).compactMap { EmulatorBridge.coreSummary(at: $0) }
    }

    var body: some View {
        NavigationView {
            List {
                Section("模拟器核心") {
                    ForEach(cores.indices, id: \.self) { i in
                        let core = cores[i]
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Text(core.name).font(.headline)
                                Spacer()
                                Text(core.available ? "可用" : "即将支持")
                                    .font(.caption)
                                    .foregroundColor(core.available ? .green : .secondary)
                            }
                            Text(core.description)
                                .font(.caption)
                                .foregroundColor(.secondary)
                        }
                    }
                }
                Section("说明") {
                    Text("iOS 前端为占位骨架。请先按 apps/ios/README.md 在 macOS 上构建 libcorememo.a 并完成 Xcode 工程配置。")
                        .font(.footnote)
                        .foregroundColor(.secondary)
                }
            }
            .navigationTitle("核忆模拟器")
            .toolbar {
                ToolbarItem(placement: .status) {
                    Text("FFI API v\(EmulatorBridge.apiVersion)")
                        .font(.caption2)
                        .foregroundColor(.secondary)
                }
            }
        }
    }
}
