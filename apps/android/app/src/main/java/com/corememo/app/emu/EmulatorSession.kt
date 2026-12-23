package com.corememo.app.emu

import java.nio.ByteBuffer

/**
 * 一个模拟器会话的 Kotlin 包装：持有原生句柄，负责参数校验与生命周期管理。
 *
 * 线程约束：与原生层一致，所有方法应在同一线程（模拟线程）调用；
 * `release()` 必须在会话线程停止后调用。
 */
class EmulatorSession(val coreId: Int) {
    var handle: Long = NativeCore.nativeCreate(coreId)
        private set

    var frameWidth: Int = 0
        private set
    var frameHeight: Int = 0
        private set
    var audioRate: Int = 0
        private set

    val isValid: Boolean get() = handle != 0L

    /** 载入 ROM；返回 CM 错误码（0 为成功）。 */
    fun loadRom(rom: ByteArray): Int {
        if (handle == 0L) return NativeCore.ERR_INVALID_ARG
        val result = NativeCore.nativeLoadRom(handle, rom)
        if (result == NativeCore.OK) {
            frameWidth = NativeCore.nativeFrameWidth(handle)
            frameHeight = NativeCore.nativeFrameHeight(handle)
            audioRate = NativeCore.nativeAudioRate(handle)
        }
        return result
    }

    fun reset() {
        if (handle != 0L) NativeCore.nativeReset(handle)
    }

    fun setButtons(player: Int, mask: Int) {
        if (handle != 0L) NativeCore.nativeSetButtons(handle, player, mask)
    }

    /** 运行一帧，返回错误码。 */
    fun runFrame(): Int {
        if (handle == 0L) return NativeCore.ERR_INVALID_ARG
        return NativeCore.nativeRunFrame(handle)
    }

    fun framebuffer(): ByteBuffer? = if (handle != 0L) NativeCore.nativeFramebuffer(handle) else null

    fun takeAudio(out: ShortArray): Int = if (handle != 0L) NativeCore.nativeTakeAudio(handle, out) else 0

    fun audioPending(): Int = if (handle != 0L) NativeCore.nativeAudioPending(handle) else 0

    fun saveState(): ByteArray? = if (handle != 0L) NativeCore.nativeSaveState(handle) else null

    fun loadState(data: ByteArray): Int = if (handle != 0L) NativeCore.nativeLoadState(handle, data) else NativeCore.ERR_INVALID_ARG

    fun sram(): ByteArray? = if (handle != 0L) NativeCore.nativeSram(handle) else null

    fun loadSram(data: ByteArray): Int = if (handle != 0L) NativeCore.nativeLoadSram(handle, data) else NativeCore.ERR_INVALID_ARG

    fun release() {
        if (handle != 0L) {
            NativeCore.nativeDestroy(handle)
            handle = 0L
        }
    }
}
