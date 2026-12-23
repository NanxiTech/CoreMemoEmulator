package com.corememo.app.ui

import android.app.Activity
import android.app.AlertDialog
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.drawable.GradientDrawable
import android.os.Bundle
import android.os.SystemClock
import android.util.TypedValue
import android.view.Gravity
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.WindowManager
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import com.corememo.app.R
import com.corememo.app.emu.EmulatorEngine
import com.corememo.app.emu.EmulatorSession
import com.corememo.app.emu.FrameSink
import com.corememo.app.emu.GamepadMapper
import com.corememo.app.emu.NativeCore
import java.io.File
import java.nio.ByteBuffer
import java.util.Locale
import kotlin.math.min

/**
 * 模拟器运行界面：
 *  * [SurfaceView] 上由引擎线程逐帧绘制核心帧缓冲（RGBA8888 → Bitmap → Canvas，等比缩放、最近邻采样）
 *  * [VirtualGamepadView] 提供触屏虚拟手柄，并与物理手柄 / 键盘映射合并后写入原生核心
 *  * 顶部菜单提供即时存档（3 档）、读档、重置、声音开关与退出；退出 / 切后台时自动写回 SRAM
 */
class EmulatorActivity : Activity(), SurfaceHolder.Callback {

    companion object {
        const val EXTRA_ROM_PATH = "rom_path"
        const val EXTRA_ROM_NAME = "rom_name"
        const val EXTRA_ROM_KEY = "rom_key"
        const val EXTRA_CORE_ID = "core_id"

        private const val PREFS = "corememo"
        private const val PREF_GAMEPAD_ALPHA = "gamepad_alpha"
        private const val PREF_SHOW_GAMEPAD = "show_gamepad"
        private const val PREF_SHOW_FPS = "show_fps"
    }

    private lateinit var store: RomStore
    private lateinit var surfaceView: SurfaceView
    private lateinit var holder: SurfaceHolder
    private lateinit var gamepad: VirtualGamepadView
    private lateinit var hudView: TextView
    private lateinit var statusView: TextView
    private lateinit var topBar: LinearLayout
    private lateinit var handleView: TextView
    private var audioButton: TextView? = null

    private var session: EmulatorSession? = null
    private var engine: EmulatorEngine? = null
    private var bitmap: Bitmap? = null

    private var romKey: String = "rom"
    private var coreId: Int = 1

    @Volatile
    private var surfaceReady = false
    private var romLoaded = false

    // 当前控制玩家（0–3 → P1–P4）：虚拟手柄、键盘、菜单投币作用于该玩家
    @Volatile
    private var activePlayer = 0
    private val isArcade get() = coreId == 4
    // 物理设备 → 玩家：每个手柄独立输入，互不干扰（键盘 / 未知设备归 activePlayer）
    private val devicePlayers = HashMap<Int, Int>()
    private var nextDevicePlayer = 0
    // 每个玩家的物理按键 / 轴掩码（键盘只作用于 activePlayer）
    private val keyMasks = IntArray(4)
    private val axisMasks = IntArray(4)
    private var virtualMask = 0

    private val blitPaint = Paint().apply {
        isFilterBitmap = false
        isAntiAlias = false
        isDither = false
    }
    private val dstRect = RectF()
    private var hudLastUpdate = 0L
    private val hideMenuRunnable = Runnable {
        // 焦点仍在菜单按钮上（遥控器 / 手柄正在导航）时不自动隐藏
        if (!topBar.hasFocus()) topBar.visibility = View.GONE
    }

    private val frameSink = object : FrameSink {
        override val isReady: Boolean
            get() = surfaceReady && holder.surface.isValid

        override fun onFrame(framebuffer: ByteBuffer?, fps: Float) {
            val fb = framebuffer ?: return
            val bmp = bitmap ?: return
            try {
                // 原生帧缓冲为 RGBA8888，与 Android Bitmap(ARGB_8888) 的内存布局一致（R,G,B,A）
                fb.rewind()
                bmp.copyPixelsFromBuffer(fb)

                val canvas: Canvas = try {
                    holder.lockCanvas()
                } catch (_: Throwable) {
                    null
                } ?: return
                try {
                    canvas.drawColor(Color.BLACK)
                    val cw = canvas.width.toFloat()
                    val ch = canvas.height.toFloat()
                    val bw = bmp.width.toFloat()
                    val bh = bmp.height.toFloat()
                    if (cw > 0f && ch > 0f) {
                        // 保持 256:240 原始宽高比
                        val scale = min(cw / bw, ch / bh)
                        val dw = bw * scale
                        val dh = bh * scale
                        dstRect.set((cw - dw) / 2f, (ch - dh) / 2f, (cw + dw) / 2f, (ch + dh) / 2f)
                        canvas.drawBitmap(bmp, null, dstRect, blitPaint)
                    }
                } finally {
                    try {
                        holder.unlockCanvasAndPost(canvas)
                    } catch (_: Throwable) {
                    }
                }
            } catch (_: Throwable) {
            }

            val now = SystemClock.uptimeMillis()
            if (now - hudLastUpdate >= 500L) {
                hudLastUpdate = now
                runOnUiThread {
                    if (!isFinishing && !isDestroyed) {
                        hudView.text = String.format(Locale.US, "FPS %.0f", fps)
                    }
                }
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)

        val prefs = getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        store = RomStore(this)

        val romPath = intent.getStringExtra(EXTRA_ROM_PATH)
        romKey = intent.getStringExtra(EXTRA_ROM_KEY) ?: "rom"
        coreId = intent.getIntExtra(EXTRA_CORE_ID, 1)
        val romName = intent.getStringExtra(EXTRA_ROM_NAME) ?: romKey
        if (romPath.isNullOrEmpty()) {
            finishWithError("未指定 ROM 文件")
            return
        }

        setContentView(R.layout.activity_emulator)
        surfaceView = findViewById(R.id.screen)
        gamepad = findViewById(R.id.gamepad)
        hudView = findViewById(R.id.hud)
        statusView = findViewById(R.id.status)
        topBar = findViewById(R.id.topBar)
        handleView = findViewById(R.id.menuHandle)
        statusView.text = "正在载入 $romName …"

        hudView.visibility = if (prefs.getBoolean(PREF_SHOW_FPS, true)) View.VISIBLE else View.GONE
        // 触摸屏设备默认显示虚拟手柄；Android TV 通常用遥控器 / 实体手柄，默认隐藏（可在设置里开启）
        val hasTouch = packageManager.hasSystemFeature("android.hardware.touchscreen")
        gamepad.visibility = if (prefs.getBoolean(PREF_SHOW_GAMEPAD, hasTouch)) View.VISIBLE else View.GONE
        gamepad.alphaScale = prefs.getFloat(PREF_GAMEPAD_ALPHA, 0.6f)

        // 创建会话并载入 ROM
        val s = EmulatorSession(coreId)
        if (!s.isValid) {
            finishWithError(NativeCore.errorMessage(NativeCore.ERR_UNSUPPORTED_CORE))
            return
        }
        val romBytes = try {
            File(romPath).readBytes()
        } catch (t: Throwable) {
            s.release()
            finishWithError("读取 ROM 失败：${t.message}")
            return
        }
        val loadResult = s.loadRom(romBytes)
        if (loadResult != NativeCore.OK) {
            s.release()
            finishWithError("载入失败：${NativeCore.errorMessage(loadResult)}")
            return
        }
        if (s.frameWidth <= 0 || s.frameHeight <= 0) {
            s.release()
            finishWithError("核心返回了无效的帧尺寸")
            return
        }

        // 电池存档：存在则写入核心
        val sramFile = store.sramFile(romKey)
        if (sramFile.exists()) {
            try {
                s.loadSram(sramFile.readBytes())
            } catch (_: Throwable) {
            }
        }

        session = s
        bitmap = Bitmap.createBitmap(s.frameWidth, s.frameHeight, Bitmap.Config.ARGB_8888)
        val e = EmulatorEngine(s, frameSink)
        engine = e
        romLoaded = true

        gamepad.onMaskChanged = { mask ->
            virtualMask = mask
            e.setVirtualMask(mask, activePlayer)
        }
        holder = surfaceView.holder
        holder.addCallback(this)

        handleView.setOnClickListener { toggleMenu() }
        if (resources.getBoolean(R.bool.is_tv)) {
            // TV：顶部「≡ 菜单」可获焦，方向键可导航到它并用 OK 打开菜单
            handleView.isFocusable = true
            handleView.isFocusableInTouchMode = true
            handleView.background = getDrawable(R.drawable.bg_menu_button_focusable)
        }
        buildMenuButtons()
    }

    /**
     * 遥控器 / 实体手柄热键：
     *  * MENU 键（遥控器上的菜单键 / 手柄 MODE）：开关顶部菜单
     *  * BACK 键：关闭菜单或弹出退出确认（避免误触直接退出游戏）
     */
    override fun onKeyDown(keyCode: Int, event: KeyEvent?): Boolean {
        val tv = resources.getBoolean(R.bool.is_tv)
        if (keyCode == KeyEvent.KEYCODE_MENU) {
            if ((event?.repeatCount ?: 0) == 0) toggleMenu()
            return true
        }
        if (keyCode == KeyEvent.KEYCODE_BACK) {
            if (tv) {
                // Android TV 遥控器通常没有 MENU 键：BACK 用于开关顶部菜单（退出游戏走菜单「退出」）
                if ((event?.repeatCount ?: 0) == 0) toggleMenu()
            } else if (topBar.visibility == View.VISIBLE) {
                closeMenu()
            } else {
                confirmExit()
            }
            return true
        }
        return super.onKeyDown(keyCode, event)
    }

    private fun confirmExit() {
        AlertDialog.Builder(this)
            .setTitle("退出游戏")
            .setMessage("确定退出当前游戏并返回游戏库吗？\n未保存的进度将丢失，电池存档会自动写回。")
            .setNegativeButton("继续游戏", null)
            .setPositiveButton("退出") { _, _ -> finish() }
            .show()
    }

    // ---------------------------------------------------------------------
    // 菜单
    // ---------------------------------------------------------------------

    private fun buildMenuButtons() {
        topBar.removeAllViews()
        val core = com.corememo.app.emu.CoreRegistry.byId(coreId)
        if (core != null && core.id == 4) {
            addMenuButton("P${activePlayer + 1}") { showPlayerDialog() }
            addMenuButton("投币") { insertCoin() }
        }
        val tv = resources.getBoolean(R.bool.is_tv)
        addMenuButton("存档") { showSlotDialog(save = true) }
        addMenuButton("读档") { showSlotDialog(save = false) }
        addMenuButton("重置") { resetEmulation() }
        audioButton = addMenuButton(if (engine?.audioEnabled == true) "声音" else "静音") { toggleAudio() }
        addMenuButton(if (gamepad.visibility == View.VISIBLE) "隐藏手柄" else "显示手柄") {
            val show = gamepad.visibility != View.VISIBLE
            gamepad.visibility = if (show) View.VISIBLE else View.GONE
            getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
                .putBoolean(PREF_SHOW_GAMEPAD, show).apply()
            buildMenuButtons()
            if (topBar.visibility == View.VISIBLE) scheduleAutoHide()
        }
        addMenuButton("退出") { finish() }
        if (tv && topBar.visibility == View.VISIBLE) {
            // TV 遥控器 / 实体手柄：重新布好菜单后把焦点落在第一个按钮上，方向键切换、OK 确认
            topBar.getChildAt(0)?.requestFocus()
        }
    }

    private fun addMenuButton(label: String, onClick: () -> Unit): TextView {
        val tv = TextView(this).apply {
            text = label
            setTextColor(Color.parseColor("#F2F5FA"))
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            gravity = Gravity.CENTER
            setPadding(dp(14), dp(8), dp(14), dp(8))
            isClickable = true
            isFocusable = true
            background = getDrawable(R.drawable.bg_menu_button_focusable)
            setOnClickListener {
                onClick()
                if (resources.getBoolean(R.bool.is_tv)) {
                    // TV：执行完动作后收起菜单并交还游戏控制权（再次按菜单键 / BACK 可重新打开）
                    closeMenu()
                } else {
                    scheduleAutoHide()
                }
            }
        }
        topBar.addView(tv, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply {
            marginStart = dp(4)
            marginEnd = dp(4)
        })
        return tv
    }

    private fun toggleMenu() {
        if (topBar.visibility == View.VISIBLE) closeMenu() else openMenu()
    }

    private fun openMenu() {
        topBar.visibility = View.VISIBLE
        // TV 遥控器 / 手柄：打开菜单时把焦点移到第一个按钮，方向键切换、OK 确认（按钮背景自带焦点高亮）
        if (resources.getBoolean(R.bool.is_tv)) {
            topBar.getChildAt(0)?.requestFocus()
        }
        scheduleAutoHide()
    }

    private fun closeMenu() {
        topBar.visibility = View.GONE
        topBar.removeCallbacks(hideMenuRunnable)
        topBar.clearFocus()
    }

    private fun scheduleAutoHide() {
        topBar.removeCallbacks(hideMenuRunnable)
        topBar.postDelayed(hideMenuRunnable, 5000L)
    }

    /** 街机多人：选择目前虚拟手柄 / 键盘 / 投币菜单所控制的玩家（P1–P4）。 */
    private fun showPlayerDialog() {
        val labels = Array(4) { i ->
            if (i == activePlayer) "P${i + 1}（当前）" else "P${i + 1}"
        }
        AlertDialog.Builder(this)
            .setTitle("当前玩家（虚拟手柄 / 键盘 / 投币）")
            .setItems(labels) { _, which ->
                switchPlayer(which)
            }
            .setNegativeButton("取消", null)
            .show()
    }

    private fun switchPlayer(player: Int) {
        val p = player.coerceIn(0, 3)
        val old = activePlayer
        if (old != p) {
            // 旧玩家的物理与虚拟输入清零，避免方向 / 面键滞留
            keyMasks[old] = 0
            axisMasks[old] = 0
            engine?.setPhysicalMask(0, old)
            engine?.setVirtualMask(0, old)
        }
        activePlayer = p
        // 当前虚拟手柄状态（可能仍按着）转交给新玩家
        engine?.setVirtualMask(virtualMask, p)
        Toast.makeText(this, "当前控制 P${p + 1}", Toast.LENGTH_SHORT).show()
        buildMenuButtons()
        if (topBar.visibility == View.VISIBLE) scheduleAutoHide()
    }

    /** 街机投币：由引擎把当前玩家的 COIN 位保持约 50ms 后自动松开，一次点击只投一枚币。 */
    private fun insertCoin() {
        val e = engine ?: return
        val p = activePlayer
        e.triggerCoin(p)
        Toast.makeText(this, "P${p + 1} 已投币", Toast.LENGTH_SHORT).show()
    }

    private fun toggleAudio() {
        val e = engine ?: return
        e.audioEnabled = !e.audioEnabled
        audioButton?.text = if (e.audioEnabled) "声音" else "静音"
        Toast.makeText(this, if (e.audioEnabled) "已开启声音" else "已静音", Toast.LENGTH_SHORT).show()
    }

    private fun resetEmulation() {
        val e = engine ?: return
        val s = session ?: return
        e.callOnThread { s.reset() }
        Toast.makeText(this, "已重置", Toast.LENGTH_SHORT).show()
    }

    private fun showSlotDialog(save: Boolean) {
        val labels = Array(RomStore.STATE_SLOTS) { i ->
            val slot = i + 1
            val file = store.stateFile(romKey, slot)
            val suffix = if (file.exists()) "（已有存档）" else "（空）"
            "存档位 $slot $suffix"
        }
        AlertDialog.Builder(this)
            .setTitle(if (save) "保存即时存档" else "读取即时存档")
            .setItems(labels) { _, which ->
                if (save) saveState(which + 1) else loadState(which + 1)
            }
            .setNegativeButton("取消", null)
            .show()
    }

    private fun saveState(slot: Int) {
        val e = engine ?: return
        val s = session ?: return
        val file = store.stateFile(romKey, slot)
        var ok = false
        val done = e.callOnThread {
            val data = s.saveState()
            if (data != null && data.isNotEmpty()) {
                ok = try {
                    file.writeBytes(data)
                    true
                } catch (_: Throwable) {
                    false
                }
            }
        }
        val message = when {
            !done -> "模拟器未在运行，保存失败"
            ok -> "已保存到存档位 $slot（${file.length() / 1024} KB）"
            else -> "保存失败"
        }
        Toast.makeText(this, message, Toast.LENGTH_SHORT).show()
    }

    private fun loadState(slot: Int) {
        val e = engine ?: return
        val s = session ?: return
        val file = store.stateFile(romKey, slot)
        if (!file.exists()) {
            Toast.makeText(this, "存档位 $slot 为空", Toast.LENGTH_SHORT).show()
            return
        }
        val data = try {
            file.readBytes()
        } catch (_: Throwable) {
            Toast.makeText(this, "读取存档文件失败", Toast.LENGTH_SHORT).show()
            return
        }
        var result = NativeCore.ERR_PANIC
        val done = e.callOnThread { result = s.loadState(data) }
        val message = when {
            !done -> "模拟器未在运行，读取失败"
            result == NativeCore.OK -> "已读取存档位 $slot"
            else -> "读档失败：${NativeCore.errorMessage(result)}"
        }
        Toast.makeText(this, message, Toast.LENGTH_SHORT).show()
    }

    // ---------------------------------------------------------------------
    // 生命周期与 Surface
    // ---------------------------------------------------------------------

    override fun surfaceCreated(holder: SurfaceHolder) {
        surfaceReady = true
        statusView.visibility = View.GONE
        if (romLoaded) engine?.start()
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        surfaceReady = false
        stopEngineAndSaveSram()
    }

    override fun onResume() {
        super.onResume()
        if (romLoaded && surfaceReady) engine?.start()
    }

    override fun onPause() {
        super.onPause()
        stopEngineAndSaveSram()
    }

    override fun onDestroy() {
        super.onDestroy()
        engine?.stop()
        saveSram()
        session?.release()
        bitmap?.recycle()
        bitmap = null
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) hideSystemBars()
    }

    private fun hideSystemBars() {
        @Suppress("DEPRECATION")
        window.decorView.systemUiVisibility = (
            View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                or View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                or View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                or View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                or View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                or View.SYSTEM_UI_FLAG_FULLSCREEN
            )
    }

    /** 停止引擎线程后立即写回 SRAM（引擎停止后当前线程独占原生会话）。 */
    private fun stopEngineAndSaveSram() {
        engine?.stop()
        saveSram()
    }

    private fun saveSram() {
        val s = session ?: return
        if (s.handle == 0L) return
        val data = try {
            s.sram()
        } catch (_: Throwable) {
            null
        } ?: return
        try {
            store.sramFile(romKey).writeBytes(data)
        } catch (_: Throwable) {
        }
    }

    private fun finishWithError(message: String) {
        Toast.makeText(this, message, Toast.LENGTH_LONG).show()
        finish()
    }

    // ---------------------------------------------------------------------
    // 物理手柄 / 键盘
    // ---------------------------------------------------------------------

    /** 设备来源：带 SOURCE_JOYSTICK / GAMEPAD / DPAD 的输入视为手柄，否则视为键盘（作用于当前玩家）。 */
    private fun isGamepadSource(source: Int): Boolean =
        (source and InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK ||
            (source and InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD ||
            (source and InputDevice.SOURCE_DPAD) == InputDevice.SOURCE_DPAD

    /** 外部设备 ID 到玩家槽位的稳定分配：每个手柄一个玩家，键盘归当前玩家。 */
    private fun playerForDevice(deviceId: Int, gamepad: Boolean): Int {
        if (!gamepad) return activePlayer
        devicePlayers[deviceId]?.let { return it }
        // 选一个未被其他在用设备占用的玩家槽位；占满后从 P1 起回绕
        val used = devicePlayers.values.toSet()
        val slot = (0 until 4).firstOrNull { it !in used } ?: (nextDevicePlayer++ and 3)
        devicePlayers[deviceId] = slot
        return slot
    }

    private fun pushPhysicalMask(player: Int) {
        engine?.setPhysicalMask(keyMasks[player] or axisMasks[player], player)
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        val mask = GamepadMapper.maskForKeyCode(event.keyCode)
        // 手柄 MODE 键（GUIDE）始终开关菜单，即使焦点在菜单按钮上
        if (mask == NativeCore.BTN_GUIDE) {
            if (event.action == KeyEvent.ACTION_DOWN && event.repeatCount == 0) toggleMenu()
            return true
        }
        // 遥控器 / 实体手柄焦点在顶部菜单按钮上时：方向键 / OK 交给系统做焦点导航与点击，不走游戏输入
        if (topBar.hasFocus()) return super.dispatchKeyEvent(event)
        if (mask == 0) return super.dispatchKeyEvent(event)
        val gamepad = isGamepadSource(event.source)
        val player = playerForDevice(event.deviceId, gamepad)
        when (event.action) {
            KeyEvent.ACTION_DOWN -> keyMasks[player] = keyMasks[player] or mask
            KeyEvent.ACTION_UP -> keyMasks[player] = keyMasks[player] and mask.inv()
            else -> return super.dispatchKeyEvent(event)
        }
        // 手柄上的投币键（如 L3 映射 COIN）按上升沿转成脉冲，避免按住连续投币
        if (mask and NativeCore.BTN_COIN != 0) {
            if (event.action == KeyEvent.ACTION_DOWN && event.repeatCount == 0) {
                engine?.triggerCoin(player)
            }
            keyMasks[player] = keyMasks[player] and NativeCore.BTN_COIN.inv()
        }
        pushPhysicalMask(player)
        return true
    }

    override fun dispatchGenericMotionEvent(event: MotionEvent): Boolean {
        val source = event.source
        val fromJoystick = isGamepadSource(source)
        val action = event.actionMasked
        if (fromJoystick && (action == MotionEvent.ACTION_MOVE || action == MotionEvent.ACTION_HOVER_MOVE)) {
            val player = playerForDevice(event.deviceId, true)
            axisMasks[player] = GamepadMapper.maskForMotion(event)
            // 摇杆也可作投币触发（例如按下 L3 由摇杆轴上报的场合）
            if (axisMasks[player] and NativeCore.BTN_COIN != 0) {
                engine?.triggerCoin(player)
                axisMasks[player] = axisMasks[player] and NativeCore.BTN_COIN.inv()
            }
            pushPhysicalMask(player)
            return true
        }
        return super.dispatchGenericMotionEvent(event)
    }


    private fun dp(v: Int): Int = (v * resources.displayMetrics.density).toInt().coerceAtLeast(if (v > 0) 1 else 0)
}
