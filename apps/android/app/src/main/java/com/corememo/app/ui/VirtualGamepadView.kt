package com.corememo.app.ui

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.util.SparseArray
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import com.corememo.app.emu.NativeCore
import kotlin.math.hypot
import kotlin.math.min

/**
 * 触屏虚拟手柄：左侧十字键 + 右侧 A/B 键 + 底部中间 SELECT/START + 街机投币键。
 *
 * 支持多点触控（可同时按方向键和 A/B）。每个触点按下时归属一个控件，
 * 抬起时释放，最终合成一个与原生层一致的按键位掩码，通过 [onMaskChanged] 上报。
 */
class VirtualGamepadView @JvmOverloads constructor(context: Context, attrs: android.util.AttributeSet? = null) : View(context, attrs) {

    var onMaskChanged: ((Int) -> Unit)? = null

    /** 整体不透明度（0.2 ~ 1.0），由设置项控制。 */
    var alphaScale: Float = 0.6f
        set(value) {
            field = value.coerceIn(0.15f, 1f)
            invalidate()
        }

    private val density = resources.displayMetrics.density
    private val strokeWidth = 1.5f * density

    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = this@VirtualGamepadView.strokeWidth
    }
    private val textPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textAlign = Paint.Align.CENTER
        typeface = android.graphics.Typeface.DEFAULT_BOLD
    }

    // 布局（像素），在 onSizeChanged 中计算
    private var dpadCx = 0f
    private var dpadCy = 0f
    private var dpadR = 0f
    private var aCx = 0f
    private var aCy = 0f
    private var bCx = 0f
    private var bCy = 0f
    private var btnR = 0f
    private var selectRect = RectF()
    private var startRect = RectF()
    private var coinCx = 0f
    private var coinCy = 0f
    private var coinR = 0f

    // 触点跟踪
    private val pointerControl = SparseArray<Int>()
    private val pointerX = SparseArray<Float>()
    private val pointerY = SparseArray<Float>()
    private var dpadMask = 0
    private var mask = 0

    private val ctrlDpad = 1
    private val ctrlA = 2
    private val ctrlB = 3
    private val ctrlSelect = 4
    private val ctrlStart = 5
    private val ctrlCoin = 6

    init {
        isClickable = true
        isFocusable = false
        // 手柄区域不拦截系统的侧滑返回边缘太激进：默认即可
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        val base = min(w, h).toFloat()
        val margin = 26f * density

        dpadR = base * 0.20f
        dpadCx = margin + dpadR + 12f * density
        dpadCy = h - margin - dpadR - 12f * density

        btnR = base * 0.078f
        val right = w - margin - btnR - 8f * density
        val bottom = h - margin - btnR - 8f * density
        bCx = right - btnR * 0.9f
        bCy = bottom
        aCx = bCx + btnR * 2.05f
        aCy = bCy - btnR * 1.55f

        val pillW = base * 0.13f
        val pillH = base * 0.052f
        val gap = base * 0.025f
        val cy = h - margin - pillH / 2f
        selectRect.set(w / 2f - gap / 2f - pillW, cy - pillH / 2f, w / 2f - gap / 2f, cy + pillH / 2f)
        startRect.set(w / 2f + gap / 2f, cy - pillH / 2f, w / 2f + gap / 2f + pillW, cy + pillH / 2f)

        // 投币键：左下角、十字键上方，触手可及且不与右侧面键冲突
        coinR = base * 0.062f
        coinCx = margin + coinR + 6f * density
        coinCy = dpadCy - dpadR - coinR - 14f * density

        textPaint.textSize = btnR * 0.95f
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                val idx = event.actionIndex
                val x = event.getX(idx)
                val y = event.getY(idx)
                val ctrl = hitTest(x, y)
                if (ctrl == 0) return false
                if (ctrl == ctrlDpad || ctrl == ctrlA || ctrl == ctrlB || ctrl == ctrlCoin) {
                    performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY)
                }
                val id = event.getPointerId(idx)
                pointerControl.put(id, ctrl)
                pointerX.put(id, x)
                pointerY.put(id, y)
                recomputeMask()
                invalidate()
                if (parent != null) parent.requestDisallowInterceptTouchEvent(true)
                return true
            }

            MotionEvent.ACTION_MOVE -> {
                val n = event.pointerCount
                for (i in 0 until n) {
                    val id = event.getPointerId(i)
                    val ctrl = pointerControl.get(id, 0)
                    if (ctrl == 0) continue
                    pointerX.put(id, event.getX(i))
                    pointerY.put(id, event.getY(i))
                }
                recomputeMask()
                invalidate()
                return true
            }

            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_CANCEL -> {
                val idx = event.actionIndex
                val id = event.getPointerId(idx)
                if (pointerControl.get(id, 0) == 0) return false
                pointerControl.remove(id)
                pointerX.remove(id)
                pointerY.remove(id)
                recomputeMask()
                invalidate()
                return true
            }
        }
        return super.onTouchEvent(event)
    }

    /** 触摸点落在哪个控件上；不在任何控件上返回 0。 */
    private fun hitTest(x: Float, y: Float): Int {
        val dpadHit = dpadR * 1.18f
        if (hypot((x - dpadCx).toDouble(), (y - dpadCy).toDouble()) <= dpadHit) return ctrlDpad
        val btnHit = btnR * 1.22f
        if (hypot((x - aCx).toDouble(), (y - aCy).toDouble()) <= btnHit) return ctrlA
        if (hypot((x - bCx).toDouble(), (y - bCy).toDouble()) <= btnHit) return ctrlB
        if (selectRect.left - 8 * density <= x && x <= selectRect.right + 8 * density &&
            selectRect.top - 10 * density <= y && y <= selectRect.bottom + 10 * density
        ) return ctrlSelect
        if (startRect.left - 8 * density <= x && x <= startRect.right + 8 * density &&
            startRect.top - 10 * density <= y && y <= startRect.bottom + 10 * density
        ) return ctrlStart
        if (hypot((x - coinCx).toDouble(), (y - coinCy).toDouble()) <= coinR * 1.28f) return ctrlCoin
        return 0
    }

    /** 根据当前所有触点重新计算按键掩码，变化时通知监听者。 */
    private fun recomputeMask() {
        var newDpad = 0
        var others = 0
        for (i in 0 until pointerControl.size()) {
            val id = pointerControl.keyAt(i)
            when (pointerControl.valueAt(i)) {
                ctrlDpad -> newDpad = newDpad or dpadMaskAt(pointerX.get(id), pointerY.get(id))
                ctrlA -> others = others or NativeCore.BTN_A
                ctrlB -> others = others or NativeCore.BTN_B
                ctrlSelect -> others = others or NativeCore.BTN_SELECT
                ctrlStart -> others = others or NativeCore.BTN_START
                ctrlCoin -> others = others or NativeCore.BTN_COIN
            }
        }
        dpadMask = newDpad
        val newMask = others or newDpad
        if (newMask != mask) {
            mask = newMask
            onMaskChanged?.invoke(mask)
        }
    }

    private fun dpadMaskAt(x: Float, y: Float): Int {
        val dx = x - dpadCx
        val dy = y - dpadCy
        val dead = dpadR * 0.20f
        var m = 0
        if (dx > dead) m = m or NativeCore.BTN_RIGHT
        if (dx < -dead) m = m or NativeCore.BTN_LEFT
        if (dy > dead) m = m or NativeCore.BTN_DOWN
        if (dy < -dead) m = m or NativeCore.BTN_UP
        return m
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val a = (255 * alphaScale).toInt().coerceIn(0, 255)
        val baseColor = Color.argb((a * 0.55f).toInt(), 20, 24, 34)
        val edgeColor = Color.argb((a * 0.85f).toInt(), 200, 215, 240)
        val pressedColor = Color.argb((a * 0.95f).toInt(), 79, 141, 253)
        val pressedAccent = Color.argb(a, 255, 183, 77)
        val textColor = Color.argb(a, 242, 245, 250)
        val textPressed = Color.argb(a, 16, 19, 26)

        // ---------------- 十字键 ----------------
        fillPaint.color = baseColor
        canvas.drawCircle(dpadCx, dpadCy, dpadR, fillPaint)

        val armW = dpadR * 0.24f
        val upPressed = dpadMask and NativeCore.BTN_UP != 0
        val downPressed = dpadMask and NativeCore.BTN_DOWN != 0
        val leftPressed = dpadMask and NativeCore.BTN_LEFT != 0
        val rightPressed = dpadMask and NativeCore.BTN_RIGHT != 0

        fillPaint.color = if (upPressed) pressedColor else Color.argb((a * 0.5f).toInt(), 70, 82, 104)
        drawRoundRect(canvas, dpadCx - armW, dpadCy - dpadR, dpadCx + armW, dpadCy + armW, armW * 0.6f)
        fillPaint.color = if (downPressed) pressedColor else Color.argb((a * 0.5f).toInt(), 70, 82, 104)
        drawRoundRect(canvas, dpadCx - armW, dpadCy - armW, dpadCx + armW, dpadCy + dpadR, armW * 0.6f)
        fillPaint.color = if (leftPressed) pressedColor else Color.argb((a * 0.5f).toInt(), 70, 82, 104)
        drawRoundRect(canvas, dpadCx - dpadR, dpadCy - armW, dpadCx + armW, dpadCy + armW, armW * 0.6f)
        fillPaint.color = if (rightPressed) pressedColor else Color.argb((a * 0.5f).toInt(), 70, 82, 104)
        drawRoundRect(canvas, dpadCx - armW, dpadCy - armW, dpadCx + dpadR, dpadCy + armW, armW * 0.6f)

        // 方向小三角
        fillPaint.color = Color.argb((a * 0.9f).toInt(), 200, 215, 240)
        val tri = dpadR * 0.13f
        drawTriangle(canvas, dpadCx, dpadCy - dpadR * 0.62f, tri, 0)
        drawTriangle(canvas, dpadCx, dpadCy + dpadR * 0.62f, tri, 2)
        drawTriangle(canvas, dpadCx - dpadR * 0.62f, dpadCy, tri, 3)
        drawTriangle(canvas, dpadCx + dpadR * 0.62f, dpadCy, tri, 1)

        // ---------------- A / B ----------------
        val aPressed = mask and NativeCore.BTN_A != 0
        val bPressed = mask and NativeCore.BTN_B != 0

        fillPaint.color = if (bPressed) pressedColor else baseColor
        canvas.drawCircle(bCx, bCy, btnR, fillPaint)
        strokePaint.color = edgeColor
        canvas.drawCircle(bCx, bCy, btnR, strokePaint)
        textPaint.color = if (bPressed) textPressed else textColor
        drawCenteredText(canvas, "B", bCx, bCy)

        fillPaint.color = if (aPressed) pressedAccent else baseColor
        canvas.drawCircle(aCx, aCy, btnR, fillPaint)
        canvas.drawCircle(aCx, aCy, btnR, strokePaint)
        textPaint.color = if (aPressed) textPressed else textColor
        drawCenteredText(canvas, "A", aCx, aCy)

        // ---------------- 投币 ----------------
        val coinPressed = mask and NativeCore.BTN_COIN != 0
        fillPaint.color = if (coinPressed) pressedAccent else baseColor
        canvas.drawCircle(coinCx, coinCy, coinR, fillPaint)
        strokePaint.color = edgeColor
        canvas.drawCircle(coinCx, coinCy, coinR, strokePaint)
        textPaint.color = if (coinPressed) textPressed else textColor
        val oldCoinSize = textPaint.textSize
        textPaint.textSize = coinR * 0.86f
        drawCenteredText(canvas, "投币", coinCx, coinCy)
        textPaint.textSize = oldCoinSize

        // ---------------- SELECT / START ----------------
        val selPressed = mask and NativeCore.BTN_SELECT != 0
        val startPressed = mask and NativeCore.BTN_START != 0
        val pillRadius = selectRect.height() / 2f
        fillPaint.color = if (selPressed) pressedColor else baseColor
        canvas.drawRoundRect(selectRect, pillRadius, pillRadius, fillPaint)
        canvas.drawRoundRect(selectRect, pillRadius, pillRadius, strokePaint)
        fillPaint.color = if (startPressed) pressedColor else baseColor
        canvas.drawRoundRect(startRect, pillRadius, pillRadius, fillPaint)
        canvas.drawRoundRect(startRect, pillRadius, pillRadius, strokePaint)

        val oldSize = textPaint.textSize
        textPaint.textSize = selectRect.height() * 0.62f
        textPaint.color = if (selPressed) textPressed else textColor
        drawCenteredText(canvas, "SELECT", selectRect.centerX(), selectRect.centerY())
        textPaint.color = if (startPressed) textPressed else textColor
        drawCenteredText(canvas, "START", startRect.centerX(), startRect.centerY())
        textPaint.textSize = oldSize
    }

    private fun drawRoundRect(canvas: Canvas, l: Float, t: Float, r: Float, b: Float, radius: Float) {
        canvas.drawRoundRect(l, t, r, b, radius, radius, fillPaint)
    }

    private fun drawCenteredText(canvas: Canvas, text: String, cx: Float, cy: Float) {
        val fm = textPaint.fontMetrics
        val baseline = cy - (fm.ascent + fm.descent) / 2f
        canvas.drawText(text, cx, baseline, textPaint)
    }

    /** dir: 0=上 1=右 2=下 3=左 */
    private fun drawTriangle(canvas: Canvas, cx: Float, cy: Float, size: Float, dir: Int) {
        val path = android.graphics.Path()
        when (dir) {
            0 -> {
                path.moveTo(cx, cy - size)
                path.lineTo(cx - size, cy + size)
                path.lineTo(cx + size, cy + size)
            }
            1 -> {
                path.moveTo(cx + size, cy)
                path.lineTo(cx - size, cy - size)
                path.lineTo(cx - size, cy + size)
            }
            2 -> {
                path.moveTo(cx, cy + size)
                path.lineTo(cx - size, cy - size)
                path.lineTo(cx + size, cy - size)
            }
            else -> {
                path.moveTo(cx - size, cy)
                path.lineTo(cx + size, cy - size)
                path.lineTo(cx + size, cy + size)
            }
        }
        path.close()
        canvas.drawPath(path, fillPaint)
    }
}
