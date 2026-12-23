package com.corememo.app.emu

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioTrack
import android.os.Build
import android.os.Process
import java.nio.ByteBuffer
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.locks.LockSupport

/** 渲染接收端：由引擎线程逐帧回调。 */
interface FrameSink {
    /** 画面表面当前是否可用。 */
    val isReady: Boolean

    /** 一帧完成。`framebuffer` 为 RGBA8888 像素缓冲；`fps` 为近期实测帧率。 */
    fun onFrame(framebuffer: ByteBuffer?, fps: Float)
}

/**
 * 模拟器运行引擎：独占一条线程完成「读按键 → 跑一帧 → 输出音频 → 渲染画面 → 节流」循环。
 *
 * 所有触达原生会话（[EmulatorSession]）的调用都发生在这条线程上，避免跨线程访问核心状态；
 * 界面线程通过原子变量（按键掩码）与命令队列（[callOnThread]）与引擎交互。
 */
class EmulatorEngine(
    private val session: EmulatorSession,
    private val sink: FrameSink,
) {
    @Volatile
    private var running = false

    /** 是否启用声音输出。在引擎线程生效。 */
    @Volatile
    var audioEnabled: Boolean = true

    /** 每个玩家（0–3 对应 P1–P4）独立的虚拟手柄与物理手柄掩码。 */
    private val virtualMasks = Array(4) { AtomicInteger(0) }
    private val physicalMasks = Array(4) { AtomicInteger(0) }
    /** 每个玩家的投币脉冲截止时刻（nanoTime）；在引擎线程按帧读取，避免与触屏掩码竞争。 */
    private val coinPulseUntil = java.util.concurrent.atomic.AtomicLongArray(4)
    private val commands = ConcurrentLinkedQueue<() -> Unit>()

    @Volatile
    private var thread: Thread? = null

    /** 引擎因错误自行退出时记录的错误信息。 */
    @Volatile
    var lastError: String? = null
        private set

    val isRunning: Boolean get() = running

    /** 启动引擎线程（重复调用无副作用）。 */
    @Synchronized
    fun start() {
        if (running) return
        running = true
        lastError = null
        val t = Thread({ loop() }, "corememo-emu")
        thread = t
        t.start()
    }

    /** 停止引擎线程并等待其退出（阻塞至多 1.5 秒，同时执行循环末尾的音频清理）。 */
    @Synchronized
    fun stop() {
        val t = thread ?: return
        running = false
        try {
            t.join(1500)
        } catch (_: InterruptedException) {
        }
        thread = null
    }

    /** 设置指定玩家虚拟手柄（触屏）的按键位掩码；`player` 为 0–3。 */
    fun setVirtualMask(mask: Int, player: Int = 0) {
        if (player in 0..3) virtualMasks[player].set(mask)
        else virtualMasks[0].set(mask)
    }

    /** 设置指定玩家物理手柄 / 键盘的按键位掩码；`player` 为 0–3。 */
    fun setPhysicalMask(mask: Int, player: Int = 0) {
        if (player in 0..3) physicalMasks[player].set(mask)
        else physicalMasks[0].set(mask)
    }

    /**
     * 街机投币：给指定玩家（0–3 → COIN1–COIN4）把 COIN 位保持约 50ms（约 3 帧）后自动松开，
     * 一次点击只投一枚币。任意线程可调用；实际合并发生在引擎线程的下一帧。
     */
    fun triggerCoin(player: Int = 0) {
        val p = player.coerceIn(0, 3)
        val until = System.nanoTime() + 50_000_000L
        coinPulseUntil.getAndUpdate(p) { prev -> if (until > prev) until else prev }
    }

    /**
     * 把一段操作排到引擎线程执行并等待完成（用于重置、存档、读档、写回 SRAM 等）。
     * 引擎未运行时直接返回 false。
     */
    fun callOnThread(timeoutMs: Long = 1500, block: () -> Unit): Boolean {
        if (Thread.currentThread() === thread) {
            block()
            return true
        }
        if (!running) return false
        val latch = CountDownLatch(1)
        commands.add {
            try {
                block()
            } finally {
                latch.countDown()
            }
        }
        return try {
            latch.await(timeoutMs, TimeUnit.MILLISECONDS)
        } catch (_: InterruptedException) {
            false
        }
    }

    private fun loop() {
        Process.setThreadPriority(Process.THREAD_PRIORITY_DISPLAY)
        val rate = if (session.audioRate > 0) session.audioRate else 48_000
        val audioBuf = ShortArray(8192)
        var track: AudioTrack? = null

        var frames = 0
        var fpsWindowStart = System.nanoTime()
        var fps = 0f
        var nextFrame = System.nanoTime()
        val frameNanos = 1_000_000_000L / 60L

        try {
            while (running) {
                while (true) {
                    val cmd = commands.poll() ?: break
                    try {
                        cmd()
                    } catch (_: Throwable) {
                    }
                }

                val nowNanos = System.nanoTime()
                for (p in 0 until 4) {
                    val coin = if (nowNanos < coinPulseUntil.get(p)) NativeCore.BTN_COIN else 0
                    session.setButtons(
                        p,
                        virtualMasks[p].get() or physicalMasks[p].get() or coin,
                    )
                }
                val result = session.runFrame()
                if (result != NativeCore.OK) {
                    lastError = NativeCore.errorMessage(result)
                    break
                }

                // ---- 音频输出（阻塞写入同时承担实时节流）----
                if (audioEnabled) {
                    if (track == null) track = createAudioTrack(rate)
                    val t = track
                    if (t != null) {
                        var pending = session.audioPending()
                        var rounds = 0
                        while (pending > 0 && rounds < 8 && running) {
                            val n = session.takeAudio(audioBuf)
                            if (n <= 0) break
                            var offset = 0
                            while (offset < n && running) {
                                val written = t.write(audioBuf, offset, n - offset)
                                if (written <= 0) break
                                offset += written
                            }
                            pending -= n
                            rounds++
                        }
                    } else {
                        drainAudio(audioBuf)
                    }
                } else {
                    if (track != null) {
                        releaseTrack(track)
                        track = null
                    }
                    drainAudio(audioBuf)
                }

                // ---- 帧率统计 ----
                frames++
                val now = System.nanoTime()
                if (now - fpsWindowStart >= 500_000_000L) {
                    fps = frames * 1_000_000_000.0f / (now - fpsWindowStart).toFloat()
                    frames = 0
                    fpsWindowStart = now
                }

                // ---- 画面 ----
                if (sink.isReady) {
                    try {
                        sink.onFrame(session.framebuffer(), fps)
                    } catch (_: Throwable) {
                    }
                }

                // ---- 节流到约 60 FPS ----
                nextFrame += frameNanos
                val wait = nextFrame - System.nanoTime()
                if (wait > 0) {
                    LockSupport.parkNanos(wait)
                } else if (wait < -3 * frameNanos) {
                    nextFrame = System.nanoTime()
                }
            }
        } finally {
            if (track != null) releaseTrack(track)
            running = false
        }
    }

    private fun drainAudio(buf: ShortArray) {
        var guard = 0
        while (guard < 16 && session.audioPending() > 0) {
            if (session.takeAudio(buf) <= 0) break
            guard++
        }
    }

    private fun releaseTrack(track: AudioTrack) {
        try {
            if (track.playState == AudioTrack.PLAYSTATE_PLAYING) track.pause()
            track.flush()
            track.release()
        } catch (_: Throwable) {
        }
    }

    private fun createAudioTrack(rate: Int): AudioTrack? {
        return try {
            val channelMask = AudioFormat.CHANNEL_OUT_STEREO
            val encoding = AudioFormat.ENCODING_PCM_16BIT
            val minBuf = AudioTrack.getMinBufferSize(rate, channelMask, encoding)
            if (minBuf <= 0) return null
            // 约 200ms 缓冲，避免欠载爆音
            val bufferSize = maxOf(minBuf, rate / 5 * 4)
            val attrs = AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_GAME)
                .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                .build()
            val format = AudioFormat.Builder()
                .setSampleRate(rate)
                .setEncoding(encoding)
                .setChannelMask(channelMask)
                .build()
            val track = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                AudioTrack.Builder()
                    .setAudioAttributes(attrs)
                    .setAudioFormat(format)
                    .setBufferSizeInBytes(bufferSize)
                    .setTransferMode(AudioTrack.MODE_STREAM)
                    .build()
            } else {
                @Suppress("DEPRECATION")
                AudioTrack(attrs, format, bufferSize, AudioTrack.MODE_STREAM, AudioManager.AUDIO_SESSION_ID_GENERATE)
            }
            if (track.state != AudioTrack.STATE_INITIALIZED) {
                track.release()
                return null
            }
            track.play()
            track
        } catch (_: Throwable) {
            null
        }
    }
}
