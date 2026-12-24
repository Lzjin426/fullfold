package com.lzjin.fullfold.data.remote

import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.concurrent.atomic.AtomicInteger

/** 页面动作类型（用于 UI 区分普通读取失败与预期内的测试结果）。 */
enum class FfiAction { READ, NEXT, MEDIA, TIMEOUT_TEST, CANCEL_TEST, ERROR_TEST }

/** 运行日志事件码；界面文案统一在 `strings.xml` 中按码映射。 */
enum class FfiLogCode {
    READ_START, READ_OK, READ_FAILED,
    NEXT_START, NEXT_OK, NEXT_FAILED, NEXT_OUT_OF_RANGE,
    MEDIA_START, MEDIA_OK, MEDIA_FAILED,
    TIMEOUT_START, TIMEOUT_OK, TIMEOUT_UNEXPECTED,
    CANCEL_START, CANCEL_CALLED, CANCEL_OK, CANCEL_UNEXPECTED,
    ERROR_START, ERROR_MATCHED, ERROR_UNEXPECTED,
    STALE_DROPPED, LEFT_PAGE,
}

/** 一条运行日志；[detail] 仅含技术参数（offset/requests/elapsed 等）。 */
data class FfiLogEntry(
    val code: FfiLogCode,
    val detail: String = "",
)

/** FFI 只读链路页面状态。 */
data class FfiReadOnlyState(
    val config: RemoteReadConfig = RemoteReadConfig(),
    val pageSize: Int = RemoteReadConfig.DEFAULT_PAGE_SIZE,
    val busy: Boolean = false,
    /** 最近一次目录页（下一页后更新为最新页元数据）。 */
    val page: RemoteCatalogPage? = null,
    /** 已追加合并的目录条目（按 id 去重）。 */
    val items: List<RemoteCatalogItem> = emptyList(),
    /** 下一页请求的 offset（= 最近成功页 offset + 生效 pageSize）。 */
    val nextOffset: Int = 0,
    /** 是否还有未读取条目；空页/越界/请求失败后为 false 或保持。 */
    val hasMore: Boolean = false,
    val selectedItemId: String? = null,
    val media: RemoteMediaFile? = null,
    /** 本地文件 SHA-256/字节数复核结果；null 表示未打开媒体或尚未复核。 */
    val mediaVerifiedLocally: Boolean? = null,
    val error: RemoteReadError? = null,
    /** 当前错误是否为测试预期结果（超时/取消/异常测试通过时为 true）。 */
    val errorExpected: Boolean = false,
    val lastAction: FfiAction? = null,
    val log: List<FfiLogEntry> = emptyList(),
) {
    val selectedItem: RemoteCatalogItem?
        get() = items.firstOrNull { it.id == selectedItemId } ?: items.firstOrNull()
}

/**
 * FFI 只读链路控制器（纯 Kotlin，JVM 可测）。
 *
 * 语义：
 * - **读取目录**：新建会话（`ReadSession`）并 `fetchCatalog(0, pageSize)`，绑定一次已校验提交；重置列表。
 * - **下一页**：复用同一会话（同一已校验提交快照）请求 `fetchCatalog(nextOffset, pageSize)` 并**追加**
 *   （按 id 去重；沿用首次读取绑定的 head/commit/tree）。越界/无更多时仅记录日志、不发请求。
 * - **打开媒体**：对当前选中（默认首条）条目调用 `fetchMedia` 落到 `filesDir/ffi-media`，再用本地
 *   SHA-256 复核。复用已有会话；尚未读取目录时新建会话。
 * - **超时/取消/异常测试**：分别使用 `stall`+600ms、`slow`+150ms 后 cancel、`missing` prefix，
 *   期望得到 `Timeout` / `Cancelled` / `NotFound|Network`，结果记入 `error` 且 `errorExpected=true`。
 * - **generation 防过期**：每个新动作递增 generation；异步返回时若 generation 已变（被新请求取代或
 *   离开页面）则丢弃结果、仅记日志，不覆盖当前 UI。`onLeave()` 递增 generation、取消并关闭会话。
 */
class FfiReadOnlyController(
    private val scope: CoroutineScope,
    val config: RemoteReadConfig = RemoteReadConfig(),
    requestedPageSize: Int = RemoteReadConfig.DEFAULT_PAGE_SIZE,
    private val sourceFactory: (RemoteReadConfig) -> RemoteReadOnlySource = { FfiReadOnlySource(it) },
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
    private val clock: () -> Long = { System.nanoTime() / 1_000_000L },
    private val cancelDelayMs: Long = RemoteReadConfig.CANCEL_TEST_DELAY_MS,
) {
    val pageSize: Int = requestedPageSize.coerceIn(1, RemoteReadConfig.MAX_PAGE_SIZE)

    private val generation = AtomicInteger(0)
    private var activeJob: Job? = null
    private var activeSource: RemoteReadOnlySource? = null

    private val _state = MutableStateFlow(
        FfiReadOnlyState(config = config, pageSize = pageSize),
    )
    val state: StateFlow<FfiReadOnlyState> = _state.asStateFlow()

    // ---------- 外部动作 ----------

    /** 读取首屏目录（offset 0）；新建会话。 */
    fun loadCatalog() {
        val gen = beginAction()
        releaseActive()
        val cfg = config
        val size = pageSize
        activeJob = scope.launch {
            _state.update {
                it.copy(
                    busy = true,
                    error = null,
                    errorExpected = false,
                    lastAction = FfiAction.READ,
                    page = null,
                    items = emptyList(),
                    nextOffset = 0,
                    hasMore = false,
                    selectedItemId = null,
                    media = null,
                    mediaVerifiedLocally = null,
                )
            }
            log(FfiLogCode.READ_START, "prefix=${cfg.prefix} timeoutMs=${cfg.timeoutMs} offset=0 pageSize=$size")
            val started = clock()
            var openedSource: RemoteReadOnlySource? = null
            val result = runCatching {
                val source = openSource(cfg).also { openedSource = it }
                source.fetchCatalog(0, size)
            }
            val elapsed = clock() - started
            if (isStale(gen)) {
                log(FfiLogCode.STALE_DROPPED, "action=read elapsed=${elapsed}ms")
                return@launch
            }
            result.onSuccess { page ->
                val unique = page.items.distinctBy { it.id }
                val nextOffset = nextOffsetAfter(page, previousOffset = 0)
                val hasMore = unique.isNotEmpty() && nextOffset < page.itemsTotal
                _state.update {
                    it.copy(
                        busy = false,
                        page = page,
                        items = unique,
                        nextOffset = nextOffset,
                        hasMore = hasMore,
                        selectedItemId = unique.firstOrNull()?.id,
                        error = null,
                    )
                }
                log(
                    FfiLogCode.READ_OK,
                    "items=${unique.size}/${page.itemsTotal} entries=${page.entriesTotal} offset=${page.offset} " +
                        "pageSize=${page.pageSize} requests=${page.requests} rustMs=${page.elapsedMs} elapsed=${elapsed}ms",
                )
            }.onFailure { throwable ->
                releaseIfActive(openedSource)
                val error = RemoteReadErrorMapper.fromThrowable(throwable)
                _state.update { it.copy(busy = false, error = error, errorExpected = false) }
                log(FfiLogCode.READ_FAILED, "${label(error)} elapsed=${elapsed}ms")
            }
        }
    }

    /** 加载下一页（offset = 当前 nextOffset，追加合并）；复用当前会话。 */
    fun loadNextPage() {
        val current = _state.value
        if (current.busy) return
        if (!current.hasMore) {
            log(FfiLogCode.NEXT_OUT_OF_RANGE, "nextOffset=${current.nextOffset} itemsTotal=${current.page?.itemsTotal ?: 0}")
            return
        }
        val gen = beginAction()
        val cfg = config
        val size = pageSize
        val offset = current.nextOffset
        activeJob = scope.launch {
            _state.update {
                it.copy(busy = true, error = null, errorExpected = false, lastAction = FfiAction.NEXT)
            }
            log(FfiLogCode.NEXT_START, "offset=$offset pageSize=$size")
            val started = clock()
            var openedSource: RemoteReadOnlySource? = null
            val result = runCatching {
                val source = ensureSource(cfg).also { openedSource = it }
                source.fetchCatalog(offset, size)
            }
            val elapsed = clock() - started
            if (isStale(gen)) {
                log(FfiLogCode.STALE_DROPPED, "action=next offset=$offset elapsed=${elapsed}ms")
                return@launch
            }
            result.onSuccess { page ->
                val nextOffset = nextOffsetAfter(page, previousOffset = offset)
                _state.update { state ->
                    val known = state.items.mapTo(HashSet()) { it.id }
                    val merged = state.items + page.items.filter { it.id !in known }
                    val hasMore = page.items.isNotEmpty() && nextOffset > offset && nextOffset < page.itemsTotal
                    state.copy(
                        busy = false,
                        page = page,
                        items = merged,
                        nextOffset = nextOffset,
                        hasMore = hasMore,
                        selectedItemId = state.selectedItemId ?: merged.firstOrNull()?.id,
                        error = null,
                    )
                }
                val merged = _state.value
                log(
                    FfiLogCode.NEXT_OK,
                    "offset=${page.offset} added=${page.items.size} loaded=${merged.items.size}/${page.itemsTotal} " +
                        "requests=${page.requests} rustMs=${page.elapsedMs} elapsed=${elapsed}ms",
                )
            }.onFailure { throwable ->
                releaseIfActive(openedSource)
                val error = RemoteReadErrorMapper.fromThrowable(throwable)
                _state.update { it.copy(busy = false, error = error, errorExpected = false) }
                log(FfiLogCode.NEXT_FAILED, "${label(error)} offset=$offset elapsed=${elapsed}ms")
            }
        }
    }

    fun selectItem(itemId: String) {
        val current = _state.value
        if (current.selectedItemId == itemId) return
        _state.update {
            it.copy(
                selectedItemId = itemId,
                media = null,
                mediaVerifiedLocally = null,
            )
        }
    }

    /** 打开当前选中条目的媒体，落盘到 [destDir] 并做本地 SHA-256 复核。 */
    fun openSelectedMedia(destDir: String) {
        if (_state.value.busy) return
        val item = _state.value.selectedItem
        if (item == null) {
            log(FfiLogCode.MEDIA_FAILED, "no item selected; read catalog first")
            _state.update {
                it.copy(
                    error = RemoteReadError.InvalidConfig("read catalog before opening media"),
                    errorExpected = false,
                    lastAction = FfiAction.MEDIA,
                )
            }
            return
        }
        val gen = beginAction()
        val cfg = config
        activeJob = scope.launch {
            _state.update {
                it.copy(
                    busy = true,
                    error = null,
                    errorExpected = false,
                    lastAction = FfiAction.MEDIA,
                    selectedItemId = item.id,
                    media = null,
                    mediaVerifiedLocally = null,
                )
            }
            log(FfiLogCode.MEDIA_START, "itemId=${item.id} destDir=$destDir")
            val started = clock()
            var openedSource: RemoteReadOnlySource? = null
            val result = runCatching {
                val source = ensureSource(cfg).also { openedSource = it }
                withContext(ioDispatcher) {
                    val fetched = source.fetchMedia(item.id, destDir)
                    fetched to LocalFileVerifier.verify(fetched.path, fetched.sha256, fetched.bytes)
                }
            }
            val elapsed = clock() - started
            if (isStale(gen)) {
                log(FfiLogCode.STALE_DROPPED, "action=media itemId=${item.id} elapsed=${elapsed}ms")
                return@launch
            }
            result.onSuccess { (media, localOk) ->
                _state.update { it.copy(busy = false, media = media, mediaVerifiedLocally = localOk, error = null) }
                log(
                    FfiLogCode.MEDIA_OK,
                    "itemId=${media.itemId} bytes=${media.bytes} sha=${media.sha256.take(12)}… verified=${media.verified} " +
                        "localSha=${if (localOk) "ok" else "mismatch"} requests=${media.requests} rustMs=${media.elapsedMs} elapsed=${elapsed}ms",
                )
            }.onFailure { throwable ->
                val error = RemoteReadErrorMapper.fromThrowable(throwable)
                _state.update { it.copy(busy = false, error = error, errorExpected = false) }
                log(FfiLogCode.MEDIA_FAILED, "${label(error)} itemId=${item.id} elapsed=${elapsed}ms")
            }
        }
    }

    /** 超时测试：prefix=stall，timeoutMs=600；期望 `Timeout`。 */
    fun runTimeoutTest() {
        val gen = beginAction()
        releaseActive()
        val cfg = config.copy(
            prefix = RemoteReadConfig.TEST_TIMEOUT_PREFIX,
            timeoutMs = RemoteReadConfig.TEST_TIMEOUT_MS,
        )
        val size = pageSize
        activeJob = scope.launch {
            _state.update {
                it.copy(busy = true, error = null, errorExpected = true, lastAction = FfiAction.TIMEOUT_TEST)
            }
            log(FfiLogCode.TIMEOUT_START, "prefix=${cfg.prefix} timeoutMs=${cfg.timeoutMs} offset=0 pageSize=$size")
            val started = clock()
            var openedSource: RemoteReadOnlySource? = null
            val result = runCatching {
                val source = openSource(cfg).also { openedSource = it }
                source.fetchCatalog(0, size)
            }
            val elapsed = clock() - started
            if (isStale(gen)) {
                log(FfiLogCode.STALE_DROPPED, "action=timeout elapsed=${elapsed}ms")
                return@launch
            }
            val error = result.exceptionOrNull()?.let { RemoteReadErrorMapper.fromThrowable(it) }
            if (error is RemoteReadError.Timeout) {
                _state.update { it.copy(busy = false, error = error, errorExpected = true) }
                releaseIfActive(openedSource)
                log(FfiLogCode.TIMEOUT_OK, "TimedOut elapsed=${elapsed}ms")
            } else {
                val resolved = error ?: RemoteReadError.Protocol("unexpected success (expected TimedOut)")
                _state.update { it.copy(busy = false, error = resolved, errorExpected = false) }
                releaseIfActive(openedSource)
                log(FfiLogCode.TIMEOUT_UNEXPECTED, "${label(resolved)} elapsed=${elapsed}ms")
            }
        }
    }

    /** 取消测试：prefix=slow，延迟 [cancelDelayMs] 后调用 cancel()；期望 `Cancelled`。 */
    fun runCancelTest() {
        val gen = beginAction()
        releaseActive()
        val cfg = config.copy(prefix = RemoteReadConfig.TEST_CANCEL_PREFIX)
        val size = pageSize
        activeJob = scope.launch {
            _state.update {
                it.copy(busy = true, error = null, errorExpected = true, lastAction = FfiAction.CANCEL_TEST)
            }
            log(FfiLogCode.CANCEL_START, "prefix=${cfg.prefix} timeoutMs=${cfg.timeoutMs} cancelDelay=${cancelDelayMs}ms")
            val started = clock()
            var openedSource: RemoteReadOnlySource? = null
            val pending = async {
                runCatching {
                    val source = openSource(cfg).also { openedSource = it }
                    source.fetchCatalog(0, size)
                }
            }
            delay(cancelDelayMs)
            runCatching { openedSource?.cancel() }
            log(FfiLogCode.CANCEL_CALLED, "elapsed=${clock() - started}ms")
            val result = pending.await()
            val elapsed = clock() - started
            if (isStale(gen)) {
                log(FfiLogCode.STALE_DROPPED, "action=cancel elapsed=${elapsed}ms")
                return@launch
            }
            val error = result.exceptionOrNull()?.let { RemoteReadErrorMapper.fromThrowable(it) }
            if (error is RemoteReadError.Cancelled) {
                _state.update { it.copy(busy = false, error = error, errorExpected = true) }
                releaseIfActive(openedSource)
                log(FfiLogCode.CANCEL_OK, "Cancelled elapsed=${elapsed}ms")
            } else {
                val resolved = error ?: RemoteReadError.Protocol("unexpected success (expected Cancelled)")
                _state.update { it.copy(busy = false, error = resolved, errorExpected = false) }
                releaseIfActive(openedSource)
                log(FfiLogCode.CANCEL_UNEXPECTED, "${label(resolved)} elapsed=${elapsed}ms")
            }
        }
    }

    /** 异常测试：prefix=missing；期望 `NotFound` 或 `Network`。 */
    fun runErrorTest() {
        val gen = beginAction()
        releaseActive()
        val cfg = config.copy(prefix = RemoteReadConfig.TEST_ERROR_PREFIX)
        val size = pageSize
        activeJob = scope.launch {
            _state.update {
                it.copy(busy = true, error = null, errorExpected = true, lastAction = FfiAction.ERROR_TEST)
            }
            log(FfiLogCode.ERROR_START, "prefix=${cfg.prefix} timeoutMs=${cfg.timeoutMs} offset=0 pageSize=$size")
            val started = clock()
            var openedSource: RemoteReadOnlySource? = null
            val result = runCatching {
                val source = openSource(cfg).also { openedSource = it }
                source.fetchCatalog(0, size)
            }
            val elapsed = clock() - started
            if (isStale(gen)) {
                log(FfiLogCode.STALE_DROPPED, "action=error elapsed=${elapsed}ms")
                return@launch
            }
            val error = result.exceptionOrNull()?.let { RemoteReadErrorMapper.fromThrowable(it) }
            if (error is RemoteReadError.NotFound || error is RemoteReadError.Network) {
                _state.update { it.copy(busy = false, error = error, errorExpected = true) }
                releaseIfActive(openedSource)
                log(FfiLogCode.ERROR_MATCHED, "${label(error)} elapsed=${elapsed}ms")
            } else {
                val resolved = error ?: RemoteReadError.Protocol("unexpected success (expected NotFound/Network)")
                _state.update { it.copy(busy = false, error = resolved, errorExpected = false) }
                releaseIfActive(openedSource)
                log(FfiLogCode.ERROR_UNEXPECTED, "${label(resolved)} elapsed=${elapsed}ms")
            }
        }
    }

    fun clearLog() {
        _state.update { it.copy(log = emptyList()) }
    }

    /** 离开页面：递增 generation、取消在途协程、关闭会话并恢复初始状态（再进入时页面从干净状态开始）。 */
    fun onLeave() {
        generation.incrementAndGet()
        activeJob?.cancel()
        activeJob = null
        releaseActive()
        _state.value = FfiReadOnlyState(config = config, pageSize = pageSize)
    }

    /** 彻底释放（ViewModel 清理时调用）。 */
    fun dispose() = onLeave()

    // ---------- 内部 ----------

    private fun beginAction(): Int {
        activeJob?.cancel()
        activeJob = null
        return generation.incrementAndGet()
    }

    private fun isStale(gen: Int): Boolean = generation.get() != gen

    private fun openSource(cfg: RemoteReadConfig): RemoteReadOnlySource {
        releaseActive()
        return createSource(cfg)
    }

    private fun ensureSource(cfg: RemoteReadConfig): RemoteReadOnlySource {
        activeSource?.let { return it }
        return createSource(cfg)
    }

    private fun createSource(cfg: RemoteReadConfig): RemoteReadOnlySource {
        val created = try {
            sourceFactory(cfg)
        } catch (e: RemoteReadException) {
            throw e
        } catch (e: Throwable) {
            throw RemoteReadException(RemoteReadErrorMapper.fromThrowable(e))
        }
        activeSource = created
        return created
    }

    private fun releaseActive() {
        val source = activeSource
        activeSource = null
        closeQuietly(source)
    }

    private fun releaseIfActive(source: RemoteReadOnlySource?) {
        if (source != null && activeSource === source) {
            activeSource = null
            closeQuietly(source)
        }
    }

    private fun closeQuietly(source: RemoteReadOnlySource?) {
        if (source == null) return
        runCatching { source.cancel() }
        runCatching { source.close() }
    }

    private fun nextOffsetAfter(page: RemoteCatalogPage, previousOffset: Int): Int {
        if (page.pageSize <= 0) return previousOffset
        return maxOf(page.offset + page.pageSize, page.offset + page.items.size)
    }

    private fun label(error: RemoteReadError): String = when (error) {
        is RemoteReadError.NotFound -> "NotFound"
        is RemoteReadError.Network -> "Network"
        is RemoteReadError.Timeout -> "TimedOut"
        is RemoteReadError.Cancelled -> "Cancelled"
        is RemoteReadError.Protocol -> "Protocol"
        is RemoteReadError.InvalidConfig -> "InvalidConfig"
        is RemoteReadError.Io -> "Io"
        is RemoteReadError.Unavailable -> "Unavailable"
    }

    private fun log(code: FfiLogCode, detail: String = "") {
        _state.update { it.copy(log = (it.log + FfiLogEntry(code, detail)).takeLast(MAX_LOG_ENTRIES)) }
    }

    companion object {
        const val MAX_LOG_ENTRIES = 40
    }
}
