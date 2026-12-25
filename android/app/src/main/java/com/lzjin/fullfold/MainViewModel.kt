package com.lzjin.fullfold

import android.app.Application
import android.os.Build
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.lzjin.fullfold.data.ClipArticle
import com.lzjin.fullfold.data.ClipFilter
import com.lzjin.fullfold.data.ClipSummary
import com.lzjin.fullfold.data.CloudProvider
import com.lzjin.fullfold.data.CloudSyncController
import com.lzjin.fullfold.data.CloudSyncState
import com.lzjin.fullfold.data.DemoCloudSyncController
import com.lzjin.fullfold.data.DemoImageLoader
import com.lzjin.fullfold.data.DemoLibraryRepository
import com.lzjin.fullfold.data.FilterSelection
import com.lzjin.fullfold.data.GalleryFilter
import com.lzjin.fullfold.data.GalleryItem
import com.lzjin.fullfold.data.LibraryCounts
import com.lzjin.fullfold.data.LibraryMeta
import com.lzjin.fullfold.data.LibraryRepository
import com.lzjin.fullfold.data.ScopeFacets
import com.lzjin.fullfold.data.SearchResults
import com.lzjin.fullfold.data.SearchScope
import com.lzjin.fullfold.data.StatusView
import com.lzjin.fullfold.data.SyncStatus
import com.lzjin.fullfold.data.cache.CacheRepository
import com.lzjin.fullfold.data.cache.CacheStats
import com.lzjin.fullfold.data.cache.DemoCacheRepository
import com.lzjin.fullfold.data.cache.LocalCacheStore
import com.lzjin.fullfold.data.RemoteImageLoader
import com.lzjin.fullfold.data.remote.AndroidRemoteConnectionStore
import com.lzjin.fullfold.data.remote.FfiReadOnlyController
import com.lzjin.fullfold.data.remote.FfiReadOnlyState
import com.lzjin.fullfold.data.remote.RemoteLibraryRepository
import com.lzjin.fullfold.data.remote.RemoteRepoState
import com.lzjin.fullfold.data.remote.RemoteRepoStatus
import com.lzjin.fullfold.data.remote.WorkerRemoteClient
import com.lzjin.fullfold.data.update.AndroidApkInstallLauncher
import com.lzjin.fullfold.data.update.HttpApkDownloader
import com.lzjin.fullfold.data.update.HttpUpdateManifestFetcher
import com.lzjin.fullfold.data.update.UpdateManager
import com.lzjin.fullfold.data.update.UpdateUiState
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** 空态预览（仅演示）：让指定空间走正常空态代码路径，不删除演示库数据，切回即恢复。 */
enum class DemoEmptyPreview {
    NONE,
    GALLERY,
    CLIPS,
}

/**
 * 单 Activity 的状态持有者：一级 Tab、图库/剪藏筛选与分页、搜索、全屏路由与演示缓存状态。
 * 数据读取统一走 [LibraryRepository]，不直接接触演示数据实现；本地缓存/索引骨架见 `data/cache`。
 */
class MainViewModel(application: Application) : AndroidViewModel(application) {

    /** 本地分层缓存/索引（L0 目录 / L1 元数据 / L2 媒体）：落盘 app 私有 `filesDir/cache/fullfold-layer`。 */
    private val cacheStore: LocalCacheStore = DemoCacheRepository.createAppStore(application.filesDir)
    private val demoCache: CacheRepository = DemoCacheRepository(cacheStore)
    val cacheStats: StateFlow<CacheStats> = demoCache.stats

    private val demoRepository: LibraryRepository = DemoLibraryRepository(demoCache)

    /** M3 远程只读仓库：共享同一 [cacheStore]（L0/L2 互通），连接凭据独立存 `fullfold-remote-sync`。 */
    private val remoteRepository: RemoteLibraryRepository = RemoteLibraryRepository(
        workerClient = WorkerRemoteClient(),
        connectionStore = AndroidRemoteConnectionStore(application),
        cacheStore = cacheStore,
    )
    val remoteState: StateFlow<RemoteRepoState> = remoteRepository.state

    /** 当前生效的数据源：演示库或远端只读目录；切换只影响列表/元信息/搜索/详情读取。 */
    private var activeRepository: LibraryRepository = demoRepository
    private var activeIsRemote: Boolean = false

    private val pageSize: Int = LibraryRepository.DEFAULT_PAGE_SIZE
    private val cloudSync: CloudSyncController = DemoCloudSyncController(viewModelScope)

    /** FFI 只读链路（预集成）：仅连本机只读测试服务，不接真实云端；M3 以真实适配器替换。 */
    private val ffiReadOnly: FfiReadOnlyController = FfiReadOnlyController(viewModelScope)
    val ffiReadOnlyState: StateFlow<FfiReadOnlyState> = ffiReadOnly.state

    /** 云同步演示状态（未连接/首次同步进度/6 态/部署向导），由控制器持有并随 ViewModel 存活。 */
    val cloudSyncState: StateFlow<CloudSyncState> = cloudSync.state

    /** 应用内手动检查更新（0.0.1）：仅用户点击时联网，不自动请求。 */
    private val updateManager: UpdateManager = UpdateManager(
        scope = viewModelScope,
        fetcher = HttpUpdateManifestFetcher(),
        downloader = HttpApkDownloader(),
        installer = AndroidApkInstallLauncher(application),
        cacheDir = application.cacheDir,
        currentVersionCode = BuildConfig.VERSION_CODE,
        currentVersionName = BuildConfig.VERSION_NAME,
        deviceSdk = Build.VERSION.SDK_INT,
        supportedAbis = Build.SUPPORTED_ABIS.toList(),
    )
    val updateState: StateFlow<UpdateUiState> = updateManager.state

    private val _selectedTab = MutableStateFlow(AppTab.CLIPS)
    val selectedTab: StateFlow<AppTab> = _selectedTab.asStateFlow()

    private val _overlay = MutableStateFlow<OverlayRoute?>(null)
    val overlay: StateFlow<OverlayRoute?> = _overlay.asStateFlow()

    private val _meta = MutableStateFlow<LibraryMeta?>(null)
    val meta: StateFlow<LibraryMeta?> = _meta.asStateFlow()

    private val _galleryFilter = MutableStateFlow(GalleryFilter())
    val galleryFilter: StateFlow<GalleryFilter> = _galleryFilter.asStateFlow()

    private val _gallery = MutableStateFlow(PagedListState<GalleryItem>())
    val gallery: StateFlow<PagedListState<GalleryItem>> = _gallery.asStateFlow()

    private val _clipsFilter = MutableStateFlow(ClipFilter())
    val clipsFilter: StateFlow<ClipFilter> = _clipsFilter.asStateFlow()

    private val _clips = MutableStateFlow(PagedListState<ClipSummary>())
    val clips: StateFlow<PagedListState<ClipSummary>> = _clips.asStateFlow()

    private val _selectedClipId = MutableStateFlow<String?>(null)
    val selectedClipId: StateFlow<String?> = _selectedClipId.asStateFlow()

    private val _searchState = MutableStateFlow(SearchUiState())
    val searchState: StateFlow<SearchUiState> = _searchState.asStateFlow()

    private val _cacheCleared = MutableStateFlow(demoCache.stats.value.totalUsedBytes == 0L)
    val cacheCleared: StateFlow<Boolean> = _cacheCleared.asStateFlow()

    private val _demoEmptyPreview = MutableStateFlow(DemoEmptyPreview.NONE)
    val demoEmptyPreview: StateFlow<DemoEmptyPreview> = _demoEmptyPreview.asStateFlow()
    private var baseMeta: LibraryMeta? = null

    private var metaJob: Job? = null
    private var galleryJob: Job? = null
    private var galleryMoreJob: Job? = null
    private var clipsJob: Job? = null
    private var clipsMoreJob: Job? = null
    private var searchJob: Job? = null
    private var lastRemoteSyncMs: Long? = null
    private var lastRemoteCacheStats: CacheStats? = null

    init {
        startMetaCollector()
        viewModelScope.launch {
            remoteRepository.state.collect { state -> applyRemoteState(state) }
        }
        reloadGallery()
        reloadClips()
        // 已保存连接（含离线 L0 缓存）自动刷新一次；离线失败由仓库保留缓存状态，不崩溃。
        if (remoteRepository.state.value.libraryId != null) {
            viewModelScope.launch {
                try {
                    remoteRepository.refresh()
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Throwable) {
                    // 错误已映射进 remoteState.error；保持当前缓存视图。
                }
            }
        }
    }

    private fun startMetaCollector() {
        metaJob?.cancel()
        val repo = activeRepository
        metaJob = viewModelScope.launch {
            repo.observeLibraryMeta().collect { meta ->
                if (activeRepository !== repo) return@collect
                baseMeta = meta
                publishMeta()
            }
        }
    }

    /** 远端状态变化 → 选择活动仓库（连接中保留旧视图；断连/无目录回演示库）+ 刷新列表/缓存角标。 */
    private fun applyRemoteState(state: RemoteRepoState) {
        val desiredRemote: Boolean? = when (state.status) {
            RemoteRepoStatus.CONNECTING -> null
            RemoteRepoStatus.DISCONNECTED -> false
            RemoteRepoStatus.ERROR -> state.itemCount > 0
            RemoteRepoStatus.CONNECTED_CATALOG,
            RemoteRepoStatus.CONNECTED_TREE_FALLBACK,
            RemoteRepoStatus.OFFLINE_CACHE,
            -> true
        }
        if (desiredRemote != null && desiredRemote != activeIsRemote) {
            switchRepository(remote = desiredRemote)
            lastRemoteSyncMs = state.lastSyncMs
            lastRemoteCacheStats = state.cacheStats
            // 设置页缓存卡读取 demoCache.stats，与远端共享同一 LocalCacheStore；切换后同步刷新为真实统计。
            if (state.cacheStats != null) demoCache.refresh()
            return
        }
        if (!activeIsRemote) return
        val syncChanged = state.lastSyncMs != null && state.lastSyncMs != lastRemoteSyncMs
        val statsChanged = state.cacheStats != lastRemoteCacheStats
        if (state.lastSyncMs != null) lastRemoteSyncMs = state.lastSyncMs
        lastRemoteCacheStats = state.cacheStats
        if (statsChanged && state.cacheStats != null) demoCache.refresh()
        if (syncChanged || statsChanged) {
            reloadGallery(quiet = true)
            reloadClips(quiet = true)
        }
    }

    private fun switchRepository(remote: Boolean) {
        activeIsRemote = remote
        activeRepository = if (remote) remoteRepository else demoRepository
        RemoteImageLoader.clear()
        baseMeta = null
        _meta.value = null
        startMetaCollector()
        _selectedClipId.value = null
        clearSearch()
        reloadGallery()
        reloadClips()
    }

    /** 空态预览：重建有效元数据计数与分页状态，演示数据本身不变。 */
    fun setDemoEmptyPreview(mode: DemoEmptyPreview) {
        if (_demoEmptyPreview.value == mode) return
        _demoEmptyPreview.value = mode
        publishMeta()
        reloadGallery()
        reloadClips()
    }

    private fun publishMeta() {
        val base = baseMeta ?: return
        _meta.value = if (activeIsRemote) {
            base
        } else {
            when (_demoEmptyPreview.value) {
                DemoEmptyPreview.NONE -> base
                DemoEmptyPreview.GALLERY -> base.copy(gallery = base.gallery.emptied())
                DemoEmptyPreview.CLIPS -> base.copy(clips = base.clips.emptied())
            }
        }
    }

    private fun ScopeFacets.emptied(): ScopeFacets = copy(
        folderCounts = folders.associate { it.id to 0 },
        tags = emptyList(),
        tagCounts = emptyMap(),
        counts = LibraryCounts(all = 0, inbox = 0, archived = 0, trashed = 0),
    )

    fun selectTab(tab: AppTab) {
        _selectedTab.value = tab
    }

    // ---------- 图库分页与筛选 ----------

    fun selectGalleryFilter(selection: FilterSelection) {
        val current = _galleryFilter.value
        if (current.selection == selection) return
        _galleryFilter.value = current.copy(selection = selection)
        reloadGallery()
    }

    fun setGalleryCacheFilter(cacheStates: Set<com.lzjin.fullfold.data.CacheState>) {
        val current = _galleryFilter.value
        if (current.cacheStates == cacheStates) return
        _galleryFilter.value = current.copy(cacheStates = cacheStates)
        reloadGallery()
    }

    fun loadMoreGallery() {
        val state = _gallery.value
        if (state.loading || state.loadingMore || !state.hasMore) return
        val filter = _galleryFilter.value
        val offset = state.shown
        val repo = activeRepository
        _gallery.update { it.copy(loadingMore = true) }
        galleryMoreJob?.cancel()
        galleryMoreJob = viewModelScope.launch {
            val page = repo.pageGallery(filter, offset = offset, limit = pageSize)
            if (_galleryFilter.value != filter || activeRepository !== repo) return@launch
            val current = _gallery.value
            val known = current.items.mapTo(HashSet()) { it.id }
            val merged = current.items + page.items.filter { it.id !in known }
            _gallery.value = current.copy(
                items = merged,
                total = page.total,
                loadingMore = false,
            )
        }
    }

    private fun reloadGallery(quiet: Boolean = false) {
        galleryJob?.cancel()
        galleryMoreJob?.cancel()
        val repo = activeRepository
        val filter = _galleryFilter.value
        val keepItems = quiet && _gallery.value.items.isNotEmpty()
        if (!keepItems) {
            _gallery.value = PagedListState(loading = true)
        }
        if (repo === demoRepository && _demoEmptyPreview.value == DemoEmptyPreview.GALLERY) {
            _gallery.value = PagedListState(loading = false)
            return
        }
        galleryJob = viewModelScope.launch {
            val page = repo.pageGallery(filter, offset = 0, limit = pageSize)
            if (_galleryFilter.value != filter || activeRepository !== repo) return@launch
            _gallery.value = PagedListState(
                items = page.items,
                total = page.total,
                loading = false,
            )
        }
    }

    // ---------- 剪藏分页与筛选 ----------

    fun selectClipFilter(selection: FilterSelection) {
        val current = _clipsFilter.value
        if (current.selection == selection) return
        _clipsFilter.value = current.copy(selection = selection)
        _selectedClipId.value = null
        reloadClips()
    }

    fun setClipCacheFilter(cacheStates: Set<com.lzjin.fullfold.data.CacheState>) {
        val current = _clipsFilter.value
        if (current.cacheStates == cacheStates) return
        _clipsFilter.value = current.copy(cacheStates = cacheStates)
        reloadClips()
    }

    fun loadMoreClips() {
        val state = _clips.value
        if (state.loading || state.loadingMore || !state.hasMore) return
        val filter = _clipsFilter.value
        val offset = state.shown
        val repo = activeRepository
        _clips.update { it.copy(loadingMore = true) }
        clipsMoreJob?.cancel()
        clipsMoreJob = viewModelScope.launch {
            val page = repo.pageClips(filter, offset = offset, limit = pageSize)
            if (_clipsFilter.value != filter || activeRepository !== repo) return@launch
            val current = _clips.value
            val known = current.items.mapTo(HashSet()) { it.id }
            val merged = current.items + page.items.filter { it.id !in known }
            _clips.value = current.copy(
                items = merged,
                total = page.total,
                loadingMore = false,
            )
            ensureSelectedClip(merged)
        }
    }

    private fun reloadClips(quiet: Boolean = false) {
        clipsJob?.cancel()
        clipsMoreJob?.cancel()
        val repo = activeRepository
        val filter = _clipsFilter.value
        val keepItems = quiet && _clips.value.items.isNotEmpty()
        if (!keepItems) {
            _clips.value = PagedListState(loading = true)
            _selectedClipId.value = null
        }
        if (repo === demoRepository && _demoEmptyPreview.value == DemoEmptyPreview.CLIPS) {
            _clips.value = PagedListState(loading = false)
            return
        }
        clipsJob = viewModelScope.launch {
            val page = repo.pageClips(filter, offset = 0, limit = pageSize)
            if (_clipsFilter.value != filter || activeRepository !== repo) return@launch
            _clips.value = PagedListState(
                items = page.items,
                total = page.total,
                loading = false,
            )
            ensureSelectedClip(page.items)
        }
    }

    private fun ensureSelectedClip(items: List<ClipSummary>) {
        val current = _selectedClipId.value
        if (current == null || items.none { it.id == current }) {
            _selectedClipId.value = items.firstOrNull()?.id
        }
    }

    fun selectClip(id: String) {
        _selectedClipId.value = id
    }

    fun openReader(clipId: String) {
        _selectedClipId.value = clipId
        _overlay.value = OverlayRoute.Reader(clipId)
    }

    // ---------- 详情与路由 ----------

    fun openViewer(items: List<GalleryItem>, index: Int) {
        if (items.isEmpty()) return
        val ids = items.map { it.id }
        _overlay.value = OverlayRoute.Viewer(
            itemIds = ids,
            startIndex = index.coerceIn(0, ids.lastIndex),
        )
    }

    fun closeOverlay() {
        _overlay.value = null
    }

    // ---------- 云同步流程（全屏覆盖层，本地模拟） ----------

    fun openConnectWelcome() {
        _overlay.value = OverlayRoute.ConnectWelcome
    }

    fun openChooseStorage() {
        _overlay.value = OverlayRoute.ChooseStorage
    }

    fun openProviderForm(provider: CloudProvider) {
        val connected = cloudSync.state.value.isConnected
        _overlay.value = OverlayRoute.ProviderForm(provider = provider, changing = connected)
    }

    fun openChangeStorage() {
        _overlay.value = OverlayRoute.ChooseStorage
    }

    fun openCloudflareDeploy() {
        val connected = cloudSync.state.value.isConnected
        _overlay.value = OverlayRoute.CloudflareDeploy(changing = connected)
    }

    fun openCredentialUpdate() {
        val provider = cloudSync.state.value.connection?.provider ?: return
        _overlay.value = OverlayRoute.ProviderForm(
            provider = provider,
            changing = false,
            updatingCredentials = true,
        )
    }

    fun openDisconnectConfirm() {
        if (!cloudSync.state.value.isConnected) return
        _overlay.value = OverlayRoute.DisconnectConfirm
    }

    /** 表单保存：首次连接/更换存储 → 首次同步进度页。 */
    fun connectProvider(provider: CloudProvider) {
        cloudSync.connect(provider)
        _overlay.value = OverlayRoute.FirstSync
    }

    /** 凭据失效后更新凭据保存成功 → 回到设置并恢复已同步。 */
    fun completeCredentialUpdate(provider: CloudProvider) {
        cloudSync.completeCredentialUpdate(provider)
        _overlay.value = null
    }

    /** 断开确认：清除连接回未连接，关闭覆盖层回设置。 */
    fun confirmDisconnect() {
        cloudSync.disconnect()
        _overlay.value = null
    }

    // ---------- FFI 只读链路（预集成，本地测试服务） ----------

    fun openFfiReadOnly() {
        _overlay.value = OverlayRoute.FfiReadOnly
    }

    fun closeFfiReadOnly() {
        ffiReadOnly.onLeave()
        _overlay.value = null
    }

    fun ffiReadCatalog() = ffiReadOnly.loadCatalog()

    fun ffiLoadNextPage() = ffiReadOnly.loadNextPage()

    fun ffiSelectItem(itemId: String) = ffiReadOnly.selectItem(itemId)

    fun ffiOpenMedia(destDir: String) = ffiReadOnly.openSelectedMedia(destDir)

    fun ffiTimeoutTest() = ffiReadOnly.runTimeoutTest()

    fun ffiCancelTest() = ffiReadOnly.runCancelTest()

    fun ffiErrorTest() = ffiReadOnly.runErrorTest()

    fun ffiClearLog() = ffiReadOnly.clearLog()

    fun syncNow() = cloudSync.syncNow()

    fun recheckSync() = cloudSync.recheck()

    fun setDemoSyncStatus(status: SyncStatus) = cloudSync.setDemoStatus(status)

    fun startDeploy() = cloudSync.startDeploy()

    fun pauseDeploy() = cloudSync.pauseDeploy()

    fun resumeDeploy() = cloudSync.resumeDeploy()

    fun retryDeploy() = cloudSync.retryDeploy()

    fun setDeploySimulateFailure(fail: Boolean) = cloudSync.setDeploySimulateFailure(fail)

    fun exitDeploy() = cloudSync.exitDeploy()

    /** 部署向导成功页「配对并同步」：等价于 Cloudflare 表单保存成功。 */
    fun pairCloudflareAndSync() {
        cloudSync.connect(CloudProvider.CLOUDFLARE)
        _overlay.value = OverlayRoute.FirstSync
    }

    /** 首次同步页离开：进度由控制器继续。 */
    fun leaveFirstSync(openGallery: Boolean) {
        if (openGallery) _selectedTab.value = AppTab.GALLERY
        _overlay.value = null
    }

    /** 返回键：先关最顶层详情/流程，再从其他一级页回到剪藏（默认落地页）；在剪藏根页返回 false 交给系统。 */
    fun handleBack(): Boolean {
        val current = _overlay.value
        if (current != null) {
            when (current) {
                is OverlayRoute.Viewer, is OverlayRoute.Reader,
                is OverlayRoute.ConnectWelcome,
                is OverlayRoute.FirstSync,
                is OverlayRoute.DisconnectConfirm,
                -> _overlay.value = null

                is OverlayRoute.ChooseStorage -> {
                    _overlay.value = if (cloudSync.state.value.isConnected) {
                        null
                    } else {
                        OverlayRoute.ConnectWelcome
                    }
                }

                is OverlayRoute.ProviderForm -> {
                    _overlay.value = if (current.updatingCredentials) {
                        null
                    } else {
                        OverlayRoute.ChooseStorage
                    }
                }

                is OverlayRoute.CloudflareDeploy -> {
                    cloudSync.exitDeploy()
                    _overlay.value = OverlayRoute.ProviderForm(
                        provider = CloudProvider.CLOUDFLARE,
                        changing = current.changing,
                    )
                }

                is OverlayRoute.FfiReadOnly -> {
                    ffiReadOnly.onLeave()
                    _overlay.value = null
                }
            }
            return true
        }
        if (_selectedTab.value != AppTab.CLIPS) {
            _selectedTab.value = AppTab.CLIPS
            return true
        }
        return false
    }

    suspend fun loadGalleryItem(id: String): GalleryItem? = activeRepository.galleryItem(id)

    suspend fun loadClip(id: String): ClipArticle? = activeRepository.clip(id)

    // ---------- 远程只读目录（Worker，M3） ----------

    /** 配对并连接 Worker → 拉取目录；成功后由 remoteState 驱动切到远端仓库。 */
    fun remoteConnect(baseUrl: String, code: String, label: String?) {
        if (remoteState.value.busy) return
        viewModelScope.launch {
            remoteRepository.connect(
                baseUrl = baseUrl.trim(),
                code = code.trim(),
                label = label?.trim()?.takeIf { it.isNotEmpty() },
            )
        }
    }

    /** 断开：清保存的连接/凭据并关会话，回到演示库（演示数据与缓存不受影响）。 */
    fun remoteDisconnect() {
        remoteRepository.cancel()
        viewModelScope.launch { remoteRepository.disconnect() }
    }

    /** 显式刷新远端目录（不自动轮询）。 */
    fun remoteRefresh() {
        if (remoteState.value.busy) return
        viewModelScope.launch { remoteRepository.refresh() }
    }

    /** 协作式取消在途连接/目录/预览请求。 */
    fun remoteCancel() = remoteRepository.cancel()

    /** 远端预览字节桥（供 AssetImage 经 LocalRemotePreviewProvider 调用）：L2 命中不联网，失败返回 null。 */
    suspend fun loadRemotePreview(uri: String): ByteArray? = remoteRepository.previewBytesByUri(uri)

    // ---------- 搜索（仅已同步元数据） ----------

    fun updateSearchQuery(query: String) {
        val previous = _searchState.value
        val blank = query.isBlank()
        _searchState.value = previous.copy(
            query = query,
            loading = !blank,
            results = if (blank) null else previous.results?.takeIf { it.query == query.trim() },
        )
        runSearch(query, previous.scope)
    }

    fun updateSearchScope(scope: SearchScope) {
        val previous = _searchState.value
        if (previous.scope == scope) return
        _searchState.value = previous.copy(
            scope = scope,
            loading = previous.query.isNotBlank(),
            results = if (previous.query.isBlank()) null else previous.results,
        )
        runSearch(previous.query, scope)
    }

    fun searchFromSuggestion(keyword: String) {
        selectTab(AppTab.SEARCH)
        updateSearchQuery(keyword)
    }

    fun clearSearch() {
        searchJob?.cancel()
        _searchState.value = SearchUiState(scope = _searchState.value.scope)
    }

    private fun runSearch(query: String, scope: SearchScope) {
        searchJob?.cancel()
        if (query.isBlank()) {
            _searchState.update { it.copy(loading = false, results = null) }
            return
        }
        val expectedQuery = query.trim()
        val repo = activeRepository
        searchJob = viewModelScope.launch {
            val result: SearchResults = repo.search(query, scope)
            val latest = _searchState.value
            if (activeRepository === repo &&
                latest.query.trim() == expectedQuery && latest.scope == scope
            ) {
                _searchState.value = latest.copy(results = result, loading = false)
            }
        }
    }

    /** 清理演示缓存：清 L1 元数据与 L2 媒体（保留 L0 目录索引），列表/状态角标重新按缓存推导。 */
    fun clearDemoCache() {
        DemoImageLoader.clear()
        demoCache.clearMetadataAndMedia()
        _cacheCleared.value = demoCache.stats.value.totalUsedBytes == 0L
        remoteRepository.refreshCacheStats()
        reloadGallery()
        reloadClips()
    }

    // ---------- 应用内手动检查更新（仅用户点击时联网） ----------

    fun updateCheck() = updateManager.checkForUpdates()

    fun updateDownload() = updateManager.downloadUpdate()

    fun updateCancelDownload() = updateManager.cancelDownload()

    fun updateInstall() = updateManager.requestInstall()

    fun updateOpenPermissionSettings() = updateManager.openInstallPermissionSettings()

    fun updateOnResumed() = updateManager.onAppResumed()

    fun updateOnPageLeft() = updateManager.onPageLeft()

    override fun onCleared() {
        metaJob?.cancel()
        ffiReadOnly.dispose()
        remoteRepository.close()
        updateManager.cancel()
        super.onCleared()
    }
}
