package com.lzjin.fullfold.data.remote

import com.lzjin.fullfold.data.ArticleBlock
import com.lzjin.fullfold.data.CacheState
import com.lzjin.fullfold.data.ClipArticle
import com.lzjin.fullfold.data.ClipFilter
import com.lzjin.fullfold.data.ClipSummary
import com.lzjin.fullfold.data.FilterSelection
import com.lzjin.fullfold.data.GalleryFilter
import com.lzjin.fullfold.data.GalleryItem
import com.lzjin.fullfold.data.ItemStatus
import com.lzjin.fullfold.data.LibraryCounts
import com.lzjin.fullfold.data.LibraryFolder
import com.lzjin.fullfold.data.LibraryIdentity
import com.lzjin.fullfold.data.LibraryKind
import com.lzjin.fullfold.data.LibraryMeta
import com.lzjin.fullfold.data.LibraryRepository
import com.lzjin.fullfold.data.LibraryScope
import com.lzjin.fullfold.data.PagedResult
import com.lzjin.fullfold.data.ScopeFacets
import com.lzjin.fullfold.data.SearchResults
import com.lzjin.fullfold.data.SearchScope
import com.lzjin.fullfold.data.StatusView
import com.lzjin.fullfold.data.TextRun
import com.lzjin.fullfold.data.cache.CacheKeys
import com.lzjin.fullfold.data.cache.CacheLayer
import com.lzjin.fullfold.data.cache.CacheStats
import com.lzjin.fullfold.data.cache.LocalCacheStore
import java.io.File
import java.util.Locale
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import uniffi.fullfold_android_ffi.FfiException

/** 远端只读仓库连接/加载状态。 */
enum class RemoteRepoStatus {
    /** 未连接（无保存的连接）。 */
    DISCONNECTED,

    /** 配对/首次连接/刷新进行中。 */
    CONNECTING,

    /** 已连接并加载 catalog 模式目录。 */
    CONNECTED_CATALOG,

    /** 已连接但服务端回退旧 tree 目录（旧 Worker）。 */
    CONNECTED_TREE_FALLBACK,

    /** 网络/服务失败，正在使用本地 L0/L2 缓存展示。 */
    OFFLINE_CACHE,

    /** 连接或加载失败且无可用缓存。 */
    ERROR,
}

enum class CatalogMode { CATALOG, TREE_FALLBACK }

/** 可展示的错误（`message` 固定中文文案；`detail` 已脱敏，不含 token/配对码）。 */
data class RemoteRepoError(
    val code: String,
    val message: String,
    val detail: String = "",
)

/**
 * 远端仓库状态流。[RemoteLibraryRepository.state] 暴露，供 B2 渲染连接/离线/错误与缓存统计。
 * 任何字段都不包含 `qm_` 令牌。
 *
 * 计数口径：`galleryCount` / `clipCount` 为默认「全部」视图可见条目数（`status.inAll`，
 * 与 `LibraryMeta.*.counts.all`、`pageGallery(默认过滤).total` / `pageClips(默认过滤).total` 一致，
 * 不含归档与回收站）；`itemCount` 为目录条目总数（含归档/回收站），仅用于判断目录是否已加载。
 */
data class RemoteRepoState(
    val status: RemoteRepoStatus = RemoteRepoStatus.DISCONNECTED,
    val busy: Boolean = false,
    val libraryId: String? = null,
    val label: String? = null,
    val itemCount: Int = 0,
    val galleryCount: Int = 0,
    val clipCount: Int = 0,
    val lastSyncMs: Long? = null,
    val catalogMode: CatalogMode? = null,
    val error: RemoteRepoError? = null,
    /** 当前列表是否来自本地缓存（离线降级或启动预热）。 */
    val loadedFromCache: Boolean = false,
    val cacheStats: CacheStats? = null,
) {
    val connected: Boolean
        get() = status == RemoteRepoStatus.CONNECTED_CATALOG ||
            status == RemoteRepoStatus.CONNECTED_TREE_FALLBACK ||
            status == RemoteRepoStatus.OFFLINE_CACHE
}

/**
 * M3 远端只读资料库仓库（`worker_v1` catalog + 预览按需缓存）。
 *
 * - 目录：按 20 条/页拉取全部 `fetchMobileCatalog`；catalog 模式落 L0 轻量记录并推进 catalog 世代；
 *   旧 Worker 自动映射 `tree_fallback` 最小元数据；网络失败回退已有内存条目或 L0 缓存。
 * - 预览：`previewBytes(itemId)` 先命中 L2（`l2/media/<itemId>`），未命中/过期时经
 *   [WorkerRemoteClient.fetchPreview] 校验后写入 [LocalCacheStore]，遵守既有 2 GB/LRU/分层预算。
 * - 正文：`clip(id)` 先命中有效 L1（`l1/meta/<itemId>`，`text/markdown`），未命中时经
 *   [WorkerRemoteClient.fetchItemContent] 读取并校验后写入 L1；条目图片（`remote-item-file://`）按需下载写 L2。
 * - 不自动轮询；[refresh] 由调用方显式触发。所有 FFI/持久化调用走 [ioDispatcher]。
 * - 列表/筛选/搜索/分页语义与 `DemoLibraryRepository` 对齐；无正文/旧 Worker 时回退元数据占位块。
 */
class RemoteLibraryRepository(
    private val workerClient: WorkerRemoteClient,
    private val connectionStore: RemoteConnectionStore,
    private val cacheStore: LocalCacheStore,
    private val previewTempDir: File = defaultPreviewTempDir(),
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
    private val clock: () -> Long = { System.currentTimeMillis() },
) : LibraryRepository {

    private val operationMutex = Mutex()
    private val refreshGeneration = AtomicInteger(0)
    private val fileTempSeq = AtomicLong(0L)

    @Volatile
    private var galleryItems: List<GalleryItem> = emptyList()

    @Volatile
    private var clipSummaries: List<ClipSummary> = emptyList()

    @Volatile
    private var itemMetas: Map<String, RemoteMobileCatalogItem> = emptyMap()

    @Volatile
    private var loadedLibraryId: String? = null

    private val _state = MutableStateFlow(RemoteRepoState(cacheStats = cacheStore.stats()))
    val state: StateFlow<RemoteRepoState> = _state.asStateFlow()

    override val identity: LibraryIdentity
        get() {
            val current = _state.value
            return LibraryIdentity(
                libraryId = current.libraryId.orEmpty(),
                name = current.label?.takeIf { it.isNotBlank() } ?: REMOTE_LIBRARY_NAME,
                kind = LibraryKind.REMOTE_WORKER,
                readOnly = true,
                version = "1",
                commitHash = "",
            )
        }

    init {
        val connection = runCatching { connectionStore.read() }.getOrNull()
        val stats = cacheStore.stats()
        if (connection == null) {
            _state.value = RemoteRepoState(status = RemoteRepoStatus.DISCONNECTED, cacheStats = stats)
        } else {
            val cached = loadFromL0()
            if (cached.isNotEmpty()) {
                applyEntries(cached)
                loadedLibraryId = connection.libraryId
                _state.value = RemoteRepoState(
                    status = RemoteRepoStatus.OFFLINE_CACHE,
                    libraryId = connection.libraryId,
                    label = connection.label,
                    itemCount = galleryItems.size + clipSummaries.size,
                    galleryCount = activeGalleryCount(),
                    clipCount = activeClipCount(),
                    loadedFromCache = true,
                    cacheStats = stats,
                )
            } else {
                _state.value = RemoteRepoState(
                    status = RemoteRepoStatus.DISCONNECTED,
                    libraryId = connection.libraryId,
                    label = connection.label,
                    cacheStats = stats,
                )
            }
        }
    }

    // ---------- 连接管理 ----------

    /**
     * 配对并连接：成功保存连接后立即拉取目录；失败不覆盖旧连接，状态置 ERROR 并返回失败信息。
     * 令牌不进入任何状态字段或错误文案。
     */
    suspend fun connect(baseUrl: String, code: String, label: String? = null): ConnectResult =
        operationMutex.withLock {
            val previousLibraryId = withContext(ioDispatcher) {
                runCatching { connectionStore.read() }.getOrNull()?.libraryId
            }
            _state.update { it.copy(status = RemoteRepoStatus.CONNECTING, busy = true, error = null) }
            when (val result = workerClient.connect(baseUrl, code, label, connectionStore)) {
                is ConnectResult.Failed -> {
                    _state.update {
                        it.copy(
                            status = RemoteRepoStatus.ERROR,
                            busy = false,
                            error = RemoteRepoError(result.failure.code, result.failure.message, result.failure.detail),
                        )
                    }
                    result
                }
                is ConnectResult.Connected -> {
                    // 换库/首次配对后旧 L0 目录与 L2 预览不再可信（键按 itemId），整体清空避免跨库混用；
                    // 重连同库保留缓存可继续复用，不被连接动作驱逐。
                    if (previousLibraryId != result.connection.libraryId) {
                        cacheStore.clearLayer(CacheLayer.L0_CATALOG)
                        cacheStore.clearMetadataAndMedia()
                    }
                    clearItems()
                    loadedLibraryId = null
                    _state.update {
                        it.copy(
                            status = RemoteRepoStatus.CONNECTING,
                            busy = true,
                            error = null,
                            libraryId = result.connection.libraryId,
                            label = result.connection.label,
                            loadedFromCache = false,
                        )
                    }
                    loadLocked(result.connection)
                    result
                }
            }
        }

    /** 断开连接：清理保存的连接与凭据、关闭会话并清空内存目录（本地缓存保留可复建）。 */
    suspend fun disconnect() {
        operationMutex.withLock {
            refreshGeneration.incrementAndGet()
            workerClient.cancel()
            workerClient.close()
            withContext(ioDispatcher) { runCatching { connectionStore.clear() } }
            clearItems()
            loadedLibraryId = null
            itemMetas = emptyMap()
            _state.value = RemoteRepoState(
                status = RemoteRepoStatus.DISCONNECTED,
                cacheStats = cacheStore.stats(),
            )
        }
    }

    /** 协作式取消当前在途加载/预览请求（FFI 返回 Cancelled，由刷新流程按失败降级）。 */
    fun cancel() {
        workerClient.cancel()
    }

    // ---------- LibraryRepository ----------

    override fun observeLibraryMeta(): Flow<LibraryMeta> =
        _state.map { buildMeta(it) }.flowOn(ioDispatcher).distinctUntilChanged()

    override suspend fun pageGallery(
        filter: GalleryFilter,
        offset: Int,
        limit: Int,
    ): PagedResult<GalleryItem> = withContext(ioDispatcher) {
        val filtered = currentGallery().filter { item ->
            matchesGallerySelection(item, filter.selection) &&
                (filter.cacheStates.isEmpty() || item.cacheState in filter.cacheStates)
        }
        paginate(filtered, offset, limit)
    }

    override suspend fun pageClips(
        filter: ClipFilter,
        offset: Int,
        limit: Int,
    ): PagedResult<ClipSummary> = withContext(ioDispatcher) {
        val filtered = currentClips().filter { summary ->
            matchesClipSelection(summary, filter.selection) &&
                (filter.cacheStates.isEmpty() || summary.cacheState in filter.cacheStates)
        }
        paginate(filtered, offset, limit)
    }

    override suspend fun galleryItem(id: String): GalleryItem? = withContext(ioDispatcher) {
        galleryItems.firstOrNull { it.id == id }?.copy(cacheState = cacheStore.stateOf(id))
    }

    /**
     * 剪藏详情：优先命中有效且非 STALE 的 L1 正文（`text/markdown`，离线可读）；未命中时按需调用
     * `fetchItemContent` 读取并校验 `content.md` 后写 L1（预算拒绝仍返回内存结果）。
     * 旧 Worker/`tree_fallback`、网络或校验失败时保持原有元数据占位块（不伪造正文）。
     */
    override suspend fun clip(id: String): ClipArticle? {
        val summary = clipSummaries.firstOrNull { it.id == id } ?: return null
        val blocks = loadClipBlocks(summary.id, summary.title) ?: placeholderClipBlocks()
        return ClipArticle(
            id = summary.id,
            title = summary.title,
            source = summary.source,
            author = summary.author,
            publishedAt = summary.publishedAt,
            coverAsset = summary.coverAsset,
            folderId = summary.folderId,
            folderName = summary.folderName,
            summary = summary.summary,
            tags = summary.tags,
            readingMinutes = summary.readingMinutes,
            blocks = blocks,
            annotations = emptyList(),
            status = summary.status,
            cacheState = cacheStore.stateOf(summary.id),
        )
    }

    private suspend fun loadClipBlocks(itemId: String, title: String): List<ArticleBlock>? =
        withContext(ioDispatcher) {
            val key = CacheKeys.l1Metadata(itemId)
            cachedValidBytes(CacheLayer.L1_METADATA, key)?.let { bytes ->
                return@withContext RemoteMarkdownParser.parse(itemId, title, String(bytes, Charsets.UTF_8))
            }
            if (_state.value.catalogMode == CatalogMode.TREE_FALLBACK) return@withContext null
            try {
                val content = workerClient.fetchItemContent(itemId)
                val bytes = content.contentMd.toByteArray(Charsets.UTF_8)
                val expectedSha = content.contentSha256.lowercase(Locale.ROOT)
                if (content.itemId != itemId ||
                    !CONTENT_SHA256_RE.matches(expectedSha) ||
                    content.contentBytes != bytes.size.toLong() ||
                    LocalCacheStore.sha256Hex(bytes).lowercase(Locale.ROOT) != expectedSha
                ) {
                    throw RemoteReadException(RemoteReadError.Protocol("item content verification failed"))
                }
                val written = cacheStore.put(
                    layer = CacheLayer.L1_METADATA,
                    key = key,
                    itemId = itemId,
                    bytes = bytes,
                    contentType = CONTENT_MARKDOWN_MIME,
                    generation = cacheStore.generation,
                )
                if (written) refreshCacheStats()
                RemoteMarkdownParser.parse(itemId, title, content.contentMd)
            } catch (e: CancellationException) {
                throw e
            } catch (_: Throwable) {
                null
            }
        }

    private fun placeholderClipBlocks(): List<ArticleBlock> =
        listOf(ArticleBlock.Paragraph(listOf(TextRun(CLIP_BODY_NOT_AVAILABLE))))

    override suspend fun search(query: String, scope: SearchScope): SearchResults = withContext(ioDispatcher) {
        val tokens = tokenize(query)
        val trimmed = query.trim()
        if (tokens.isEmpty()) return@withContext SearchResults.empty(trimmed)

        val gallery = if (scope == SearchScope.CLIPS) {
            emptyList()
        } else {
            currentGallery().filter { item ->
                item.status.inAll && tokens.all { token -> gallerySearchText(item).contains(token) }
            }
        }
        val clips = if (scope == SearchScope.GALLERY) {
            emptyList()
        } else {
            currentClips().filter { summary ->
                summary.status.inAll && tokens.all { token -> clipSearchText(summary).contains(token) }
            }
        }
        SearchResults(query = trimmed, gallery = gallery, clips = clips)
    }

    /** 显式刷新目录：重新读取保存的连接并分页拉取；不自动轮询。 */
    override suspend fun refresh() {
        operationMutex.withLock {
            val connection = withContext(ioDispatcher) {
                runCatching { connectionStore.read() }.getOrNull()
            }
            if (connection == null) {
                clearItems()
                loadedLibraryId = null
                _state.value = RemoteRepoState(
                    status = RemoteRepoStatus.DISCONNECTED,
                    cacheStats = cacheStore.stats(),
                )
                return
            }
            loadLocked(connection)
        }
    }

    // ---------- 预览按需加载/缓存 ----------

    /**
     * 读取条目预览字节：先查 L2（`l2/media/<itemId>`，且状态为 CACHED），未命中/STALE 时下载校验后写入
     * [LocalCacheStore]（遵守 2 GB/LRU/分层预算）。无预览、下载失败或校验失败返回 null 且不写缓存。
     */
    suspend fun previewBytes(itemId: String): ByteArray? {
        val key = CacheKeys.l2Media(itemId)
        val cached = cacheStore.get(CacheLayer.L2_MEDIA, key)
        if (cached != null && cacheStore.stateOf(itemId) == CacheState.CACHED) {
            refreshCacheStats()
            return cached
        }
        val preview = itemMetas[itemId]?.preview
        if (preview == null) {
            refreshCacheStats()
            return null
        }
        return try {
            val bytes = workerClient.fetchPreview(itemId, preview, previewTempDir)
            cacheStore.put(
                layer = CacheLayer.L2_MEDIA,
                key = key,
                itemId = itemId,
                bytes = bytes,
                contentType = "image/${preview.format.lowercase(Locale.ROOT)}",
                generation = cacheStore.generation,
            )
            refreshCacheStats()
            bytes
        } catch (e: CancellationException) {
            throw e
        } catch (_: Throwable) {
            refreshCacheStats()
            null
        }
    }

    /**
     * 按资源 URI 读取预览/条目图片字节（UI 图片桥入口）：
     * - `remote-preview://<sha256>`：按当前 [itemMetas] 的 `preview.sha256` 找到对应 itemId；
     * - `remote-item://<id>`：直接使用 itemId（离线冷启动 L0 重建条目走此形式）；
     * - `remote-item-file://<itemId>/<relativePath>`：条目 `files/` 文件（正文配图），先命中稳定 L2 键，
     *   未命中按需下载校验后写 L2，遵守 2 GB/LRU/分层预算。
     * 空串、格式不符、未找到或读取失败一律返回 null（不抛）。
     */
    suspend fun previewBytesByUri(uri: String): ByteArray? {
        if (uri.trim().startsWith(RemoteAssetUri.ITEM_FILE_PREFIX)) {
            val (itemId, relativePath) = RemoteAssetUri.itemFile(uri) ?: return null
            return try {
                itemFileBytes(itemId, relativePath)
            } catch (e: CancellationException) {
                throw e
            } catch (_: Throwable) {
                null
            }
        }
        val itemId = when {
            uri.startsWith(RemoteAssetUri.PREVIEW_PREFIX) -> {
                val sha = RemoteAssetUri.previewSha(uri) ?: return null
                itemMetas.values.firstOrNull { item ->
                    item.preview?.sha256?.equals(sha, ignoreCase = true) == true
                }?.id
            }
            uri.startsWith(RemoteAssetUri.ITEM_PREFIX) -> RemoteAssetUri.itemId(uri)
            else -> null
        } ?: return null
        return try {
            previewBytes(itemId)
        } catch (e: CancellationException) {
            throw e
        } catch (_: Throwable) {
            null
        }
    }

    /**
     * 读取条目 `files/` 下文件字节：先查稳定 L2 键（`CacheKeys.l2ItemFile`）且条目有效非 STALE；
     * 未命中/STALE 经 [WorkerRemoteClient.fetchItemFile] 校验落盘到临时目录，复核字节数/SHA-256 后写 L2，
     * 无论成功失败都清理临时目录。失败返回 null 且不写缓存。
     */
    internal suspend fun itemFileBytes(itemId: String, relativePath: String): ByteArray? {
        if (!RemoteAssetUri.isSafeItemId(itemId) ||
            !RemoteAssetUri.isSafeItemRelativePath(relativePath)
        ) {
            return null
        }
        return withContext(ioDispatcher) { loadItemFileBytes(itemId, relativePath) }
    }

    private suspend fun loadItemFileBytes(itemId: String, relativePath: String): ByteArray? {
        val key = CacheKeys.l2ItemFile(itemId, relativePath)
        cachedValidBytes(CacheLayer.L2_MEDIA, key)?.let { bytes ->
            refreshCacheStats()
            return bytes
        }
        if (!previewTempDir.isDirectory && !previewTempDir.mkdirs()) {
            refreshCacheStats()
            return null
        }
        val workDir = File(previewTempDir, "f_${fileTempSeq.incrementAndGet()}")
        if (!workDir.mkdirs()) {
            refreshCacheStats()
            return null
        }
        return try {
            val fetched = workerClient.fetchItemFile(itemId, relativePath, workDir)
            val rootPath = workDir.canonicalFile.path + File.separator
            val file = File(fetched.path).canonicalFile
            if (!file.path.startsWith(rootPath)) {
                throw RemoteReadException(RemoteReadError.Protocol("item file escaped work dir"))
            }
            val bytes = (try {
                if (file.isFile) file.readBytes() else null
            } catch (_: Throwable) {
                null
            }) ?: throw RemoteReadException(RemoteReadError.Io("item file missing after download"))
            val actualSha = LocalCacheStore.sha256Hex(bytes).lowercase(Locale.ROOT)
            if (!fetched.verified ||
                fetched.bytes != bytes.size.toLong() ||
                !fetched.sha256.equals(actualSha, ignoreCase = true)
            ) {
                throw RemoteReadException(RemoteReadError.Protocol("item file verification failed"))
            }
            cacheStore.put(
                layer = CacheLayer.L2_MEDIA,
                key = key,
                itemId = itemId,
                bytes = bytes,
                contentType = itemFileContentType(relativePath, fetched.mime),
                generation = cacheStore.generation,
            )
            refreshCacheStats()
            bytes
        } catch (e: CancellationException) {
            throw e
        } catch (_: Throwable) {
            refreshCacheStats()
            null
        } finally {
            runCatching { workDir.deleteRecursively() }
        }
    }

    /** 命中指定层的有效（世代一致且未超 TTL）缓存字节；payload 损坏由 [LocalCacheStore.get] 自愈。 */
    private fun cachedValidBytes(layer: CacheLayer, key: String): ByteArray? {
        val meta = cacheStore.entryMeta(layer, key) ?: return null
        if (meta.generation != cacheStore.generation) return null
        val ttl = cacheStore.policy.entryTtlMillis
        if (ttl > 0L && clock() - meta.validatedAtMillis > ttl) return null
        return cacheStore.get(layer, key)
    }

    private fun itemFileContentType(relativePath: String, fallbackMime: String): String {
        val name = relativePath.substringAfterLast('/')
        val ext = name.substringAfterLast('.', "").lowercase(Locale.ROOT)
        if (!MIME_EXT_RE.matches(ext)) return fallbackMime.ifBlank { "application/octet-stream" }
        return if (ext == "jpg") "image/jpeg" else "image/$ext"
    }

    /** 释放 FFI 会话句柄（不清除已保存连接与本地缓存）；用于 ViewModel 销毁。 */
    fun close() {
        workerClient.cancel()
        workerClient.close()
    }

    /** 外部清理缓存（如设置页清 L1/L2）后可调用，刷新状态流中的缓存统计。 */
    fun refreshCacheStats() {
        _state.update { it.copy(cacheStats = cacheStore.stats()) }
    }

    // ---------- 目录加载 ----------

    private suspend fun loadLocked(connection: RemoteConnection) {
        val gen = refreshGeneration.incrementAndGet()
        _state.update { current ->
            val keepConnected = current.status == RemoteRepoStatus.CONNECTED_CATALOG ||
                current.status == RemoteRepoStatus.CONNECTED_TREE_FALLBACK
            current.copy(
                status = if (keepConnected) current.status else RemoteRepoStatus.CONNECTING,
                busy = true,
                error = null,
                libraryId = connection.libraryId,
                label = connection.label,
            )
        }
        try {
            // 拉取目录、映射、L0 批量落盘、世代推进、排序与统计全部在 ioDispatcher 完成。
            val prepared = withContext(ioDispatcher) {
                val snapshot = loadCatalog(connection)
                if (refreshGeneration.get() != gen) return@withContext null
                prepareSnapshot(connection, snapshot)
            }
            if (prepared == null || refreshGeneration.get() != gen) return
            applyPreparedSnapshot(connection, prepared)
        } catch (e: CancellationException) {
            _state.update { it.copy(busy = false) }
            throw e
        } catch (e: Throwable) {
            if (refreshGeneration.get() != gen) return
            handleLoadFailure(connection, e, gen)
        }
    }

    private suspend fun loadCatalog(connection: RemoteConnection): LoadedSnapshot {
        val session = workerClient.openSession(connection)
        val collected = LinkedHashMap<String, RemoteMobileCatalogItem>()
        var offset = 0
        var mode: String? = null
        var pageLibraryId: String? = null
        var total = 0
        var pages = 0
        while (true) {
            val page = session.fetchMobileCatalog(offset, CATALOG_PAGE_SIZE)
            pages++
            if (mode == null) {
                mode = page.mode
                pageLibraryId = page.libraryId
                total = page.itemsTotal
                if (mode != MODE_CATALOG && mode != MODE_TREE_FALLBACK) {
                    throw RemoteReadException(RemoteReadError.Protocol("unknown catalog mode: ${mode.take(32)}"))
                }
                if (total < 0) {
                    throw RemoteReadException(RemoteReadError.Protocol("negative catalog total"))
                }
                if (total > MAX_CATALOG_ITEMS) {
                    throw RemoteReadException(RemoteReadError.Protocol("catalog exceeds $MAX_CATALOG_ITEMS items"))
                }
                if (mode == MODE_CATALOG && pageLibraryId != null && pageLibraryId != connection.libraryId) {
                    throw RemoteReadException(RemoteReadError.Protocol("catalog libraryId mismatch"))
                }
            } else if (page.mode != mode) {
                throw RemoteReadException(RemoteReadError.Protocol("catalog mode changed mid-pagination"))
            }
            val pageItems = page.items
            pageItems.forEach { item -> collected.putIfAbsent(item.id, item) }
            if (pageItems.isEmpty()) break
            val effective = maxOf(page.pageSize, pageItems.size, 1)
            val next = maxOf(page.offset, offset) + effective
            if (next <= offset) {
                throw RemoteReadException(RemoteReadError.Protocol("catalog pagination did not advance"))
            }
            offset = next
            if (collected.size >= total) break
            if (pages > MAX_CATALOG_PAGES) {
                throw RemoteReadException(RemoteReadError.Protocol("catalog pagination exceeded page limit"))
            }
        }
        if (collected.size != total) {
            throw RemoteReadException(
                RemoteReadError.Protocol("catalog item count mismatch: ${collected.size} != $total"),
            )
        }
        return LoadedSnapshot(
            mode = mode ?: MODE_CATALOG,
            libraryId = pageLibraryId,
            itemsTotal = total,
            items = collected.values.toList(),
        )
    }

    /** IO 线程：映射领域条目、批量写 L0/推进世代、排序与计数、读取缓存统计。 */
    private fun prepareSnapshot(connection: RemoteConnection, snapshot: LoadedSnapshot): PreparedSnapshot {
        val entries = snapshot.items.map { item -> RemoteCatalogMapper.mapItem(item) { cacheStore.stateOf(it) } }
        cacheStore.upsertCatalogRecords(snapshot.items.map { item -> RemoteCatalogMapper.toCatalogRecord(item) })
        val generation = RemoteCatalogMapper.generationFor(connection.libraryId, snapshot.mode, snapshot.items)
        cacheStore.markCatalogGeneration(generation)
        val split = splitEntries(entries)
        val mode = if (snapshot.mode == MODE_CATALOG) CatalogMode.CATALOG else CatalogMode.TREE_FALLBACK
        val status = if (mode == CatalogMode.CATALOG) {
            RemoteRepoStatus.CONNECTED_CATALOG
        } else {
            RemoteRepoStatus.CONNECTED_TREE_FALLBACK
        }
        return PreparedSnapshot(
            itemMetas = snapshot.items.associateBy { it.id },
            split = split,
            galleryCount = split.galleryItems.count { it.status.inAll },
            clipCount = split.clipSummaries.count { it.status.inAll },
            mode = mode,
            status = status,
            cacheStats = cacheStore.stats(),
        )
    }

    /** 主线程：仅字段赋值与状态更新（重活已在 IO 线程完成）。 */
    private fun applyPreparedSnapshot(connection: RemoteConnection, prepared: PreparedSnapshot) {
        itemMetas = prepared.itemMetas
        loadedLibraryId = connection.libraryId
        galleryItems = prepared.split.galleryItems
        clipSummaries = prepared.split.clipSummaries
        val syncedAt = clock()
        _state.update {
            it.copy(
                status = prepared.status,
                busy = false,
                libraryId = connection.libraryId,
                label = connection.label,
                itemCount = prepared.itemMetas.size,
                galleryCount = prepared.galleryCount,
                clipCount = prepared.clipCount,
                lastSyncMs = syncedAt,
                catalogMode = prepared.mode,
                error = null,
                loadedFromCache = false,
                cacheStats = prepared.cacheStats,
            )
        }
    }

    private suspend fun handleLoadFailure(connection: RemoteConnection, error: Throwable, gen: Int) {
        val repoError = mapRepoError(error)
        val existingCount = galleryItems.size + clipSummaries.size
        if (existingCount > 0 && loadedLibraryId == connection.libraryId) {
            val existing = withContext(ioDispatcher) {
                PreparedCounts(activeGalleryCount(), activeClipCount(), cacheStore.stats())
            }
            if (refreshGeneration.get() != gen) return
            _state.update {
                it.copy(
                    status = RemoteRepoStatus.OFFLINE_CACHE,
                    busy = false,
                    error = repoError,
                    loadedFromCache = true,
                    itemCount = existingCount,
                    galleryCount = existing.galleryCount,
                    clipCount = existing.clipCount,
                    cacheStats = existing.cacheStats,
                )
            }
            return
        }
        val fallback = withContext(ioDispatcher) {
            val split = splitEntries(loadFromL0())
            PreparedFallback(
                split = split,
                galleryCount = split.galleryItems.count { it.status.inAll },
                clipCount = split.clipSummaries.count { it.status.inAll },
                cacheStats = cacheStore.stats(),
            )
        }
        if (refreshGeneration.get() != gen) return
        if (fallback.split.galleryItems.isNotEmpty() || fallback.split.clipSummaries.isNotEmpty()) {
            galleryItems = fallback.split.galleryItems
            clipSummaries = fallback.split.clipSummaries
            loadedLibraryId = connection.libraryId
            _state.update {
                it.copy(
                    status = RemoteRepoStatus.OFFLINE_CACHE,
                    busy = false,
                    error = repoError,
                    loadedFromCache = true,
                    itemCount = fallback.split.galleryItems.size + fallback.split.clipSummaries.size,
                    galleryCount = fallback.galleryCount,
                    clipCount = fallback.clipCount,
                    cacheStats = fallback.cacheStats,
                )
            }
        } else {
            clearItems()
            loadedLibraryId = connection.libraryId
            _state.update {
                it.copy(
                    status = RemoteRepoStatus.ERROR,
                    busy = false,
                    error = repoError,
                    loadedFromCache = false,
                    itemCount = 0,
                    galleryCount = 0,
                    clipCount = 0,
                    catalogMode = null,
                    cacheStats = fallback.cacheStats,
                )
            }
        }
    }

    private fun loadFromL0(): List<RemoteDomainEntry> {
        val records = cacheStore.catalogRecords().filter { it.kind in RemoteCatalogMapper.REMOTE_KINDS }
        return records.mapNotNull { record ->
            val format = cacheStore.entryMeta(CacheLayer.L2_MEDIA, CacheKeys.l2Media(record.itemId))
                ?.contentType
                ?.substringAfter('/', "")
                ?.lowercase(Locale.ROOT)
                .orEmpty()
            RemoteCatalogMapper.fromCatalogRecord(record, format, cacheStore.stateOf(record.itemId))
        }
    }

    private fun applyEntries(entries: List<RemoteDomainEntry>) {
        val split = splitEntries(entries)
        galleryItems = split.galleryItems
        clipSummaries = split.clipSummaries
    }

    private fun splitEntries(entries: List<RemoteDomainEntry>): SplitEntries {
        val gallery = ArrayList<GalleryItem>(entries.size)
        val clips = ArrayList<ClipSummary>()
        for (entry in entries) {
            when (entry) {
                is RemoteDomainEntry.Gallery -> gallery += entry.item
                is RemoteDomainEntry.Clip -> clips += entry.summary
            }
        }
        clips.sortWith(compareByDescending<ClipSummary> { it.publishedAt }.thenBy { it.id })
        return SplitEntries(gallery, clips)
    }

    private fun clearItems() {
        galleryItems = emptyList()
        clipSummaries = emptyList()
    }

    /** 默认「全部」视图可见数（`status.inAll`），与 `LibraryMeta.*.counts.all` / 默认分页 total 同口径。 */
    private fun activeGalleryCount(): Int = galleryItems.count { it.status.inAll }

    private fun activeClipCount(): Int = clipSummaries.count { it.status.inAll }

    // ---------- 读取与元信息 ----------

    private fun currentGallery(): List<GalleryItem> =
        galleryItems.map { it.copy(cacheState = cacheStore.stateOf(it.id)) }

    private fun currentClips(): List<ClipSummary> =
        clipSummaries.map { it.copy(cacheState = cacheStore.stateOf(it.id)) }

    private fun buildMeta(current: RemoteRepoState): LibraryMeta {
        val gallery = currentGallery()
        val clips = currentClips()
        val activeGallery = gallery.filter { it.status.inAll }
        val activeClips = clips.filter { it.status.inAll }

        val galleryFolders = foldersOf(activeGallery.map { it.folderId }, LibraryScope.GALLERY)
        val galleryTags = activeGallery.flatMap { it.tags }.distinct().sorted()
        val clipFolders = foldersOf(activeClips.map { it.folderId }, LibraryScope.CLIPS)
        val clipTags = activeClips.flatMap { it.tags }.distinct().sorted()

        val galleryFacets = ScopeFacets(
            folders = galleryFolders,
            folderCounts = galleryFolders.associate { folder -> folder.id to activeGallery.count { it.folderId == folder.id } },
            tags = galleryTags,
            tagCounts = galleryTags.associateWith { tag -> activeGallery.count { tag in it.tags } },
            counts = countsOf(gallery.map { it.status }),
        )
        val clipFacets = ScopeFacets(
            folders = clipFolders,
            folderCounts = clipFolders.associate { folder -> folder.id to activeClips.count { it.folderId == folder.id } },
            tags = clipTags,
            tagCounts = clipTags.associateWith { tag -> activeClips.count { tag in it.tags } },
            counts = countsOf(clips.map { it.status }),
        )
        return LibraryMeta(
            identity = libraryIdentityOf(current),
            gallery = galleryFacets,
            clips = clipFacets,
            totalHighlightCount = 0,
            totalDemoContentBytes = 0L,
            cacheLimitBytes = cacheStore.policy.totalBytes,
        )
    }

    private fun libraryIdentityOf(current: RemoteRepoState): LibraryIdentity = LibraryIdentity(
        libraryId = current.libraryId.orEmpty(),
        name = current.label?.takeIf { it.isNotBlank() } ?: REMOTE_LIBRARY_NAME,
        kind = LibraryKind.REMOTE_WORKER,
        readOnly = true,
        version = "1",
        commitHash = "",
    )

    private fun foldersOf(folderIds: List<String>, scope: LibraryScope): List<LibraryFolder> =
        folderIds.filter { it.isNotBlank() }.distinct().sorted().mapIndexed { index, id ->
            LibraryFolder(
                id = id,
                name = id,
                scope = scope,
                colorArgb = RemoteCatalogMapper.folderColor(index),
            )
        }

    private fun matchesGallerySelection(item: GalleryItem, selection: FilterSelection): Boolean =
        when (selection) {
            is FilterSelection.Status -> matchesStatus(item.status, selection.view)
            is FilterSelection.Folder -> item.status.inAll && item.folderId == selection.folderId
            is FilterSelection.Tag -> item.status.inAll && selection.tag in item.tags
            FilterSelection.Trash -> item.status == ItemStatus.TRASHED
        }

    private fun matchesClipSelection(summary: ClipSummary, selection: FilterSelection): Boolean =
        when (selection) {
            is FilterSelection.Status -> matchesStatus(summary.status, selection.view)
            is FilterSelection.Folder -> summary.status.inAll && summary.folderId == selection.folderId
            is FilterSelection.Tag -> summary.status.inAll && selection.tag in summary.tags
            FilterSelection.Trash -> summary.status == ItemStatus.TRASHED
        }

    private fun matchesStatus(status: ItemStatus, view: StatusView): Boolean = when (view) {
        StatusView.INBOX -> status == ItemStatus.INBOX
        StatusView.ALL -> status.inAll
        StatusView.ARCHIVE -> status == ItemStatus.ARCHIVED
    }

    private fun <T> paginate(items: List<T>, offset: Int, limit: Int): PagedResult<T> {
        val safeOffset = offset.coerceAtLeast(0)
        val safeLimit = limit.coerceIn(1, LibraryRepository.MAX_PAGE_SIZE)
        val page = if (safeOffset >= items.size) {
            emptyList()
        } else {
            items.subList(safeOffset, minOf(safeOffset + safeLimit, items.size))
        }
        return PagedResult(
            items = page,
            offset = safeOffset,
            limit = safeLimit,
            total = items.size,
        )
    }

    private fun countsOf(statuses: List<ItemStatus>): LibraryCounts = LibraryCounts(
        all = statuses.count { it.inAll },
        inbox = statuses.count { it == ItemStatus.INBOX },
        archived = statuses.count { it == ItemStatus.ARCHIVED },
        trashed = statuses.count { it == ItemStatus.TRASHED },
    )

    private fun gallerySearchText(item: GalleryItem): String = buildString {
        append(item.title).append(' ')
        append(item.tags.joinToString(" ")).append(' ')
        append(item.folderName).append(' ')
        append(item.source)
    }.lowercase(Locale.ROOT)

    private fun clipSearchText(summary: ClipSummary): String = buildString {
        append(summary.title).append(' ')
        append(summary.tags.joinToString(" ")).append(' ')
        append(summary.folderName).append(' ')
        append(summary.source).append(' ')
        append(summary.author)
    }.lowercase(Locale.ROOT)

    private fun tokenize(query: String): List<String> = query
        .trim()
        .lowercase(Locale.ROOT)
        .split(WHITESPACE)
        .filter { it.isNotEmpty() }

    private data class SplitEntries(
        val galleryItems: List<GalleryItem>,
        val clipSummaries: List<ClipSummary>,
    )

    private data class PreparedSnapshot(
        val itemMetas: Map<String, RemoteMobileCatalogItem>,
        val split: SplitEntries,
        val galleryCount: Int,
        val clipCount: Int,
        val mode: CatalogMode,
        val status: RemoteRepoStatus,
        val cacheStats: CacheStats,
    )

    private data class PreparedCounts(
        val galleryCount: Int,
        val clipCount: Int,
        val cacheStats: CacheStats,
    )

    private data class PreparedFallback(
        val split: SplitEntries,
        val galleryCount: Int,
        val clipCount: Int,
        val cacheStats: CacheStats,
    )

    private data class LoadedSnapshot(
        val mode: String,
        val libraryId: String?,
        val itemsTotal: Int,
        val items: List<RemoteMobileCatalogItem>,
    )

    companion object {
        /** 目录每页条数（与 Rust 侧上限 20 一致）。 */
        const val CATALOG_PAGE_SIZE: Int = 20

        /** 安全上限：超过即按协议错误处理并回退缓存，避免异常服务端耗尽内存。 */
        const val MAX_CATALOG_ITEMS: Int = 20_000
        const val MAX_CATALOG_PAGES: Int = 2_001

        const val CLIP_BODY_NOT_AVAILABLE: String = "正文尚未接入移动端只读目录（后续批次提供）。"

        const val CONTENT_MARKDOWN_MIME: String = "text/markdown"

        const val REMOTE_LIBRARY_NAME: String = "远端只读库"

        private val WHITESPACE = Regex("\\s+")
        private val CONTENT_SHA256_RE = Regex("^[0-9a-f]{64}$")
        private val MIME_EXT_RE = Regex("^[a-z0-9]{1,5}$")

        fun defaultPreviewTempDir(): File = File(System.getProperty("java.io.tmpdir"), "fullfold-preview")

        /** `FfiException`/异常 → 可展示仓库错误；`detail` 仅保留脱敏诊断文本。 */
        internal fun mapRepoError(error: Throwable): RemoteRepoError {
            val mapped: RemoteReadError = when (error) {
                is RemoteReadException -> error.error
                is FfiException -> mapFfiException(error)
                else -> RemoteReadErrorMapper.fromThrowable(error)
            }
            val rawDetail = when (mapped) {
                is RemoteReadError.NotFound -> mapped.detail
                is RemoteReadError.Network -> mapped.detail
                is RemoteReadError.Timeout -> mapped.detail
                is RemoteReadError.Cancelled -> mapped.detail
                is RemoteReadError.Protocol -> mapped.detail
                is RemoteReadError.InvalidConfig -> mapped.detail
                is RemoteReadError.Io -> mapped.detail
                is RemoteReadError.Unavailable -> mapped.detail
            }
            val detail = redactSecrets(rawDetail)
            return when (mapped) {
                is RemoteReadError.NotFound -> RemoteRepoError(
                    "not_found", "服务端缺少所需数据，请确认 Worker 已升级并完成同步。", detail,
                )
                is RemoteReadError.Network -> RemoteRepoError(
                    "network", "无法连接云端目录，请检查网络后重试。", detail,
                )
                is RemoteReadError.Timeout -> RemoteRepoError(
                    "timeout", "读取云端目录超时，请检查网络后重试。", detail,
                )
                is RemoteReadError.Cancelled -> RemoteRepoError("cancelled", "读取已取消。", detail)
                is RemoteReadError.Protocol -> RemoteRepoError(
                    "protocol", "云端目录格式异常，请更新服务端或稍后重试。", detail,
                )
                is RemoteReadError.InvalidConfig -> RemoteRepoError(
                    "invalid_config", "连接配置无效，请重新配对。", detail,
                )
                is RemoteReadError.Io -> RemoteRepoError("io", "本机缓存读写失败，请重试。", detail)
                is RemoteReadError.Unavailable -> RemoteRepoError(
                    "unavailable", "原生同步组件不可用。", detail,
                )
            }
        }
    }
}
