package com.lzjin.fullfold.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.composables.icons.lucide.Archive
import com.composables.icons.lucide.BookOpen
import com.composables.icons.lucide.Folder
import com.composables.icons.lucide.Inbox
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Search
import com.composables.icons.lucide.Tag
import com.composables.icons.lucide.Trash2
import com.lzjin.fullfold.PagedListState
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.ClipFilter
import com.lzjin.fullfold.data.ClipSummary
import com.lzjin.fullfold.data.CloudSyncState
import com.lzjin.fullfold.data.FilterSelection
import com.lzjin.fullfold.data.LibraryMeta
import com.lzjin.fullfold.data.StatusView
import com.lzjin.fullfold.data.remote.RemoteRepoState
import com.lzjin.fullfold.ui.components.ClipCard
import com.lzjin.fullfold.ui.components.EmptyState
import com.lzjin.fullfold.ui.components.IconActionButton
import com.lzjin.fullfold.ui.components.LoadingState
import com.lzjin.fullfold.ui.components.PagerFooter
import com.lzjin.fullfold.ui.components.ReadOnlyTrashNotice
import com.lzjin.fullfold.ui.components.TopBar
import com.lzjin.fullfold.ui.sync.HomeSyncBanner
import com.lzjin.fullfold.ui.theme.FullfoldTheme

private data class ClipEmptyCopy(
    val icon: ImageVector,
    val title: String,
    val body: String,
    val showReset: Boolean,
)

/**
 * 剪藏页：手机为全宽列表 + 全屏阅读；平板宽屏为左列表 342dp + 右阅读分栏（v3 版式）。
 */
@Composable
fun ClipsScreen(
    wideLayout: Boolean,
    syncState: CloudSyncState,
    remoteState: RemoteRepoState,
    state: PagedListState<ClipSummary>,
    meta: LibraryMeta?,
    filter: ClipFilter,
    selectedClipId: String?,
    onSelectFilter: (FilterSelection) -> Unit,
    onLoadMore: () -> Unit,
    onOpenClip: (String) -> Unit,
    onSelectClip: (String) -> Unit,
    onOpenSearch: () -> Unit,
    reader: @Composable (String) -> Unit,
) {
    val colors = FullfoldTheme.colors
    if (!wideLayout) {
        ClipListPane(
            syncState = syncState,
            remoteState = remoteState,
            state = state,
            meta = meta,
            filter = filter,
            selectedClipId = null,
            showInlineFilters = true,
            paneWidth = null,
            onSelectFilter = onSelectFilter,
            onLoadMore = onLoadMore,
            onClipClick = onOpenClip,
            onOpenSearch = onOpenSearch,
            modifier = Modifier.fillMaxSize(),
        )
        return
    }

    Row(modifier = Modifier.fillMaxSize()) {
        ClipListPane(
            syncState = syncState,
            remoteState = remoteState,
            state = state,
            meta = meta,
            filter = filter,
            selectedClipId = selectedClipId,
            showInlineFilters = false,
            paneWidth = 342.dp,
            onSelectFilter = onSelectFilter,
            onLoadMore = onLoadMore,
            onClipClick = onSelectClip,
            onOpenSearch = onOpenSearch,
            modifier = Modifier
                .width(342.dp)
                .fillMaxHeight(),
        )
        Box(
            modifier = Modifier
                .width(1.dp)
                .fillMaxHeight()
                .background(colors.divider),
        )
        Box(
            modifier = Modifier
                .weight(1f)
                .fillMaxHeight(),
        ) {
            if (selectedClipId != null) {
                reader(selectedClipId)
            } else {
                EmptyState(
                    icon = Lucide.BookOpen,
                    title = stringResource(R.string.clips_select_hint_title),
                    body = stringResource(R.string.clips_select_hint_body),
                    modifier = Modifier.align(Alignment.Center),
                )
            }
        }
    }
}

@Composable
private fun ClipListPane(
    syncState: CloudSyncState,
    remoteState: RemoteRepoState,
    state: PagedListState<ClipSummary>,
    meta: LibraryMeta?,
    filter: ClipFilter,
    selectedClipId: String?,
    showInlineFilters: Boolean,
    paneWidth: Dp?,
    onSelectFilter: (FilterSelection) -> Unit,
    onLoadMore: () -> Unit,
    onClipClick: (String) -> Unit,
    onOpenSearch: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = FullfoldTheme.colors
    var filterPanelOpen by rememberSaveable { mutableStateOf(false) }

    if (filterPanelOpen) {
        FilterPanel(
            facets = meta?.clips,
            selection = filter.selection,
            onSelect = onSelectFilter,
            onDismiss = { filterPanelOpen = false },
            remoteState = remoteState,
        )
        return
    }

    val facets = meta?.clips
    val listHorizontal: Dp = if (paneWidth != null) 12.dp else 16.dp
    BoxWithPaneWidth(
        paneWidth = paneWidth,
        modifier = modifier.background(colors.background),
    ) {
        Column(modifier = Modifier.fillMaxSize()) {
            TopBar(
                title = stringResource(R.string.clips_title),
                countText = stringResource(R.string.clips_count, state.total),
                horizontalPadding = if (paneWidth != null) 16.dp else 18.dp,
                actions = {
                    IconActionButton(
                        icon = Lucide.Search,
                        contentDescription = stringResource(R.string.tab_search),
                        onClick = onOpenSearch,
                        size = 40.dp,
                        iconSize = 20.dp,
                        background = Color.Transparent,
                        tint = colors.textPrimary,
                    )
                },
            )

            HomeSyncBanner(
                state = syncState,
                modifier = Modifier.padding(
                    start = listHorizontal,
                    end = listHorizontal,
                    top = 4.dp,
                    bottom = 2.dp,
                ),
            )

            if (showInlineFilters) {
                TextTabs(
                    tabs = statusTabs(facets?.counts),
                    selectedKey = selectionStatusKey(filter.selection),
                    onSelect = { key ->
                        onSelectFilter(FilterSelection.Status(statusViewOfKey(key)))
                    },
                    modifier = Modifier.padding(horizontal = 12.dp),
                    trailing = {
                        FilterTool(
                            active = filter.selection != FilterSelection.Status(StatusView.ALL),
                            onClick = { filterPanelOpen = true },
                        )
                    },
                )
            }

            if (filter.selection == FilterSelection.Trash) {
                ReadOnlyTrashNotice(
                    text = stringResource(R.string.trash_readonly_notice),
                    modifier = Modifier.padding(
                        start = listHorizontal,
                        end = listHorizontal,
                        top = 8.dp,
                        bottom = 2.dp,
                    ),
                )
            }

            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f),
            ) {
                val clips = state.items
                when {
                    state.loading && clips.isEmpty() -> LoadingState(
                        modifier = Modifier
                            .align(Alignment.Center)
                            .padding(top = 48.dp),
                    )

                    clips.isEmpty() -> {
                        val folderName = facets?.folders?.firstOrNull {
                            it.id == (filter.selection as? FilterSelection.Folder)?.folderId
                        }?.name.orEmpty()
                        val copy = clipEmptyCopyFor(
                            selection = filter.selection,
                            folderName = folderName,
                            wholeLibraryEmpty = meta?.clips?.counts?.all == 0,
                        )
                        EmptyState(
                            icon = copy.icon,
                            title = copy.title,
                            body = copy.body,
                            actionLabel = if (copy.showReset) {
                                stringResource(R.string.filter_reset_all)
                            } else {
                                null
                            },
                            onAction = if (copy.showReset) {
                                { onSelectFilter(FilterSelection.Status(StatusView.ALL)) }
                            } else {
                                null
                            },
                            modifier = Modifier.align(Alignment.Center),
                        )
                    }

                    else -> LazyColumn(
                        state = rememberLazyListState(),
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(
                            start = listHorizontal,
                            end = listHorizontal,
                            top = 8.dp,
                            bottom = 36.dp,
                        ),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        itemsIndexed(
                            items = clips,
                            key = { _, clip -> clip.id },
                        ) { _, clip ->
                            ClipCard(
                                clip = clip,
                                onClick = { onClipClick(clip.id) },
                                selected = clip.id == selectedClipId,
                                coverWidth = if (paneWidth != null) 82.dp else 90.dp,
                                coverHeight = if (paneWidth != null) 91.dp else 94.dp,
                            )
                        }
                        item(key = "clips_pager") {
                            PagerFooter(
                                shown = state.shown,
                                total = state.total,
                                loadingMore = state.loadingMore,
                                onLoadMore = onLoadMore,
                            )
                        }
                    }
                }
            }
        }
    }
}

/** 分栏模式下固定宽度容器；全宽模式直接 fillMaxSize。 */
@Composable
private fun BoxWithPaneWidth(
    paneWidth: Dp?,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    Box(modifier = if (paneWidth != null) modifier.width(paneWidth) else modifier.fillMaxSize()) {
        content()
    }
}

@Composable
private fun clipEmptyCopyFor(
    selection: FilterSelection,
    folderName: String,
    wholeLibraryEmpty: Boolean,
): ClipEmptyCopy {
    val syncBody = stringResource(R.string.empty_state_sync_body)
    return when (selection) {
        is FilterSelection.Status -> when (selection.view) {
            StatusView.INBOX -> ClipEmptyCopy(
                icon = Lucide.Inbox,
                title = stringResource(R.string.clips_empty_inbox_title),
                body = if (wholeLibraryEmpty) syncBody else "",
                showReset = false,
            )

            StatusView.ALL -> ClipEmptyCopy(
                icon = Lucide.BookOpen,
                title = stringResource(R.string.clips_empty_all_title),
                body = syncBody,
                showReset = false,
            )

            StatusView.ARCHIVE -> ClipEmptyCopy(
                icon = Lucide.Archive,
                title = stringResource(R.string.clips_empty_archive_title),
                body = if (wholeLibraryEmpty) syncBody else "",
                showReset = false,
            )
        }

        is FilterSelection.Folder -> ClipEmptyCopy(
            icon = Lucide.Folder,
            title = stringResource(R.string.empty_filter_title, folderName),
            body = if (wholeLibraryEmpty) syncBody else "",
            showReset = !wholeLibraryEmpty,
        )

        is FilterSelection.Tag -> ClipEmptyCopy(
            icon = Lucide.Tag,
            title = stringResource(R.string.empty_filter_title, selection.tag),
            body = if (wholeLibraryEmpty) syncBody else "",
            showReset = !wholeLibraryEmpty,
        )

        FilterSelection.Trash -> ClipEmptyCopy(
            icon = Lucide.Trash2,
            title = stringResource(R.string.clips_empty_trash_title),
            body = "",
            showReset = false,
        )
    }
}
