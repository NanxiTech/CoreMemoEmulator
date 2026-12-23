package com.corememo.app.emu

/** 核心描述（来自 Rust 侧 `CORES` 注册表）。 */
data class CoreInfo(
    val id: Int,
    val shortName: String,
    val available: Boolean,
    val name: String,
    val extensions: List<String>,
    val description: String,
) {
    /** 从 `nativeCoreInfoText` 的一行文本解析。 */
    companion object {
        fun parse(line: String): CoreInfo? {
            val cols = line.split('\t')
            if (cols.size < 6) return null
            val id = cols[0].toIntOrNull() ?: return null
            return CoreInfo(
                id = id,
                shortName = cols[1],
                available = cols[2] == "1",
                name = cols[3],
                extensions = cols[4].split(',').filter { it.isNotBlank() },
                description = cols[5],
            )
        }
    }
}

/** 核心注册表访问入口（数据源为 Rust 的 `CORES`，前端不硬编码核心列表）。 */
object CoreRegistry {
    val all: List<CoreInfo> by lazy {
        val list = ArrayList<CoreInfo>()
        val count = NativeCore.nativeCoreCount()
        for (i in 0 until count) {
            NativeCore.nativeCoreInfoText(i)?.let { CoreInfo.parse(it) }?.let { list.add(it) }
        }
        list
    }

    fun byId(id: Int): CoreInfo? = all.firstOrNull { it.id == id }

    /** 按 ROM 文件名扩展名匹配核心（优先返回已实现的）。 */
    fun forFileName(fileName: String): CoreInfo? {
        val ext = fileName.substringAfterLast('.', "").lowercase()
        if (ext.isEmpty()) return null
        val matches = all.filter { info -> info.extensions.any { it == ext } }
        return matches.firstOrNull { it.available } ?: matches.firstOrNull()
    }

    val available: List<CoreInfo> get() = all.filter { it.available }
    val upcoming: List<CoreInfo> get() = all.filter { !it.available }
}
