package com.lzjin.fullfold

import com.lzjin.fullfold.data.CloudProvider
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

    /** 首次连接欢迎页。 */
    data object ConnectWelcome : OverlayRoute

    /** 选择存储：未连接为首次接入，已连接为更换存储。 */
    data object ChooseStorage : OverlayRoute

    /** 存储表单：changing 表示更换存储，updatingCredentials 表示凭据失效后更新。 */
    data class ProviderForm(
        val provider: CloudProvider,
        val changing: Boolean = false,
        val updatingCredentials: Boolean = false,
    ) : OverlayRoute

    /** Cloudflare 一键自部署向导。 */
    data class CloudflareDeploy(val changing: Boolean = false) : OverlayRoute

    /** 首次同步进度页。 */
    data object FirstSync : OverlayRoute

    /** 断开连接确认页。 */
    data object DisconnectConfirm : OverlayRoute

    /** FFI 只读链路（预集成）：仅连接本机只读测试服务，不访问真实云端。 */
    data object FfiReadOnly : OverlayRoute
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
