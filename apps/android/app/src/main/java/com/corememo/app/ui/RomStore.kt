package com.corememo.app.ui

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import com.corememo.app.emu.CoreInfo
import com.corememo.app.emu.CoreRegistry
import java.io.File

/** 已导入的 ROM 条目。 */
data class RomEntry(
    val file: File,
    val displayName: String,
    val core: CoreInfo,
    val sizeBytes: Long,
) {
    /** 用作存档文件名前缀的唯一键（已做文件名净化）。 */
    val key: String get() = file.nameWithoutExtension
}

/** 导入结果。 */
sealed class ImportResult {
    data class Success(val entry: RomEntry) : ImportResult()
    data class Failure(val message: String) : ImportResult()
}

/**
 * ROM 库与存档文件管理。
 *
 * 目录布局（应用私有目录，无需存储权限）：
 *  * `files/roms/`   导入的 ROM 副本（保留扩展名，便于按核心注册表识别）
 *  * `files/saves/`  电池存档 `<key>.sram`
 *  * `files/states/` 即时存档 `<key>.slot<1..3>.state`
 */
class RomStore(context: Context) {
    private val appContext = context.applicationContext

    val romDir = File(appContext.filesDir, "roms").apply { mkdirs() }
    val saveDir = File(appContext.filesDir, "saves").apply { mkdirs() }
    val stateDir = File(appContext.filesDir, "states").apply { mkdirs() }

    /** 扫描 ROM 目录，返回可识别的游戏列表（按名称排序）。 */
    fun list(): List<RomEntry> {
        val files = romDir.listFiles() ?: return emptyList()
        return files.asSequence()
            .filter { it.isFile }
            .mapNotNull { file ->
                val core = CoreRegistry.forFileName(file.name) ?: return@mapNotNull null
                if (!core.available) return@mapNotNull null
                RomEntry(file, file.nameWithoutExtension, core, file.length())
            }
            .sortedBy { it.displayName.lowercase() }
            .toList()
    }

    /** 从 SAF Uri 导入 ROM（复制到应用私有目录）。必须在后台线程调用。 */
    fun importFromUri(uri: Uri): ImportResult {
        val resolver = appContext.contentResolver
        var displayName = queryDisplayName(uri) ?: uri.lastPathSegment?.substringAfterLast('/') ?: "rom.bin"
        // 去掉路径分隔符等危险字符
        displayName = displayName.replace(Regex("[\\\\/:*?\"<>|]"), "_").trim()
        if (displayName.isEmpty()) displayName = "rom.bin"

        val core = CoreRegistry.forFileName(displayName)
            ?: return ImportResult.Failure("无法识别的文件类型：$displayName")

        if (!core.available) {
            return ImportResult.Failure("${core.name} 的核心尚未实现，敬请期待（当前仅支持 ${core.shortName} 以外的已实现核心）")
        }

        val target = uniqueTarget(displayName)
        val tmp = File(romDir, target.name + ".part")
        return try {
            resolver.openInputStream(uri)?.use { input ->
                tmp.outputStream().use { output -> input.copyTo(output) }
            } ?: return ImportResult.Failure("无法读取所选文件")
            if (tmp.length() == 0L) {
                tmp.delete()
                return ImportResult.Failure("文件为空")
            }
            if (!tmp.renameTo(target)) {
                tmp.copyTo(target, overwrite = true)
                tmp.delete()
            }
            ImportResult.Success(RomEntry(target, target.nameWithoutExtension, core, target.length()))
        } catch (t: Throwable) {
            tmp.delete()
            ImportResult.Failure("导入失败：${t.message ?: t.javaClass.simpleName}")
        }
    }

    private fun uniqueTarget(name: String): File {
        var candidate = File(romDir, name)
        if (!candidate.exists()) return candidate
        val base = name.substringBeforeLast('.')
        val ext = name.substringAfterLast('.', "")
        var i = 1
        while (candidate.exists()) {
            candidate = File(romDir, if (ext.isEmpty()) "$base ($i)" else "$base ($i).$ext")
            i++
        }
        return candidate
    }

    private fun queryDisplayName(uri: Uri): String? {
        return try {
            appContext.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) {
                    val idx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    if (idx >= 0) c.getString(idx) else null
                } else null
            }
        } catch (_: Throwable) {
            null
        }
    }

    fun delete(entry: RomEntry) {
        entry.file.delete()
        sramFile(entry.key).delete()
        for (slot in 1..STATE_SLOTS) stateFile(entry.key, slot).delete()
    }

    fun sramFile(key: String): File = File(saveDir, "$key.sram")
    fun stateFile(key: String, slot: Int): File = File(stateDir, "$key.slot$slot.state")

    companion object {
        const val STATE_SLOTS = 3
    }
}
