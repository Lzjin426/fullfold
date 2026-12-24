package com.lzjin.fullfold

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.lzjin.fullfold.data.ClipArticle
import com.lzjin.fullfold.data.ClipFilter
import com.lzjin.fullfold.data.ClipSummary
import com.lzjin.fullfold.data.DemoImageLoader
import com.lzjin.fullfold.data.DemoLibraryRepository
import com.lzjin.fullfold.data.FilterSelection
import com.lzjin.fullfold.data.GalleryFilter
import com.lzjin.fullfold.data.GalleryItem
import com.lzjin.fullfold.data.LibraryMeta
import com.lzjin.fullfold.data.LibraryRepository
import com.lzjin.fullfold.data.SearchResults
import com.lzjin.fullfold.data.SearchScope
import com.lzjin.fullfold.data.StatusView
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * 单 Activity 的状态持有者：一级 Tab、图库/剪藏筛选与分页、搜索、全屏路由与演示缓存状态。
 * 数据读取统一走 [LibraryRepository]，不直接接触演示数据实现。
 */
class MainViewModel : ViewModel() {

    private val repository: LibraryRepository = DemoLibraryRepository()
    private val pageSize: Int = LibraryRepository.DEFAULT_PAGE_SIZE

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

    private val _cacheCleared = MutableStateFlow(false)
    val cacheCleared: StateFlow<Boolean> = _cacheCleared.asStateFlow()

    private var galleryJob: Job? = null
    private var galleryMoreJob: Job? = null
    private var clipsJob: Job? = null
    private var clipsMoreJob: Job? = null
    private var searchJob: Job? = null

    init {
        viewModelScope.launch {
            repository.observeLibraryMeta().collect { _meta.value = it }
        }
        reloadGallery()
        reloadClips()
    }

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
        _gallery.update { it.copy(loadingMore = true) }
        galleryMoreJob?.cancel()
        galleryMoreJob = viewModelScope.launch {
            val page = repository.pageGallery(filter, offset = offset, limit = pageSize)
            if (_galleryFilter.value != filter) return@launch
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

    private fun reloadGallery() {
        galleryJob?.cancel()
        galleryMoreJob?.cancel()
        val filter = _galleryFilter.value
        _gallery.value = PagedListState(loading = true)
        galleryJob = viewModelScope.launch {
            val page = repository.pageGallery(filter, offset = 0, limit = pageSize)
            if (_galleryFilter.value != filter) return@launch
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
        _clips.update { it.copy(loadingMore = true) }
        clipsMoreJob?.cancel()
        clipsMoreJob = viewModelScope.launch {
            val page = repository.pageClips(filter, offset = offset, limit = pageSize)
            if (_clipsFilter.value != filter) return@launch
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

    private fun reloadClips() {
        clipsJob?.cancel()
        clipsMoreJob?.cancel()
        val filter = _clipsFilter.value
        _clips.value = PagedListState(loading = true)
        _selectedClipId.value = null
        clipsJob = viewModelScope.launch {
            val page = repository.pageClips(filter, offset = 0, limit = pageSize)
            if (_clipsFilter.value != filter) return@launch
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

    /** 返回键：先关最顶层详情，再从其他一级页回到剪藏（默认落地页）；在剪藏根页返回 false 交给系统。 */
    fun handleBack(): Boolean {
        if (_overlay.value != null) {
            closeOverlay()
            return true
        }
        if (_selectedTab.value != AppTab.CLIPS) {
            _selectedTab.value = AppTab.CLIPS
            return true
        }
        return false
    }

    suspend fun loadGalleryItem(id: String): GalleryItem? = repository.galleryItem(id)

    suspend fun loadClip(id: String): ClipArticle? = repository.clip(id)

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
        searchJob = viewModelScope.launch {
            val result: SearchResults = repository.search(query, scope)
            val latest = _searchState.value
            if (latest.query.trim() == expectedQuery && latest.scope == scope) {
                _searchState.value = latest.copy(results = result, loading = false)
            }
        }
    }

    fun clearDemoCache() {
        DemoImageLoader.clear()
        _cacheCleared.value = true
    }
}
