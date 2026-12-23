package com.corememo.app.emu

import android.view.KeyEvent
import android.view.MotionEvent

/**
 * 物理手柄 / 键盘到统一按键位掩码的映射。
 *
 * 映射规则（与常见 Android 手柄布局一致，兼容 Xbox / PlayStation / 通用蓝牙手柄）：
 *  * 十字键（DPAD 键码或 HAT 轴）以及左摇杆 → 方向键
 *  * A / B / X / Y、L1 / R1、L2 / R2（按键或扳机轴）、L3 / R3、START、SELECT、MODE
 *  * 右摇杆 → 面键（左 X、右 A、上 Y、下 B），方便单手操作
 *  * 键盘：方向键/WASD → 方向；J/Z → A，K/X → B；Enter → START；右 Shift / Backspace → SELECT；5 → 投币
 *  * 投币（街机）：键盘 5，或手柄按下左/右摇杆（L3 / R3）
 */
object GamepadMapper {
    /** 按键码 → 位掩码（未映射返回 0）。 */
    fun maskForKeyCode(keyCode: Int): Int = when (keyCode) {
        KeyEvent.KEYCODE_DPAD_UP, KeyEvent.KEYCODE_W -> NativeCore.BTN_UP
        KeyEvent.KEYCODE_DPAD_DOWN, KeyEvent.KEYCODE_S -> NativeCore.BTN_DOWN
        KeyEvent.KEYCODE_DPAD_LEFT, KeyEvent.KEYCODE_A -> NativeCore.BTN_LEFT
        KeyEvent.KEYCODE_DPAD_RIGHT, KeyEvent.KEYCODE_D -> NativeCore.BTN_RIGHT

        KeyEvent.KEYCODE_BUTTON_A, KeyEvent.KEYCODE_J -> NativeCore.BTN_A
        KeyEvent.KEYCODE_BUTTON_B, KeyEvent.KEYCODE_K -> NativeCore.BTN_B
        KeyEvent.KEYCODE_BUTTON_X -> NativeCore.BTN_X
        KeyEvent.KEYCODE_BUTTON_Y -> NativeCore.BTN_Y

        KeyEvent.KEYCODE_BUTTON_L1 -> NativeCore.BTN_L1
        KeyEvent.KEYCODE_BUTTON_R1 -> NativeCore.BTN_R1
        KeyEvent.KEYCODE_BUTTON_L2 -> NativeCore.BTN_L2
        KeyEvent.KEYCODE_BUTTON_R2 -> NativeCore.BTN_R2
        // L3（左摇杆按下）作为街机投币键；同时保留 L3 位给需要它的核心
        KeyEvent.KEYCODE_BUTTON_THUMBL -> NativeCore.BTN_L3 or NativeCore.BTN_COIN
        KeyEvent.KEYCODE_BUTTON_THUMBR -> NativeCore.BTN_R3 or NativeCore.BTN_COIN

        KeyEvent.KEYCODE_BUTTON_START, KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER -> NativeCore.BTN_START
        KeyEvent.KEYCODE_BUTTON_SELECT, KeyEvent.KEYCODE_SHIFT_RIGHT, KeyEvent.KEYCODE_DEL -> NativeCore.BTN_SELECT
        KeyEvent.KEYCODE_BUTTON_MODE -> NativeCore.BTN_GUIDE
        KeyEvent.KEYCODE_5 -> NativeCore.BTN_COIN
        else -> 0
    }

    /**
     * 从摇杆 / 扳机 / HAT 轴计算当前位掩码。
     * 调用方在 ACTION_MOVE 以及摇杆事件时调用，并把结果作为「轴掩码」覆盖更新。
     */
    fun maskForMotion(event: MotionEvent): Int {
        var mask = 0
        // 左摇杆 → 方向键
        val lx = axisOrZero(event, MotionEvent.AXIS_X)
        val ly = axisOrZero(event, MotionEvent.AXIS_Y)
        mask = mask or axisToDirections(lx, ly, NativeCore.BTN_RIGHT, NativeCore.BTN_LEFT, NativeCore.BTN_DOWN, NativeCore.BTN_UP)
        // 右摇杆 → 面键（X 左 / A 右 / Y 上 / B 下）
        val rx = axisOrZero(event, MotionEvent.AXIS_RX)
        val ry = axisOrZero(event, MotionEvent.AXIS_RY)
        mask = mask or axisToDirections(rx, ry, NativeCore.BTN_A, NativeCore.BTN_X, NativeCore.BTN_B, NativeCore.BTN_Y)
        // 十字键 HAT 轴
        val hx = axisOrZero(event, MotionEvent.AXIS_HAT_X)
        val hy = axisOrZero(event, MotionEvent.AXIS_HAT_Y)
        mask = mask or axisToDirections(hx, hy, NativeCore.BTN_RIGHT, NativeCore.BTN_LEFT, NativeCore.BTN_DOWN, NativeCore.BTN_UP)
        // 摇杆按下在部分设备通过 AXIS_RZ 上报（值 > 0.5 视为按下）→ 投币
        if (axisOrZero(event, MotionEvent.AXIS_RZ) > 0.5f) {
            mask = mask or NativeCore.BTN_COIN
        }
        // 扳机轴（部分手柄 L2/R2 为模拟轴）
        if (axisOrZero(event, MotionEvent.AXIS_LTRIGGER) > 0.5f || axisOrZero(event, MotionEvent.AXIS_GAS) > 0.5f) {
            mask = mask or NativeCore.BTN_L2
        }
        if (axisOrZero(event, MotionEvent.AXIS_RTRIGGER) > 0.5f || axisOrZero(event, MotionEvent.AXIS_BRAKE) > 0.5f) {
            mask = mask or NativeCore.BTN_R2
        }
        return mask
    }

    private fun axisOrZero(event: MotionEvent, axis: Int): Float {
        val idx = event.findPointerIndex(0)
        if (idx < 0) return 0f
        return try {
            if (event.getAxisValue(axis, idx).isNaN()) 0f else event.getAxisValue(axis, idx)
        } catch (_: Throwable) {
            0f
        }
    }

    private fun axisToDirections(
        x: Float, y: Float,
        positiveX: Int, negativeX: Int, positiveY: Int, negativeY: Int,
    ): Int {
        val dead = 0.5f
        var mask = 0
        if (x > dead) mask = mask or positiveX
        if (x < -dead) mask = mask or negativeX
        if (y > dead) mask = mask or positiveY
        if (y < -dead) mask = mask or negativeY
        return mask
    }
}
