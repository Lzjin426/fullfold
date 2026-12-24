package com.lzjin.fullfold

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.lzjin.fullfold.data.ClipArticle
import com.lzjin.fullfold.data.ClipSummary
import com.lzjin.fullfold.data.DemoImageLoader
import com.lzjin.fullfold.data.DemoLibraryRepository
import com.lzjin.fullfold.data.GalleryFilter
import com.lzjin.fullfold.data.GalleryItem
import com.lzjin.fullfold.data.GalleryStats
import com.lzjin.fullfold.data.LibraryMeta
import com.lzjin.fullfold.data.LibraryRepository
import com.lzjin.fullfold.data.SearchResults
import com.lzjin.fullfold.data.SearchScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * 单 Activity 的状态持有者：一级 Tab、筛选、搜索、全屏路由与演示缓存状态。
 * 数据读取统一走 [LibraryRepository]，不直接接触演示数据实现。
 */
class MainViewModel : ViewModel() {

    private val repository: LibraryRepository = DemoLibraryRepository()

    private val _selectedTab = MutableStateFlow(AppTab.GALLERY)
    val selectedTab: StateFlow<AppTab> = _selectedTab.asStateFlow()

    private val _overlay = MutableStateFlow<OverlayRoute?>(null)
    val overlay: StateFlow<OverlayRoute?> = _overlay.asStateFlow()

    private val _galleryFilter = MutableStateFlow(GalleryFilter())
    val galleryFilter: StateFlow<GalleryFilter> = _galleryFilter.asStateFlow()

    private val _galleryItems = MutableStateFlow<List<GalleryItem>?>(null)
    val galleryItems: StateFlow<List<GalleryItem>?> = _galleryItems.asStateFlow()

    private val _galleryStats = MutableStateFlow<GalleryStats?>(null)
    val galleryStats: StateFlow<GalleryStats?> = _galleryStats.asStateFlow()

    private val _meta = MutableStateFlow<LibraryMeta?>(null)
    val meta: StateFlow<LibraryMeta?> = _meta.asStateFlow()

    private val _clips = MutableStateFlow<List<ClipSummary>?>(null)
    val clips: StateFlow<List<ClipSummary>?> = _clips.asStateFlow()

    private val _searchState = MutableStateFlow(SearchUiState())
    val searchState: StateFlow<SearchUiState> = _searchState.asStateFlow()

    private val _cacheCleared = MutableStateFlow(false)
    val cacheCleared: StateFlow<Boolean> = _cacheCleared.asStateFlow()

    private var galleryJob: Job? = null
    private var searchJob: Job? = null

    init {
        viewModelScope.launch {
            repository.observeGalleryStats().collect { _galleryStats.value = it }
        }
        viewModelScope.launch {
            repository.observeLibraryMeta().collect { _meta.value = it }
        }
        viewModelScope.launch {
            repository.observeClips().collect { _clips.value = it }
        }
        collectGallery(_galleryFilter.value)
    }

    private fun collectGallery(filter: GalleryFilter) {
        galleryJob?.cancel()
        galleryJob = viewModelScope.launch {
            repository.observeGallery(filter).collect { items ->
                _galleryItems.value = items
            }
        }
    }

    private fun applyGalleryFilter(filter: GalleryFilter) {
        if (_galleryFilter.value == filter) return
        _galleryFilter.value = filter
        collectGallery(filter)
    }

    fun selectTab(tab: AppTab) {
        _selectedTab.value = tab
    }

    fun selectAllGallery() = applyGalleryFilter(_galleryFilter.value.copy(folderId = null, favoriteOnly = false))

    fun toggleFavoritesFilter() {
        val current = _galleryFilter.value
        applyGalleryFilter(
            if (current.favoriteOnly) {
                current.copy(favoriteOnly = false)
            } else {
                current.copy(folderId = null, favoriteOnly = true)
            },
        )
    }

    fun toggleGalleryFolder(folderId: String) {
        val current = _galleryFilter.value
        applyGalleryFilter(
            if (current.folderId == folderId) {
                current.copy(folderId = null)
            } else {
                current.copy(folderId = folderId, favoriteOnly = false)
            },
        )
    }

    fun toggleGalleryTag(tag: String) {
        val current = _galleryFilter.value
        val nextTags = if (tag in current.tags) current.tags - tag else current.tags + tag
        applyGalleryFilter(current.copy(tags = nextTags))
    }

    fun clearGalleryTags() {
        applyGalleryFilter(_galleryFilter.value.copy(tags = emptySet()))
    }

    fun clearGalleryFilter() {
        applyGalleryFilter(GalleryFilter())
    }

    fun openViewer(items: List<GalleryItem>, index: Int) {
        if (items.isEmpty()) return
        val ids = items.map { it.id }
        _overlay.value = OverlayRoute.Viewer(
            itemIds = ids,
            startIndex = index.coerceIn(0, ids.lastIndex),
        )
    }

    fun openReader(clipId: String) {
        _overlay.value = OverlayRoute.Reader(clipId)
    }

    fun closeOverlay() {
        _overlay.value = null
    }

    /** 返回键：先关最顶层详情，再从其他一级页回到图库；在图库根页返回 false 交给系统。 */
    fun handleBack(): Boolean {
        if (_overlay.value != null) {
            closeOverlay()
            return true
        }
        if (_selectedTab.value != AppTab.GALLERY) {
            _selectedTab.value = AppTab.GALLERY
            return true
        }
        return false
    }

    suspend fun loadGalleryItem(id: String): GalleryItem? = repository.galleryItem(id)

    suspend fun loadClip(id: String): ClipArticle? = repository.clip(id)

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
