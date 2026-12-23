import Foundation

/// CoreMemoEmulator C ABI（`corememo.h`）的 Swift 薄封装。
///
/// 占位骨架：接口按 `crates/corememo-ffi/include/corememo.h` 与 `corememo-ffi/src/lib.rs` 编写，
/// 尚未在 Xcode 中编译验证。正式实现时把会话的创建 / 运行 / 渲染 / 音频消费拆到模拟线程或
/// `CADisplayLink` 回调中（一个 `CmSession` 只能在同一线程内使用）。
final class EmulatorBridge {
    private var session: OpaquePointer?

    // MARK: - 核心注册表

    static var apiVersion: Int32 { cm_api_version() }
    static var coreCount: Int32 { cm_core_count() }

    struct CoreSummary {
        let id: Int32
        let shortName: String
        let name: String
        let description: String
        let available: Bool
        let extensions: [String]
    }

    static func coreSummary(at index: Int32) -> CoreSummary? {
        guard let info = cm_core_info(index)?.pointee else { return nil }
        let exts = (0..<Int(info.extension_count)).compactMap { i -> String? in
            guard let list = info.extensions else { return nil }
            return string(list[i])
        }
        return CoreSummary(
            id: info.id,
            shortName: string(info.short_name),
            name: string(info.name),
            description: string(info.description),
            available: info.available != 0,
            extensions: exts
        )
    }

    private static func string(_ s: CmStr) -> String {
        guard let ptr = s.ptr, s.len > 0 else { return "" }
        let bytes = UnsafeBufferPointer(
            start: UnsafeRawPointer(ptr).assumingMemoryBound(to: UInt8.self),
            count: Int(s.len)
        )
        return String(decoding: bytes, as: UTF8.self)
    }

    // MARK: - 会话

    init?(coreID: Int32) {
        guard let handle = cm_session_create(coreID) else { return nil }
        session = handle
    }

    deinit {
        if let s = session { cm_session_destroy(s) }
    }

    func loadROM(_ data: Data) -> Int32 {
        guard let s = session else { return CM_ERR_INVALID_ARG }
        return data.withUnsafeBytes { raw in
            cm_load_rom(s, raw.bindMemory(to: UInt8.self).baseAddress, data.count)
        }
    }

    func reset() {
        guard let s = session else { return }
        cm_reset(s)
    }

    func runFrame(buttons: UInt32) -> Int32 {
        guard let s = session else { return CM_ERR_INVALID_ARG }
        var pad = buttons
        return cm_run_frame(s, &pad, 1)
    }

    var frameWidth: Int32 { session.map { cm_frame_width($0) } ?? 0 }
    var frameHeight: Int32 { session.map { cm_frame_height($0) } ?? 0 }
    var audioRate: Int32 { session.map { cm_audio_rate($0) } ?? 0 }

    /// 帧缓冲指针（RGBA8888，宽 × 高 个 uint32），生命周期与会话一致。
    func framebuffer() -> UnsafeBufferPointer<UInt32>? {
        guard let s = session, let ptr = cm_framebuffer(s) else { return nil }
        return UnsafeBufferPointer(start: ptr, count: Int(frameWidth * frameHeight))
    }

    /// 取出待取音频（交错立体声 Int16），返回实际数量。
    func takeAudio(into buffer: inout [Int16]) -> Int {
        guard let s = session else { return 0 }
        return buffer.withUnsafeMutableBufferPointer { buf in
            Int(cm_take_audio(s, buf.baseAddress, buf.count))
        }
    }

    // MARK: - 存档

    func saveState() -> Data? {
        guard let s = session else { return nil }
        var ptr: UnsafeMutablePointer<UInt8>?
        var len = 0
        guard cm_save_state(s, &ptr, &len) == CM_OK, let p = ptr else { return nil }
        defer { cm_free_buffer(p, len) }
        return Data(bytes: p, count: len)
    }

    func loadState(_ data: Data) -> Int32 {
        guard let s = session else { return CM_ERR_INVALID_ARG }
        return data.withUnsafeBytes { raw in
            cm_load_state(s, raw.bindMemory(to: UInt8.self).baseAddress, data.count)
        }
    }

    func sram() -> Data? {
        guard let s = session else { return nil }
        var len = 0
        guard let ptr = cm_sram(s, &len), len > 0 else { return nil }
        return Data(bytes: ptr, count: len)
    }

    func loadSRAM(_ data: Data) -> Int32 {
        guard let s = session else { return CM_ERR_INVALID_ARG }
        return data.withUnsafeBytes { raw in
            cm_load_sram(s, raw.bindMemory(to: UInt8.self).baseAddress, data.count)
        }
    }
}
