package com.lzjin.fullfold.data.remote

import com.lzjin.fullfold.data.CacheState
import com.lzjin.fullfold.data.ClipSummary
import com.lzjin.fullfold.data.GalleryItem
import com.lzjin.fullfold.data.ItemStatus
import com.lzjin.fullfold.data.LibraryScope
import com.lzjin.fullfold.data.MediaType
import com.lzjin.fullfold.data.cache.CatalogRecord
import com.lzjin.fullfold.data.cache.LocalCacheStore
import java.time.Instant
import java.time.ZoneOffset
import java.util.Locale

/**
 * 远端条目资源稳定 URI（唯一真相源）：
 * - `remote-preview://<sha256>`：目录预览（按内容哈希）；
 * - `remote-item://<id>`：无预览条目的占位/离线重建键；
 * - `remote-item-file://<itemId>/<relativePath>`：条目目录 `files/` 下按需读取的文件（如正文配图）。
 */
object RemoteAssetUri {
    const val PREVIEW_PREFIX: String = "remote-preview://"
    const val ITEM_PREFIX: String = "remote-item://"
    const val ITEM_FILE_PREFIX: String = "remote-item-file://"

    fun isRemote(uri: String): Boolean =
        uri.startsWith(PREVIEW_PREFIX) ||
            uri.startsWith(ITEM_PREFIX) ||
            uri.startsWith(ITEM_FILE_PREFIX)

    fun previewSha(uri: String): String? {
        val trimmed = uri.trim()
        if (!trimmed.startsWith(PREVIEW_PREFIX)) return null
        return trimmed.removePrefix(PREVIEW_PREFIX).trim().takeIf { it.isNotEmpty() }
    }

    fun itemId(uri: String): String? {
        val trimmed = uri.trim()
        if (!trimmed.startsWith(ITEM_PREFIX)) return null
        return trimmed.removePrefix(ITEM_PREFIX).trim().takeIf { it.isNotEmpty() }
    }

    /** 生成条目文件 URI：路径逐段百分号编码，itemId 不得含分隔符（由 [isSafeItemId] 约束）。 */
    fun itemFileUri(itemId: String, relativePath: String): String {
        val encodedItem = encodePart(itemId)
        val encodedPath = relativePath.split('/').joinToString("/") { encodePart(it) }
        return "$ITEM_FILE_PREFIX$encodedItem/$encodedPath"
    }

    /** 解析条目文件 URI 为 `(itemId, relativePath)`；格式非法、路径越界或不含 `files/` 返回 null。 */
    fun itemFile(uri: String): Pair<String, String>? {
        val trimmed = uri.trim()
        if (!trimmed.startsWith(ITEM_FILE_PREFIX)) return null
        val rest = trimmed.removePrefix(ITEM_FILE_PREFIX)
        val slash = rest.indexOf('/')
        if (slash <= 0) return null
        val itemId = decodePart(rest.substring(0, slash)) ?: return null
        if (!isSafeItemId(itemId)) return null
        val rawRel = rest.substring(slash + 1)
        if (rawRel.isEmpty()) return null
        val segments = rawRel.split('/').map { decodePart(it) ?: return null }
        val relativePath = segments.joinToString("/")
        if (!isSafeItemRelativePath(relativePath)) return null
        return itemId to relativePath
    }

    /** 条目 id 安全约束：非空、无分隔符/空白/控制字符，避免拼路径越界。 */
    fun isSafeItemId(id: String): Boolean {
        if (id.isEmpty() || id.length > 256) return false
        if (id == "." || id == "..") return false
        return id.none { ch ->
            ch.isWhitespace() || ch.isISOControl() || ch == '/' || ch == '\\' || ch == ':' ||
                ch == '?' || ch == '#'
        }
    }

    /** 条目内相对路径安全约束：必须 `files/` 开头；拒绝空段、`.`/`..`、反斜杠、冒号与控制字符。 */
    fun isSafeItemRelativePath(relativePath: String): Boolean {
        if (relativePath.isEmpty() || relativePath.length > 1024) return false
        if (!relativePath.startsWith("files/")) return false
        if (relativePath.any { it == '\\' || it == ':' || it.isISOControl() }) return false
        return relativePath.split('/').none { it.isEmpty() || it == "." || it == ".." }
    }

    private fun encodePart(part: String): String = buildString {
        for (byte in part.toByteArray(Charsets.UTF_8)) {
            val value = byte.toInt() and 0xFF
            val ch = value.toChar()
            if (value < 0x80 && (ch.isLetterOrDigit() || ch == '-' || ch == '_' || ch == '.' || ch == '~')) {
                append(ch)
            } else {
                append('%')
                append(HEX[value shr 4])
                append(HEX[value and 0x0F])
            }
        }
    }

    private fun decodePart(part: String): String? {
        if ('%' !in part) return part
        val out = java.io.ByteArrayOutputStream(part.length)
        var i = 0
        while (i < part.length) {
            val ch = part[i]
            if (ch == '%') {
                if (i + 2 >= part.length) return null
                val hi = Character.digit(part[i + 1], 16)
                val lo = Character.digit(part[i + 2], 16)
                if (hi < 0 || lo < 0) return null
                out.write((hi shl 4) or lo)
                i += 3
            } else {
                val bytes = ch.toString().toByteArray(Charsets.UTF_8)
                out.write(bytes, 0, bytes.size)
                i += 1
            }
        }
        return out.toString(Charsets.UTF_8.name())
    }

    private const val HEX = "0123456789ABCDEF"
}

/** 领域映射结果：图库条目或剪藏摘要。 */
internal sealed interface RemoteDomainEntry {
    val id: String

    data class Gallery(val item: GalleryItem) : RemoteDomainEntry {
        override val id: String get() = item.id
    }

    data class Clip(val summary: ClipSummary) : RemoteDomainEntry {
        override val id: String get() = summary.id
    }
}

/**
 * M3 远程目录领域映射（纯 Kotlin）：
 *
 * - `kind image|video` → [GalleryItem]；`kind article` → [ClipSummary]；
 * - 状态：`deleted=true` → TRASHED；`inbox` → INBOX；`archived` → ARCHIVED；其余（含 `filed`）→ NORMAL；
 * - `folders` 首个 ID 作为 `folderId`，名称暂以 ID 占位（catalog 只含文件夹 ID）；
 * - `addedAt` / `publishedAt` 由 `addedAtMs` 按 UTC ISO 日期（`yyyy-MM-dd`）格式化，缺失/0 为空串；
 * - 媒体稳定键：有预览用 `remote-preview://<preview.sha256>`，否则 `remote-item://<itemId>`；
 * - L0 [CatalogRecord] 只保留轻量元数据；`kind` 用小写契约值（`image`/`video`/`article`），
 *   与演示库大写 `IMAGE`/`VIDEO`/`CLIP` 自然区分，离线降级时不会混入演示条目。
 */
internal object RemoteCatalogMapper {

    /** 远端 catalog/tree_fallback 的合法小写 kind（与 `item.json`/catalog 契约一致）。 */
    val REMOTE_KINDS: Set<String> = setOf("image", "video", "article")

    private val FOLDER_PALETTE = longArrayOf(
        0xFF2F7CF6,
        0xFF2FA36B,
        0xFFE88A3A,
        0xFF8B6CE8,
        0xFF3E9CA8,
    )

    fun isArticle(kind: String): Boolean = kind.equals("article", ignoreCase = true)

    fun isVideo(kind: String): Boolean = kind.equals("video", ignoreCase = true)

    fun scopeOf(item: RemoteMobileCatalogItem): LibraryScope =
        if (isArticle(item.kind)) LibraryScope.CLIPS else LibraryScope.GALLERY

    fun statusOf(item: RemoteMobileCatalogItem): ItemStatus = when {
        item.deleted -> ItemStatus.TRASHED
        item.status.equals("inbox", ignoreCase = true) -> ItemStatus.INBOX
        item.status.equals("archived", ignoreCase = true) -> ItemStatus.ARCHIVED
        else -> ItemStatus.NORMAL
    }

    fun formatAddedAt(addedAtMs: Long): String {
        if (addedAtMs <= 0L) return ""
        return Instant.ofEpochMilli(addedAtMs).atZone(ZoneOffset.UTC).toLocalDate().toString()
    }

    fun previewUri(item: RemoteMobileCatalogItem): String =
        item.preview?.let { "${RemoteAssetUri.PREVIEW_PREFIX}${it.sha256}" } ?: ""

    fun itemStableUri(item: RemoteMobileCatalogItem): String =
        item.preview?.let { "${RemoteAssetUri.PREVIEW_PREFIX}${it.sha256}" }
            ?: "${RemoteAssetUri.ITEM_PREFIX}${item.id}"

    fun previewFormat(item: RemoteMobileCatalogItem): String =
        item.preview?.format?.lowercase(Locale.ROOT).orEmpty()

    fun folderColor(index: Int): Long = FOLDER_PALETTE[index % FOLDER_PALETTE.size]

    fun mapItem(item: RemoteMobileCatalogItem, stateOf: (String) -> CacheState): RemoteDomainEntry {
        val status = statusOf(item)
        val folderId = item.folders.firstOrNull() ?: ""
        val folderName = folderId
        val cacheState = stateOf(item.id)
        return if (isArticle(item.kind)) {
            RemoteDomainEntry.Clip(
                ClipSummary(
                    id = item.id,
                    title = item.title,
                    source = "",
                    author = "",
                    publishedAt = formatAddedAt(item.addedAtMs),
                    coverAsset = previewUri(item),
                    folderId = folderId,
                    folderName = folderName,
                    summary = "",
                    tags = item.tags,
                    highlightCount = 0,
                    readingMinutes = 0,
                    status = status,
                    cacheState = cacheState,
                ),
            )
        } else {
            RemoteDomainEntry.Gallery(
                GalleryItem(
                    id = item.id,
                    title = item.title,
                    assetPath = itemStableUri(item),
                    width = item.preview?.w?.coerceAtLeast(0) ?: 0,
                    height = item.preview?.h?.coerceAtLeast(0) ?: 0,
                    folderId = folderId,
                    folderName = folderName,
                    tags = item.tags,
                    isFavorite = false,
                    mediaType = if (isVideo(item.kind)) MediaType.VIDEO else MediaType.IMAGE,
                    durationSeconds = null,
                    format = previewFormat(item),
                    source = "",
                    addedAt = formatAddedAt(item.addedAtMs),
                    fileSizeBytes = item.bytes.coerceAtLeast(0L),
                    description = "",
                    status = status,
                    cacheState = cacheState,
                ),
            )
        }
    }

    fun toCatalogRecord(item: RemoteMobileCatalogItem): CatalogRecord {
        val folderId = item.folders.firstOrNull() ?: ""
        return CatalogRecord(
            itemId = item.id,
            title = item.title,
            scope = scopeOf(item),
            kind = item.kind.lowercase(Locale.ROOT),
            folderId = folderId,
            folderName = folderId,
            tags = item.tags,
            source = "",
            author = "",
            publishedAt = formatAddedAt(item.addedAtMs),
            mediaBytes = item.bytes.coerceAtLeast(0L),
            status = statusOf(item),
        )
    }

    /** 从 L0 轻量记录重建条目（冷启动离线降级）；不含预览尺寸/格式等详情，[format] 由 L2 元信息补齐。 */
    fun fromCatalogRecord(
        record: CatalogRecord,
        format: String,
        cacheState: CacheState,
    ): RemoteDomainEntry? {
        if (record.kind !in REMOTE_KINDS) return null
        return if (record.kind == "article") {
            RemoteDomainEntry.Clip(
                ClipSummary(
                    id = record.itemId,
                    title = record.title,
                    source = record.source,
                    author = record.author,
                    publishedAt = record.publishedAt,
                    coverAsset = "",
                    folderId = record.folderId,
                    folderName = record.folderName,
                    summary = "",
                    tags = record.tags,
                    highlightCount = 0,
                    readingMinutes = 0,
                    status = record.status,
                    cacheState = cacheState,
                ),
            )
        } else {
            RemoteDomainEntry.Gallery(
                GalleryItem(
                    id = record.itemId,
                    title = record.title,
                    assetPath = "${RemoteAssetUri.ITEM_PREFIX}${record.itemId}",
                    width = 0,
                    height = 0,
                    folderId = record.folderId,
                    folderName = record.folderName,
                    tags = record.tags,
                    isFavorite = false,
                    mediaType = if (record.kind == "video") MediaType.VIDEO else MediaType.IMAGE,
                    durationSeconds = null,
                    format = format.lowercase(Locale.ROOT),
                    source = record.source,
                    addedAt = record.publishedAt,
                    fileSizeBytes = record.mediaBytes,
                    description = "",
                    status = record.status,
                    cacheState = cacheState,
                ),
            )
        }
    }

    /**
     * 由目录快照确定性推导 catalog 世代：相同库/模式/条目状态与预览哈希得同一世代，
     * 目录变化（增删、状态/预览变更）才推进世代，使旧世代 L2 条目推导为 STALE。
     */
    fun generationFor(
        libraryId: String,
        mode: String,
        items: List<RemoteMobileCatalogItem>,
    ): Long {
        val material = buildString {
            append(libraryId).append('|').append(mode).append('|').append(items.size)
            items.forEach { item ->
                append('|').append(item.id)
                    .append(':').append(item.updatedAtMs)
                    .append(':').append(item.status)
                    .append(':').append(if (item.deleted) 'd' else 'a')
                    .append(':').append(item.preview?.sha256.orEmpty())
            }
        }
        val hex = LocalCacheStore.sha256Hex(material.toByteArray(Charsets.UTF_8)).take(12)
        return hex.toLong(16).coerceAtLeast(1L)
    }
}
