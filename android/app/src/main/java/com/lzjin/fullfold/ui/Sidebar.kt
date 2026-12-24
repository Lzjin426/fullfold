package com.lzjin.fullfold.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.composables.icons.lucide.Clock
import com.composables.icons.lucide.Cloud
import com.composables.icons.lucide.HardDrive
import com.composables.icons.lucide.Lucide
import com.lzjin.fullfold.AppTab
import com.lzjin.fullfold.BuildConfig
import com.lzjin.fullfold.R
import com.lzjin.fullfold.SearchUiState
import com.lzjin.fullfold.data.ClipFilter
import com.lzjin.fullfold.data.FilterSelection
import com.lzjin.fullfold.data.GalleryFilter
import com.lzjin.fullfold.data.LibraryKind
import com.lzjin.fullfold.data.LibraryMeta
import com.lzjin.fullfold.data.ScopeFacets
import com.lzjin.fullfold.data.SearchScope
import com.lzjin.fullfold.data.remote.RemoteRepoState
import com.lzjin.fullfold.ui.components.ReadOnlyBadge
import com.lzjin.fullfold.ui.theme.FullfoldTheme

/**
 * 平板宽屏侧栏（240dp）：品牌、剪藏/图库/搜索/设置四入口、当前空间的
 * 收件箱/全部/归档 + 文件夹 + 标签 + 回收站，以及底部库身份/同步状态/版本。
 */
@Composable
internal fun Sidebar(
    selectedTab: AppTab,
    onSelectTab: (AppTab) -> Unit,
    meta: LibraryMeta?,
    galleryFilter: GalleryFilter,
    clipsFilter: ClipFilter,
    onGallerySelect: (FilterSelection) -> Unit,
    onClipSelect: (FilterSelection) -> Unit,
    searchState: SearchUiState,
    onSearchScopeChange: (SearchScope) -> Unit,
    onSearchSuggestion: (String) -> Unit,
    remoteState: RemoteRepoState? = null,
) {
    val colors = FullfoldTheme.colors
    val isLibraryTab = selectedTab == AppTab.CLIPS || selectedTab == AppTab.GALLERY
    val facets: ScopeFacets? = if (selectedTab == AppTab.CLIPS) meta?.clips else meta?.gallery
    val selection: FilterSelection = if (selectedTab == AppTab.CLIPS) {
        clipsFilter.selection
    } else {
        galleryFilter.selection
    }
    val onSelect: (FilterSelection) -> Unit = if (selectedTab == AppTab.CLIPS) onClipSelect else onGallerySelect
    val presentation = sidebarPresentationOf(remoteState)

    Box(
        modifier = Modifier
            .width(240.dp)
            .fillMaxHeight()
            .background(colors.sidebarBackground),
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .statusBarsPadding()
                .navigationBarsPadding()
                .padding(horizontal = 14.dp),
        ) {
            BrandHeader()
            PlacesGrid(
                selectedTab = selectedTab,
                onSelectTab = onSelectTab,
                modifier = Modifier.padding(bottom = 8.dp),
            )
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(1.dp)
                    .background(colors.divider),
            )

            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f),
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .weight(1f)
                        .verticalScroll(rememberScrollState())
                        .padding(top = 6.dp),
                ) {
                    when (selectedTab) {
                        AppTab.CLIPS, AppTab.GALLERY -> FilterGroups(
                            facets = facets,
                            selection = selection,
                            onSelect = onSelect,
                        )

                        AppTab.SEARCH -> SearchRail(
                            searchState = searchState,
                            onSearchScopeChange = onSearchScopeChange,
                            onSearchSuggestion = onSearchSuggestion,
                        )

                        AppTab.SETTINGS -> LibraryRail(meta = meta, presentation = presentation)
                    }
                }
                if (isLibraryTab) {
                    TrashRow(
                        count = facets?.counts?.trashed ?: 0,
                        selected = selection == FilterSelection.Trash,
                        onClick = { onSelect(FilterSelection.Trash) },
                        modifier = Modifier.padding(bottom = 4.dp),
                    )
                }
            }
            SidebarFooter(meta = meta, presentation = presentation)
        }
    }
}

@Composable
private fun BrandHeader() {
    val colors = FullfoldTheme.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(68.dp)
            .padding(start = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Image(
            painter = painterResource(R.drawable.ic_launcher_full),
            contentDescription = null,
            modifier = Modifier
                .size(34.dp)
                .clip(RoundedCornerShape(9.dp)),
        )
        Spacer(Modifier.width(10.dp))
        Text(
            text = stringResource(R.string.app_name),
            style = FullfoldTheme.type.pageTitle.copy(
                fontSize = 21.sp,
                fontWeight = FontWeight.SemiBold,
                letterSpacing = (-0.5).sp,
            ),
            color = colors.textPrimary,
            maxLines = 1,
        )
    }
}

@Composable
private fun PlacesGrid(
    selectedTab: AppTab,
    onSelectTab: (AppTab) -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        AppTab.entries.chunked(2).forEach { rowTabs ->
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                rowTabs.forEach { tab ->
                    PlaceItem(
                        tab = tab,
                        selected = tab == selectedTab,
                        onClick = { onSelectTab(tab) },
                        modifier = Modifier.weight(1f),
                    )
                }
            }
        }
    }
}

@Composable
private fun PlaceItem(
    tab: AppTab,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val foreground = if (selected) colors.accentStrong else colors.textSecondary
    Row(
        modifier = modifier
            .height(42.dp)
            .clip(radii.controlShape)
            .background(if (selected) colors.accentSoft else Color.Transparent)
            .selectable(selected = selected, role = Role.Tab, onClick = onClick)
            .padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(
            imageVector = tab.icon(),
            contentDescription = null,
            tint = foreground,
            modifier = Modifier.size(18.dp),
        )
        Text(
            text = tab.label(),
            style = FullfoldTheme.type.label.copy(
                fontSize = 14.sp,
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
            ),
            color = foreground,
            maxLines = 1,
        )
    }
}

@Composable
private fun SearchRail(
    searchState: SearchUiState,
    onSearchScopeChange: (SearchScope) -> Unit,
    onSearchSuggestion: (String) -> Unit,
) {
    val colors = FullfoldTheme.colors
    val scopeTabs = listOf(
        TextTab("all", stringResource(R.string.scope_all)),
        TextTab("gallery", stringResource(R.string.scope_gallery)),
        TextTab("clips", stringResource(R.string.scope_clips)),
    )
    val selectedKey = when (searchState.scope) {
        SearchScope.ALL -> "all"
        SearchScope.GALLERY -> "gallery"
        SearchScope.CLIPS -> "clips"
    }
    Column(modifier = Modifier.fillMaxWidth()) {
        RailSectionLabel(stringResource(R.string.sidebar_section_search_scope))
        TextTabs(
            tabs = scopeTabs,
            selectedKey = selectedKey,
            onSelect = { key ->
                onSearchScopeChange(
                    when (key) {
                        "gallery" -> SearchScope.GALLERY
                        "clips" -> SearchScope.CLIPS
                        else -> SearchScope.ALL
                    },
                )
            },
            spread = true,
            divider = true,
            modifier = Modifier.padding(horizontal = 2.dp),
        )
        RailSectionLabel(stringResource(R.string.search_suggestions_label))
        val suggestions = listOf(
            stringResource(R.string.search_suggestion_1),
            stringResource(R.string.search_suggestion_2),
            stringResource(R.string.search_suggestion_3),
            stringResource(R.string.search_suggestion_4),
            stringResource(R.string.search_suggestion_5),
            stringResource(R.string.search_suggestion_6),
        )
        suggestions.forEach { keyword ->
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(40.dp)
                    .clip(FullfoldTheme.radii.controlShape)
                    .selectable(
                        selected = false,
                        role = Role.Button,
                        onClick = { onSearchSuggestion(keyword) },
                    )
                    .padding(horizontal = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Icon(
                    imageVector = Lucide.Clock,
                    contentDescription = null,
                    tint = colors.textTertiary,
                    modifier = Modifier.size(15.dp),
                )
                Text(
                    text = keyword,
                    style = FullfoldTheme.type.label.copy(
                        fontSize = 14.sp,
                        fontWeight = FontWeight.Normal,
                    ),
                    color = colors.textSecondary,
                    maxLines = 1,
                )
            }
        }
    }
}

@Composable
private fun LibraryRail(meta: LibraryMeta?, presentation: SidebarPresentation) {
    val colors = FullfoldTheme.colors
    val identity = meta?.identity
    Column(modifier = Modifier.fillMaxWidth()) {
        RailSectionLabel(stringResource(R.string.sidebar_section_current_library))
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 10.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(36.dp)
                    .clip(FullfoldTheme.radii.controlShape)
                    .background(colors.accentSoft),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Lucide.HardDrive,
                    contentDescription = null,
                    tint = colors.accentStrong,
                    modifier = Modifier.size(17.dp),
                )
            }
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = identity?.name ?: stringResource(R.string.app_name),
                    style = FullfoldTheme.type.label,
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    text = if (presentation.isRemote) {
                        stringResource(R.string.sidebar_library_kind_remote)
                    } else {
                        stringResource(
                            R.string.sidebar_library_kind,
                            (identity?.kind ?: LibraryKind.DEMO).name,
                        )
                    },
                    style = FullfoldTheme.type.caption,
                    color = colors.textSecondary,
                    maxLines = 1,
                )
            }
        }
        InfoLine(
            label = stringResource(R.string.sidebar_identity_id),
            value = identity?.libraryId ?: "—",
        )
        InfoLine(
            label = stringResource(R.string.sidebar_identity_version),
            value = identity?.version ?: "—",
        )
        InfoLine(
            label = stringResource(R.string.sidebar_identity_commit),
            value = identity?.commitHash?.take(12) ?: "—",
        )
        Text(
            text = stringResource(
                if (presentation.isRemote) R.string.sidebar_demo_note_remote else R.string.sidebar_demo_note,
            ),
            style = FullfoldTheme.type.caption,
            color = colors.textTertiary,
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
        )
    }
}

@Composable
private fun InfoLine(
    label: String,
    value: String,
) {
    val colors = FullfoldTheme.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 10.dp, vertical = 5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = label,
            style = FullfoldTheme.type.caption,
            color = colors.textTertiary,
            modifier = Modifier.weight(1f),
        )
        Text(
            text = value,
            style = FullfoldTheme.type.captionMedium,
            color = colors.textSecondary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun RailSectionLabel(text: String) {
    Text(
        text = text,
        style = FullfoldTheme.type.captionMedium,
        color = FullfoldTheme.colors.textTertiary,
        modifier = Modifier.padding(start = 10.dp, top = 16.dp, bottom = 4.dp),
        maxLines = 1,
    )
}

@Composable
private fun SidebarFooter(meta: LibraryMeta?, presentation: SidebarPresentation) {
    val colors = FullfoldTheme.colors
    val identity = meta?.identity
    val remoteConnected = presentation.isRemote
    Column(modifier = Modifier.fillMaxWidth()) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(1.dp)
                .background(colors.divider),
        )
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 6.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = Lucide.HardDrive,
                contentDescription = null,
                tint = colors.textTertiary,
                modifier = Modifier.size(16.dp),
            )
            Spacer(Modifier.width(9.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = identity?.name ?: stringResource(R.string.app_name),
                    style = FullfoldTheme.type.label,
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(1.dp))
                Text(
                    text = if (remoteConnected) {
                        stringResource(R.string.sidebar_library_kind_remote)
                    } else {
                        stringResource(
                            R.string.sidebar_library_kind,
                            (identity?.kind ?: LibraryKind.DEMO).name,
                        )
                    },
                    style = FullfoldTheme.type.caption,
                    color = colors.textSecondary,
                    maxLines = 1,
                )
            }
        }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 6.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(7.dp)
                    .clip(CircleShape)
                    .background(if (remoteConnected) colors.accent else colors.textTertiary),
            )
            Spacer(Modifier.width(9.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = stringResource(R.string.sidebar_sync_title),
                    style = FullfoldTheme.type.caption,
                    color = colors.textSecondary,
                )
                Spacer(Modifier.height(1.dp))
                Text(
                    text = when (presentation.syncStatus) {
                        SidebarSyncStatus.UNLINKED -> stringResource(R.string.sidebar_sync_unlinked)
                        SidebarSyncStatus.REMOTE_OFFLINE -> stringResource(R.string.sidebar_sync_remote_offline)
                        SidebarSyncStatus.REMOTE_CONNECTED -> stringResource(R.string.sidebar_sync_remote_connected)
                    },
                    style = FullfoldTheme.type.label,
                    color = colors.textPrimary,
                    maxLines = 1,
                )
            }
            Icon(
                imageVector = Lucide.Cloud,
                contentDescription = null,
                tint = colors.textTertiary,
                modifier = Modifier.size(16.dp),
            )
        }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 6.dp, end = 2.dp, top = 4.dp, bottom = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = stringResource(R.string.sidebar_version, BuildConfig.VERSION_NAME),
                style = FullfoldTheme.type.caption,
                color = colors.textTertiary,
                modifier = Modifier.weight(1f),
                maxLines = 1,
            )
            ReadOnlyBadge(
                text = stringResource(
                    if (presentation.isRemote) R.string.read_only_badge_remote else R.string.read_only_badge,
                ),
            )
        }
    }
}
