package com.corememo.app.emu

/**
 * Rust FFI 层的 Kotlin 门面（JNI）。
 *
 * 对应的 Rust 实现位于 `crates/corememo-ffi/src/lib.rs`（C ABI）与 `jni_bridge.rs`（JNI 桥接），
 * 原生库名 `libcorememo.so`（由 `scripts/build-android.sh` 交叉编译生成）。
 * 新增 native 方法时，必须与 `jni_bridge.rs` 中 `Java_com_corememo_app_emu_NativeCore_*` 函数保持一一对应。
 */
object NativeCore {
    init {
        System.loadLibrary("corememo")
    }

    const val API_VERSION = 1

    // 错误码（与 crates/corememo-ffi/src/lib.rs、include/corememo.h 一致）
    const val OK = 0
    const val ERR_INVALID_ARG = -1
    const val ERR_UNSUPPORTED_CORE = -2
    const val ERR_INVALID_ROM = -3
    const val ERR_UNSUPPORTED_FEATURE = -4
    const val ERR_UNSUPPORTED_SYSTEM = -5
    const val ERR_NO_ROM = -6
    const val ERR_INVALID_STATE = -7
    const val ERR_PANIC = -100

    // 统一按键位（与 crates/corememo-core/src/lib.rs 的 button 模块一致）
    const val BTN_A = 1 shl 0
    const val BTN_B = 1 shl 1
    const val BTN_X = 1 shl 2
    const val BTN_Y = 1 shl 3
    const val BTN_SELECT = 1 shl 4
    const val BTN_START = 1 shl 5
    const val BTN_UP = 1 shl 6
    const val BTN_DOWN = 1 shl 7
    const val BTN_LEFT = 1 shl 8
    const val BTN_RIGHT = 1 shl 9
    const val BTN_L1 = 1 shl 10
    const val BTN_R1 = 1 shl 11
    const val BTN_L2 = 1 shl 12
    const val BTN_R2 = 1 shl 13
    const val BTN_L3 = 1 shl 14
    const val BTN_R3 = 1 shl 15
    const val BTN_GUIDE = 1 shl 16
    const val BTN_COIN = 1 shl 17

    // ---- 核心注册表 ----

    external fun nativeApiVersion(): Int

    external fun nativeCoreCount(): Int

    /** 返回 `id\tshort_name\tavailable\tname\text1,ext2\tdescription`；越界返回 null。 */
    external fun nativeCoreInfoText(index: Int): String?

    // ---- 会话生命周期 ----

    /** 创建会话句柄；核心未实现时返回 0。 */
    external fun nativeCreate(coreId: Int): Long

    external fun nativeDestroy(handle: Long)

    external fun nativeLoadRom(handle: Long, rom: ByteArray): Int

    external fun nativeReset(handle: Long)

    external fun nativeSetButtons(handle: Long, player: Int, mask: Int)

    external fun nativeRunFrame(handle: Long): Int

    external fun nativeFrameWidth(handle: Long): Int

    external fun nativeFrameHeight(handle: Long): Int

    external fun nativeAudioRate(handle: Long): Int

    /** 指向核心帧缓冲的 DirectByteBuffer（RGBA8888，width*height*4 字节，零拷贝）。 */
    external fun nativeFramebuffer(handle: Long): java.nio.ByteBuffer?

    /** 取走音频到 out，返回写入的 short 数量（交错立体声，i16）。 */
    external fun nativeTakeAudio(handle: Long, out: ShortArray): Int

    external fun nativeAudioPending(handle: Long): Int

    external fun nativeSaveState(handle: Long): ByteArray?

    external fun nativeLoadState(handle: Long, data: ByteArray): Int

    external fun nativeSram(handle: Long): ByteArray?

    external fun nativeLoadSram(handle: Long, data: ByteArray): Int

    /** 无副作用读取 CPU 地址空间；成功返回 0..255，失败返回负错误码。 */
    external fun nativeDebugRead(handle: Long, addr: Int): Int

    /** 把原生错误码翻译为可读的中文提示。 */
    fun errorMessage(code: Int): String = when (code) {
        OK -> "成功"
        ERR_INVALID_ARG -> "参数无效"
        ERR_UNSUPPORTED_CORE -> "该主机的核心尚未实现"
        ERR_INVALID_ROM -> "ROM 文件无效或不是受支持的格式"
        ERR_UNSUPPORTED_FEATURE -> "ROM 使用了暂不支持的特性（如未实现的 Mapper）"
        ERR_UNSUPPORTED_SYSTEM -> "暂不支持该主机的视频制式（如 PAL）"
        ERR_NO_ROM -> "尚未载入 ROM"
        ERR_INVALID_STATE -> "存档数据无效或版本不兼容"
        ERR_PANIC -> "核心内部发生异常"
        else -> "未知错误（$code）"
    }
}
