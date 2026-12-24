package com.lzjin.fullfold

import com.lzjin.fullfold.data.SearchResults
import com.lzjin.fullfold.data.SearchScope

/**
 * 一级页面：手机底栏与平板侧栏统一按「剪藏 → 图库 → 搜索 → 设置」排序，
 * 默认落地页为剪藏（剪藏优先于图库）。
 */
enum class AppTab { CLIPS, GALLERY, SEARCH, SETTINGS }

/** 覆盖在一级页面上方的全屏详情路由；手写返回栈，避免引入导航框架。 */
sealed interface OverlayRoute {
    data class Viewer(val itemIds: List<String>, val startIndex: Int) : OverlayRoute

    data class Reader(val clipId: String) : OverlayRoute
}

/** 分页列表界面状态：只追加数据层返回的页，不在界面层重新排序或过滤。 */
data class PagedListState<T>(
    val items: List<T> = emptyList(),
    val total: Int = 0,
    val loading: Boolean = true,
    val loadingMore: Boolean = false,
) {
    val shown: Int
        get() = items.size

    val hasMore: Boolean
        get() = items.size < total
}

data class SearchUiState(
    val query: String = "",
    val scope: SearchScope = SearchScope.ALL,
    val loading: Boolean = false,
    val results: SearchResults? = null,
)
