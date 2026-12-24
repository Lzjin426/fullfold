package com.lzjin.fullfold.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.staggeredgrid.LazyVerticalStaggeredGrid
import androidx.compose.foundation.lazy.staggeredgrid.StaggeredGridCells
import androidx.compose.foundation.lazy.staggeredgrid.StaggeredGridItemSpan
import androidx.compose.foundation.lazy.staggeredgrid.itemsIndexed
import androidx.compose.foundation.lazy.staggeredgrid.rememberLazyStaggeredGridState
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
import com.composables.icons.lucide.Folder
import com.composables.icons.lucide.Grid2x2
import com.composables.icons.lucide.Grid3x3
import com.composables.icons.lucide.Images
import com.composables.icons.lucide.Inbox
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Search
import com.composables.icons.lucide.Tag
import com.composables.icons.lucide.Trash2
import com.lzjin.fullfold.PagedListState
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.CloudSyncState
import com.lzjin.fullfold.data.FilterSelection
import com.lzjin.fullfold.data.GalleryFilter
import com.lzjin.fullfold.data.GalleryItem
import com.lzjin.fullfold.data.LibraryMeta
import com.lzjin.fullfold.data.StatusView
import com.lzjin.fullfold.data.remote.RemoteRepoState
import com.lzjin.fullfold.ui.components.EmptyState
import com.lzjin.fullfold.ui.components.GalleryTile
import com.lzjin.fullfold.ui.components.IconActionButton
import com.lzjin.fullfold.ui.components.galleryAspectRatio
import com.lzjin.fullfold.ui.components.LoadingState
import com.lzjin.fullfold.ui.components.PagerFooter
import com.lzjin.fullfold.ui.components.ReadOnlyTrashNotice
import com.lzjin.fullfold.ui.components.TopBar
import com.lzjin.fullfold.ui.sync.HomeSyncBanner
import com.lzjin.fullfold.ui.theme.FullfoldTheme

private data class EmptyCopy(
    val icon: ImageVector,
    val title: String,
    val body: String,
    val showReset: Boolean,
)

@Composable
fun GalleryScreen(
    wideLayout: Boolean,
    syncState: CloudSyncState,
    remoteState: RemoteRepoState,
    state: PagedListState<GalleryItem>,
    meta: LibraryMeta?,
    filter: GalleryFilter,
    onSelectFilter: (FilterSelection) -> Unit,
    onLoadMore: () -> Unit,
    onOpenItem: (List<GalleryItem>, Int) -> Unit,
    onOpenSearch: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    var density by rememberSaveable { mutableStateOf(true) }
    var filterPanelOpen by rememberSaveable { mutableStateOf(false) }

    if (filterPanelOpen) {
        FilterPanel(
            facets = meta?.gallery,
            selection = filter.selection,
            onSelect = onSelectFilter,
            onDismiss = { filterPanelOpen = false },
            remoteState = remoteState,
        )
        return
    }

    val facets = meta?.gallery
    BoxWithConstraints(
        modifier = Modifier
            .fillMaxSize()
            .background(colors.background),
    ) {
        val compact = maxWidth < 520.dp
        val columns = if (compact) {
            if (density) 3 else 2
        } else {
            if (density) 5 else 6
        }
        val barPadding: Dp = if (maxWidth >= 720.dp) 24.dp else 18.dp
        val gridPadding: Dp = if (maxWidth >= 720.dp) 24.dp else 12.dp
        val gridGap: Dp = if (maxWidth >= 720.dp) 12.dp else 6.dp

        Column(modifier = Modifier.fillMaxSize()) {
            TopBar(
                title = stringResource(R.string.gallery_title),
                countText = stringResource(R.string.gallery_count, state.total),
                horizontalPadding = barPadding,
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
                    IconActionButton(
                        icon = if (density) Lucide.Grid2x2 else Lucide.Grid3x3,
                        contentDescription = stringResource(R.string.cd_toggle_density),
                        onClick = { density = !density },
                        size = 40.dp,
                        iconSize = 19.dp,
                        background = Color.Transparent,
                        tint = colors.textPrimary,
                    )
                },
            )

            HomeSyncBanner(
                state = syncState,
                modifier = Modifier.padding(horizontal = gridPadding, vertical = 4.dp),
            )

            if (!wideLayout) {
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
                        start = gridPadding,
                        end = gridPadding,
                        top = 8.dp,
                        bottom = 4.dp,
                    ),
                )
            }

            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f),
            ) {
                val items = state.items
                when {
                    state.loading && items.isEmpty() -> LoadingState(
                        modifier = Modifier
                            .align(Alignment.Center)
                            .padding(top = 48.dp),
                    )

                    items.isEmpty() -> {
                        val copy = emptyCopyFor(
                            selection = filter.selection,
                            folderName = facets?.folders?.firstOrNull {
                                it.id == (filter.selection as? FilterSelection.Folder)?.folderId
                            }?.name.orEmpty(),
                            wholeLibraryEmpty = meta?.gallery?.counts?.all == 0,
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

                    else -> LazyVerticalStaggeredGrid(
                        columns = StaggeredGridCells.Fixed(columns),
                        state = rememberLazyStaggeredGridState(),
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(
                            start = gridPadding,
                            end = gridPadding,
                            top = 8.dp,
                            bottom = 36.dp,
                        ),
                        horizontalArrangement = Arrangement.spacedBy(gridGap),
                        verticalItemSpacing = gridGap,
                    ) {
                        itemsIndexed(
                            items = items,
                            key = { _, item -> item.id },
                        ) { index, item ->
                            GalleryTile(
                                item = item,
                                onClick = { onOpenItem(items, index) },
                                cornerRadius = if (compact) 10.dp else 12.dp,
                                aspectRatio = galleryAspectRatio(item.width, item.height),
                                maxDecodePx = 480,
                            )
                        }
                        item(
                            key = "gallery_pager",
                            span = StaggeredGridItemSpan.FullLine,
                        ) {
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

@Composable
private fun emptyCopyFor(
    selection: FilterSelection,
    folderName: String,
    wholeLibraryEmpty: Boolean,
): EmptyCopy {
    val syncBody = stringResource(R.string.empty_state_sync_body)
    return when (selection) {
        is FilterSelection.Status -> when (selection.view) {
            StatusView.INBOX -> EmptyCopy(
                icon = Lucide.Inbox,
                title = stringResource(R.string.gallery_empty_inbox_title),
                body = if (wholeLibraryEmpty) syncBody else "",
                showReset = false,
            )

            StatusView.ALL -> EmptyCopy(
                icon = Lucide.Images,
                title = stringResource(R.string.gallery_empty_all_title),
                body = syncBody,
                showReset = false,
            )

            StatusView.ARCHIVE -> EmptyCopy(
                icon = Lucide.Archive,
                title = stringResource(R.string.gallery_empty_archive_title),
                body = if (wholeLibraryEmpty) syncBody else "",
                showReset = false,
            )
        }

        is FilterSelection.Folder -> EmptyCopy(
            icon = Lucide.Folder,
            title = stringResource(R.string.empty_filter_title, folderName),
            body = if (wholeLibraryEmpty) syncBody else "",
            showReset = !wholeLibraryEmpty,
        )

        is FilterSelection.Tag -> EmptyCopy(
            icon = Lucide.Tag,
            title = stringResource(R.string.empty_filter_title, selection.tag),
            body = if (wholeLibraryEmpty) syncBody else "",
            showReset = !wholeLibraryEmpty,
        )

        FilterSelection.Trash -> EmptyCopy(
            icon = Lucide.Trash2,
            title = stringResource(R.string.gallery_empty_trash_title),
            body = "",
            showReset = false,
        )
    }
}
