package com.lzjin.fullfold.ui

import com.lzjin.fullfold.data.remote.RemoteRepoState
import com.lzjin.fullfold.data.remote.RemoteRepoStatus

/** 当前 UI 应呈现的库形态：随包演示库，或已连接/离线缓存的远程只读库。 */
enum class LibraryPresentation { DEMO, REMOTE }

/** 侧栏底部同步状态：演示未连接、远程已连接、远程离线缓存。 */
enum class SidebarSyncStatus { UNLINKED, REMOTE_CONNECTED, REMOTE_OFFLINE }

/** 设置页显隐与文案取向（纯数据，便于 JVM 单测）。 */
data class SettingsPresentation(
    val library: LibraryPresentation,
    val showDemoCard: Boolean,
    val showCloudSync: Boolean,
    val useRemoteCopy: Boolean,
) {
    val isRemote: Boolean
        get() = library == LibraryPresentation.REMOTE
}

/** 侧栏显隐与文案取向（纯数据，便于 JVM 单测）。 */
data class SidebarPresentation(
    val library: LibraryPresentation,
    val syncStatus: SidebarSyncStatus,
) {
    val isRemote: Boolean
        get() = library == LibraryPresentation.REMOTE
}

/**
 * 远端是否应按「已连接视图」展示：CONNECTED_CATALOG / CONNECTED_TREE_FALLBACK / OFFLINE_CACHE，
 * 以及离线重试时仓库先置 CONNECTING 但目录条目仍在（避免瞬间闪回连接表单或演示卡）。
 * 与设置页远程卡共用同一判定，保证卡、侧栏、胶囊不打架。
 */
fun RemoteRepoState.showsRemoteConnectedUi(): Boolean =
    connected || (status == RemoteRepoStatus.CONNECTING && itemCount > 0)

/** 远端当前是否以离线缓存视图展示（OFFLINE_CACHE，或离线重试中仍带缓存标记）。 */
fun RemoteRepoState?.showsRemoteOffline(): Boolean {
    if (this == null || !showsRemoteConnectedUi()) return false
    return status == RemoteRepoStatus.OFFLINE_CACHE ||
        (status == RemoteRepoStatus.CONNECTING && loadedFromCache)
}

fun libraryPresentationOf(state: RemoteRepoState?): LibraryPresentation =
    if (state != null && state.showsRemoteConnectedUi()) LibraryPresentation.REMOTE else LibraryPresentation.DEMO

fun settingsPresentationOf(state: RemoteRepoState?): SettingsPresentation {
    val remote = libraryPresentationOf(state) == LibraryPresentation.REMOTE
    return SettingsPresentation(
        library = if (remote) LibraryPresentation.REMOTE else LibraryPresentation.DEMO,
        showDemoCard = !remote,
        showCloudSync = !remote,
        useRemoteCopy = remote,
    )
}

fun sidebarPresentationOf(state: RemoteRepoState?): SidebarPresentation {
    val remote = libraryPresentationOf(state) == LibraryPresentation.REMOTE
    val syncStatus = when {
        !remote -> SidebarSyncStatus.UNLINKED
        state?.showsRemoteOffline() == true -> SidebarSyncStatus.REMOTE_OFFLINE
        else -> SidebarSyncStatus.REMOTE_CONNECTED
    }
    return SidebarPresentation(
        library = if (remote) LibraryPresentation.REMOTE else LibraryPresentation.DEMO,
        syncStatus = syncStatus,
    )
}

/** 文章封面仅在存在真实资源路径时渲染；远端 catalog 文章无 preview 时直接跳过占位块。 */
fun shouldShowArticleCover(coverAsset: String): Boolean = coverAsset.isNotBlank()

/** 远端目录文章没有阅读时长（0）；无有效分钟数时不展示「约 0 分钟」。 */
fun shouldShowReadingMinutes(readingMinutes: Int): Boolean = readingMinutes > 0
