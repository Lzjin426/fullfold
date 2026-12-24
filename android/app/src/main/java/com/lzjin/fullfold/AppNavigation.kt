package com.lzjin.fullfold

import com.lzjin.fullfold.data.SearchResults
import com.lzjin.fullfold.data.SearchScope

/** 手机底栏与平板侧栏的四个一级页面。 */
enum class AppTab { GALLERY, CLIPS, SEARCH, SETTINGS }

/** 覆盖在一级页面上方的全屏详情路由；手写返回栈，避免引入导航框架。 */
sealed interface OverlayRoute {
    data class Viewer(val itemIds: List<String>, val startIndex: Int) : OverlayRoute

    data class Reader(val clipId: String) : OverlayRoute
}

data class SearchUiState(
    val query: String = "",
    val scope: SearchScope = SearchScope.ALL,
    val loading: Boolean = false,
    val results: SearchResults? = null,
)
