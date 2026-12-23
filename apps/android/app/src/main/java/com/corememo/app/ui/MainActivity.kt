package com.corememo.app.ui

import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.text.SpannableString
import android.text.Spanned
import android.text.method.LinkMovementMethod
import android.text.style.URLSpan
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.os.Bundle
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import com.corememo.app.emu.NativeCore
import java.util.Locale

/**
 * 主界面：ROM 库（导入 / 启动 / 删除）。
 * 全部界面由代码构建，仅依赖 framework 控件，不引入 AndroidX。
 */
class MainActivity : Activity() {

    private lateinit var store: RomStore
    private lateinit var romContainer: LinearLayout
    private lateinit var emptyHint: TextView

    private val colorBg = Color.parseColor("#10131A")
    private val colorSurface = Color.parseColor("#1A1F2B")
    private val colorPrimary = Color.parseColor("#4F8DFD")
    private val colorAccent = Color.parseColor("#FFB74D")
    private val colorText = Color.parseColor("#F2F5FA")
    private val colorTextSecondary = Color.parseColor("#9AA6B8")
    private val colorWarn = Color.parseColor("#FFA726")

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = RomStore(this)
        val isTv = resources.getBoolean(com.corememo.app.R.bool.is_tv)
        // Android TV 常有过扫描，左右留出更多安全边距
        val padH = if (isTv) 56 else 20

        val scroll = ScrollView(this).apply { setBackgroundColor(colorBg) }
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(padH), dp(24), dp(padH), dp(28))
        }
        scroll.addView(root, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))

        // ---- 顶部标题 ----
        root.addView(TextView(this).apply {
            text = "核忆模拟器 v${versionName()}"
            setTextColor(colorText)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 32f)
            typeface = Typeface.DEFAULT_BOLD
        })
        root.addView(TextView(this).apply {
            text = getString(com.corememo.app.R.string.app_subtitle)
            setTextColor(colorTextSecondary)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            setPadding(0, dp(4), 0, 0)
        })

        val apiText = try {
            "FFI API v${NativeCore.nativeApiVersion()} · 已注册 ${NativeCore.nativeCoreCount()} 个核心"
        } catch (t: Throwable) {
            "原生库加载失败：${t.message}"
        }
        root.addView(TextView(this).apply {
            text = apiText
            setTextColor(if (apiText.startsWith("FFI")) colorPrimary else colorWarn)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 11f)
            setPadding(0, dp(4), 0, dp(16))
        })

        // ---- 导入按钮 ----
        root.addView(TextView(this).apply {
            text = "＋  ${getString(com.corememo.app.R.string.import_rom)}"
            setTextColor(Color.WHITE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
            typeface = Typeface.DEFAULT_BOLD
            gravity = Gravity.CENTER
            setPadding(0, dp(14), 0, dp(14))
            background = getDrawable(com.corememo.app.R.drawable.bg_primary_focusable)
            isClickable = true
            isFocusable = true
            setOnClickListener { pickRom() }
        })

        // ---- 我的游戏 ----
        root.addView(sectionTitle("我的游戏"))
        emptyHint = TextView(this).apply {
            text = getString(com.corememo.app.R.string.empty_games)
            setTextColor(colorTextSecondary)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            gravity = Gravity.CENTER
            setPadding(0, dp(28), 0, dp(28))
            background = rounded(colorSurface, 14)
        }
        romContainer = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        root.addView(romContainer)

        // ---- 底部说明 ----
        root.addView(TextView(this).apply {
            val tvHint = if (isTv) {
                "\n· Android TV：◆ 遥控器 / 手柄方向键移动焦点，OK / A 确认；游戏中按 MENU 或手柄 MODE 键开关菜单\n" +
                    "· 游戏列表上按 DEL / 手柄 Y 键可删除所选游戏"
            } else ""
            text = "提示：\n· 支持 .nes 等 FC（NES 2.0）ROM，自动匹配 Mapper 0/1/2/3/4/7\n· 支持 PS1 光盘镜像（.iso / .bin / .img，SYSTEM.CNF 引导）与 PS-X EXE 自制程序（HLE BIOS，无需 BIOS 文件）\n· 支持街机 .zip（CPS-1 恐龙快打），最多 4 人：多手柄分别控制 P1–P4，菜单可切换当前玩家\n· 投币：键盘 5 / 虚拟手柄「投币」/ 菜单「投币」/ 手柄按下摇杆（L3 / R3），投给当前玩家\n· 支持蓝牙 / USB 物理手柄（十字键、摇杆、A/B/X/Y、SELECT/START）与触屏虚拟手柄\n· 支持即时存档（3 个存档位）与卡带电池存档自动保存$tvHint"
            setTextColor(colorTextSecondary)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            setLineSpacing(dp(3).toFloat(), 1f)
            setPadding(0, dp(22), 0, 0)
        })

        // ---- 关于 ----
        root.addView(TextView(this).apply {
            text = "关于 核忆模拟器"
            setTextColor(colorTextSecondary)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            gravity = Gravity.CENTER
            setPadding(dp(12), dp(12), dp(12), dp(12))
            background = getDrawable(com.corememo.app.R.drawable.bg_surface_focusable)
            isClickable = true
            isFocusable = true
            setOnClickListener { showAbout() }
        })

        // ---- 免责声明 ----
        root.addView(TextView(this).apply {
            text = "免责声明"
            setTextColor(colorTextSecondary)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            gravity = Gravity.CENTER
            setPadding(dp(12), dp(12), dp(12), dp(12))
            background = getDrawable(com.corememo.app.R.drawable.bg_surface_focusable)
            isClickable = true
            isFocusable = true
            setOnClickListener { showDisclaimer() }
        })

        setContentView(scroll)
        refreshRomList()

        // 遥控器 / 手柄方向键导航：先聚焦「导入游戏」按钮，之后方向键在按钮与列表间移动
        if (isTv) {
            scroll.post {
                if (currentFocus == null) root.getChildAt(3)?.requestFocus()
            }
        }
    }

    override fun onResume() {
        super.onResume()
        refreshRomList()
    }

    // ---------------------------------------------------------------------
    // ROM 列表
    // ---------------------------------------------------------------------

    private fun refreshRomList() {
        romContainer.removeAllViews()
        val entries = store.list()
        if (entries.isEmpty()) {
            emptyHint.visibility = View.VISIBLE
            romContainer.addView(emptyHint)
            return
        }
        emptyHint.visibility = View.GONE
        for (entry in entries) {
            romContainer.addView(buildRomRow(entry), LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { bottomMargin = dp(10) })
        }
    }

    private fun buildRomRow(entry: RomEntry): View {
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(14), dp(12), dp(14), dp(12))
            background = getDrawable(com.corememo.app.R.drawable.bg_surface_focusable)
            isClickable = true
            isFocusable = true
            setOnKeyListener { _, keyCode, event ->
                // TV 遥控器没有长按概念：按 DEL（或手柄 Y）删除所选游戏
                if (event.action == android.view.KeyEvent.ACTION_DOWN &&
                    (keyCode == android.view.KeyEvent.KEYCODE_DEL || keyCode == android.view.KeyEvent.KEYCODE_Y)
                ) {
                    confirmDelete(entry)
                    true
                } else false
            }
        }
        row.addView(TextView(this).apply {
            text = entry.core.shortName
            setTextColor(Color.WHITE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            typeface = Typeface.DEFAULT_BOLD
            gravity = Gravity.CENTER
            setPadding(dp(10), dp(8), dp(10), dp(8))
            background = rounded(colorPrimary, 10)
        })
        val info = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(12), 0, dp(8), 0)
        }
        info.addView(TextView(this).apply {
            text = entry.displayName
            setTextColor(colorText)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
            typeface = Typeface.DEFAULT_BOLD
            maxLines = 1
            ellipsize = android.text.TextUtils.TruncateAt.END
        })
        info.addView(TextView(this).apply {
            text = "${formatSize(entry.sizeBytes)} · ${entry.core.name}"
            setTextColor(colorTextSecondary)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
        })
        row.addView(info, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        row.addView(TextView(this).apply {
            text = "▶"
            setTextColor(colorAccent)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 20f)
            setPadding(dp(6), 0, dp(2), 0)
        })
        row.setOnClickListener { launchEmulator(entry) }
        row.setOnLongClickListener {
            confirmDelete(entry)
            true
        }
        return row
    }

    private fun launchEmulator(entry: RomEntry) {
        startActivity(Intent(this, EmulatorActivity::class.java).apply {
            putExtra(EmulatorActivity.EXTRA_ROM_PATH, entry.file.absolutePath)
            putExtra(EmulatorActivity.EXTRA_ROM_NAME, entry.displayName)
            putExtra(EmulatorActivity.EXTRA_ROM_KEY, entry.key)
            putExtra(EmulatorActivity.EXTRA_CORE_ID, entry.core.id)
        })
    }

    private fun confirmDelete(entry: RomEntry) {
        AlertDialog.Builder(this)
            .setTitle("删除游戏")
            .setMessage("确定删除「${entry.displayName}」吗？\n对应的即时存档与电池存档也会一并删除。")
            .setNegativeButton("取消", null)
            .setPositiveButton("删除") { _, _ ->
                store.delete(entry)
                refreshRomList()
                Toast.makeText(this, "已删除", Toast.LENGTH_SHORT).show()
            }
            .show()
    }

    // ---------------------------------------------------------------------
    // 导入 ROM（SAF）
    // ---------------------------------------------------------------------

    private fun pickRom() {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "*/*"
            putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
        }
        try {
            startActivityForResult(intent, REQ_OPEN_ROM)
        } catch (t: Throwable) {
            Toast.makeText(this, "无法打开文件选择器：${t.message}", Toast.LENGTH_LONG).show()
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != REQ_OPEN_ROM || resultCode != RESULT_OK || data == null) return
        val uris = ArrayList<Uri>()
        val clip = data.clipData
        if (clip != null) {
            for (i in 0 until clip.itemCount) uris.add(clip.getItemAt(i).uri)
        } else {
            data.data?.let { uris.add(it) }
        }
        if (uris.isEmpty()) return

        Thread {
            val messages = ArrayList<String>()
            for (uri in uris) {
                when (val result = store.importFromUri(uri)) {
                    is ImportResult.Success -> messages.add("已导入：${result.entry.displayName}")
                    is ImportResult.Failure -> messages.add(result.message)
                }
            }
            runOnUiThread {
                Toast.makeText(this, messages.joinToString("\n"), Toast.LENGTH_LONG).show()
                refreshRomList()
            }
        }.start()
    }

    private fun versionName(): String = try {
        packageManager.getPackageInfo(packageName, 0).versionName ?: "未知"
    } catch (_: Throwable) {
        "未知"
    }

    private fun showAbout() {
        val version = versionName()
        val url = "https://github.com/NanxiTech/CoreMemoEmulator"
        val plain = "核忆模拟器（CoreMemoEmulator）Android v$version\n\n" +
            "跨平台多主机模拟器：Rust 核心 + 平台原生前端。\n" +
            "当前已支持 FC（NES）、PS1（PlayStation）、街机（CPS-1）。\n\n" +
            "项目地址：$url\n" +
            "作者：NanxiTech\n" +
            "协议：Apache-2.0\n\n" +
            "免责声明：本软件仅供学习、研究、开发测试及个人备份等合法非商业用途，不包含、不提供、不分发任何游戏 ROM / BIOS；相关游戏与商标版权归各自权利人所有。"
        val spannable = SpannableString(plain)
        val start = plain.indexOf(url)
        if (start >= 0) {
            spannable.setSpan(URLSpan(url), start, start + url.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        }
        val dialog = AlertDialog.Builder(this)
            .setTitle("关于 核忆模拟器")
            .setMessage(spannable)
            .setPositiveButton("关闭", null)
            .setNeutralButton("免责声明") { _, _ -> showDisclaimer() }
            .show()
        // 让 URLSpan 可点击（AlertDialog 的 message 默认是 TextView）
        dialog.findViewById<TextView>(android.R.id.message)?.movementMethod = LinkMovementMethod.getInstance()
    }

    private fun showDisclaimer() {
        val text = "1. 本软件为跨平台开源模拟器，仅供学习、研究、开发测试及个人备份等合法非商业用途，不得用于任何侵权、盗版或其它违法活动。\n\n" +
            "2. 本软件不包含、不提供、不分发任何游戏 ROM、BIOS 或其它受版权保护的内容。游戏 ROM 须由用户自行通过合法途径取得，例如由本人拥有的正版卡带 / 光盘制作备份，或使用已获授权的免费 / 自制内容。\n\n" +
            "3. 本软件与任天堂（Nintendo）、卡普空（Capcom）、索尼（Sony）等游戏厂商及平台无任何关联、合作或背书；相关商标、游戏名称与版权归各自权利人所有。\n\n" +
            "4. 用户须自行确认在其所在国家或地区使用本软件及加载 ROM 的合法性，并自行承担因下载、使用来源不明的 ROM 或违反当地法律法规而产生的一切责任。\n\n" +
            "5. 本软件按「现状」提供，不附带任何明示或暗示的担保（包括但不限于适销性、特定用途适用性及不侵权）；作者不对因使用或无法使用本软件而造成的任何直接或间接损失承担责任。\n\n" +
            "6. 本软件以 Apache License 2.0 开源；如不同意上述条款，请停止使用并删除本软件。"
        AlertDialog.Builder(this)
            .setTitle("免责声明")
            .setMessage(text)
            .setPositiveButton("关闭", null)
            .show()
    }

    // ---------------------------------------------------------------------
    // 工具
    // ---------------------------------------------------------------------

    private fun sectionTitle(text: String): TextView = TextView(this).apply {
        this.text = text
        setTextColor(colorText)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 17f)
        typeface = Typeface.DEFAULT_BOLD
        setPadding(0, dp(28), 0, dp(10))
    }

    private fun rounded(color: Int, radiusDp: Int): GradientDrawable = GradientDrawable().apply {
        shape = GradientDrawable.RECTANGLE
        cornerRadius = dp(radiusDp).toFloat()
        setColor(color)
    }

    private fun dp(v: Int): Int = (v * resources.displayMetrics.density).toInt().coerceAtLeast(if (v > 0) 1 else 0)

    private fun formatSize(bytes: Long): String = when {
        bytes >= 1024 * 1024 -> String.format(Locale.US, "%.2f MB", bytes / (1024.0 * 1024.0))
        bytes >= 1024 -> String.format(Locale.US, "%.1f KB", bytes / 1024.0)
        else -> "$bytes B"
    }

    companion object {
        private const val REQ_OPEN_ROM = 1001
    }
}
