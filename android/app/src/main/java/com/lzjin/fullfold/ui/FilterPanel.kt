package com.lzjin.fullfold.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.composables.icons.lucide.Folder
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.SlidersHorizontal
import com.composables.icons.lucide.Tag
import com.composables.icons.lucide.Trash2
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.FilterSelection
import com.lzjin.fullfold.data.LibraryCounts
import com.lzjin.fullfold.data.ScopeFacets
import com.lzjin.fullfold.data.StatusView
import com.lzjin.fullfold.data.remote.RemoteRepoState
import com.lzjin.fullfold.ui.components.ReadOnlyBadge
import com.lzjin.fullfold.ui.components.TopBar
import com.lzjin.fullfold.ui.theme.FullfoldTheme

internal data class TextTab(
    val key: String,
    val label: String,
    val count: Int? = null,
)

private const val STATUS_KEY_INBOX = "inbox"
private const val STATUS_KEY_ALL = "all"
private const val STATUS_KEY_ARCHIVE = "archive"

internal fun statusKeyOf(view: StatusView): String = when (view) {
    StatusView.INBOX -> STATUS_KEY_INBOX
    StatusView.ALL -> STATUS_KEY_ALL
    StatusView.ARCHIVE -> STATUS_KEY_ARCHIVE
}

internal fun statusViewOfKey(key: String): StatusView = when (key) {
    STATUS_KEY_INBOX -> StatusView.INBOX
    STATUS_KEY_ARCHIVE -> StatusView.ARCHIVE
    else -> StatusView.ALL
}

internal fun selectionStatusKey(selection: FilterSelection): String? =
    (selection as? FilterSelection.Status)?.view?.let(::statusKeyOf)

@Composable
internal fun statusTabs(counts: LibraryCounts?): List<TextTab> = listOf(
    TextTab(STATUS_KEY_INBOX, stringResource(R.string.status_inbox), counts?.inbox),
    TextTab(STATUS_KEY_ALL, stringResource(R.string.status_all), counts?.all),
    TextTab(STATUS_KEY_ARCHIVE, stringResource(R.string.status_archive), counts?.archived),
)

/**
 * v3 纯文字标签：选中加粗并显示 22dp 蓝色下划线；可选计数与右侧操作。
 */
@Composable
internal fun TextTabs(
    tabs: List<TextTab>,
    selectedKey: String?,
    onSelect: (String) -> Unit,
    modifier: Modifier = Modifier,
    spread: Boolean = false,
    divider: Boolean = false,
    trailing: (@Composable () -> Unit)? = null,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    Column(modifier = modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(48.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = if (spread) Arrangement.SpaceBetween else Arrangement.spacedBy(22.dp),
        ) {
            tabs.forEach { tab ->
                val selected = tab.key == selectedKey
                Box(
                    modifier = Modifier
                        .fillMaxHeight()
                        .clip(radii.tinyShape)
                        .selectable(
                            selected = selected,
                            role = Role.Tab,
                            onClick = { onSelect(tab.key) },
                        )
                        .padding(horizontal = 2.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Text(
                            text = tab.label,
                            style = FullfoldTheme.type.label.copy(
                                fontSize = if (spread) 14.sp else 15.sp,
                                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                            ),
                            color = if (selected) colors.textPrimary else colors.textSecondary,
                            maxLines = 1,
                        )
                        if (tab.count != null) {
                            Text(
                                text = tab.count.toString(),
                                style = FullfoldTheme.type.caption.copy(fontSize = 12.sp),
                                color = colors.textTertiary,
                                maxLines = 1,
                            )
                        }
                    }
                    if (selected) {
                        Box(
                            modifier = Modifier
                                .align(Alignment.BottomCenter)
                                .padding(bottom = 3.dp)
                                .width(22.dp)
                                .height(2.dp)
                                .clip(RoundedCornerShape(2.dp))
                                .background(colors.accent),
                        )
                    }
                }
            }
            if (trailing != null) {
                Spacer(Modifier.weight(1f))
                trailing()
            }
        }
        if (divider) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(1.dp)
                    .background(colors.divider),
            )
        }
    }
}

/** 细线「筛选」入口：打开筛选面板；当前处于文件夹/标签/回收站时强调色显示。 */
@Composable
internal fun FilterTool(
    active: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = FullfoldTheme.colors
    val foreground = if (active) colors.accentStrong else colors.textSecondary
    Row(
        modifier = modifier
            .height(44.dp)
            .clip(RoundedCornerShape(10.dp))
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        Icon(
            imageVector = Lucide.SlidersHorizontal,
            contentDescription = null,
            tint = foreground,
            modifier = Modifier.size(16.dp),
        )
        Text(
            text = stringResource(R.string.filter_tool),
            style = FullfoldTheme.type.caption.copy(fontSize = 13.sp),
            color = foreground,
            maxLines = 1,
        )
    }
}

@Composable
private fun FacetRow(
    icon: ImageVector,
    label: String,
    count: Int,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val foreground = if (selected) colors.accentStrong else colors.textSecondary
    Row(
        modifier = modifier
            .fillMaxWidth()
            .height(42.dp)
            .clip(radii.controlShape)
            .background(if (selected) colors.accentSoft else Color.Transparent)
            .selectable(selected = selected, role = Role.Tab, onClick = onClick)
            .padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = if (selected) colors.accentStrong else colors.textTertiary,
            modifier = Modifier.size(16.dp),
        )
        Spacer(Modifier.width(10.dp))
        Text(
            text = label,
            style = FullfoldTheme.type.label.copy(
                fontSize = 14.sp,
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
            ),
            color = foreground,
            modifier = Modifier.weight(1f),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Text(
            text = count.toString(),
            style = FullfoldTheme.type.caption,
            color = if (selected) colors.accentStrong else colors.textTertiary,
            maxLines = 1,
        )
    }
}

@Composable
private fun FacetSectionLabel(text: String, modifier: Modifier = Modifier) {
    Text(
        text = text,
        style = FullfoldTheme.type.captionMedium.copy(fontSize = 13.sp),
        color = FullfoldTheme.colors.textTertiary,
        modifier = modifier.padding(start = 10.dp, top = 16.dp, bottom = 4.dp),
        maxLines = 1,
    )
}

/**
 * 收件箱/全部/归档 + 文件夹 + 标签分组；平板侧栏与手机筛选面板共用。
 * 标签再次点击当前项时回到「全部」，文件夹与状态单选。
 */
@Composable
internal fun FilterGroups(
    facets: ScopeFacets?,
    selection: FilterSelection,
    onSelect: (FilterSelection) -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier.fillMaxWidth()) {
        TextTabs(
            tabs = statusTabs(facets?.counts),
            selectedKey = selectionStatusKey(selection),
            onSelect = { key -> onSelect(FilterSelection.Status(statusViewOfKey(key))) },
            spread = true,
            divider = true,
        )
        FacetSectionLabel(text = stringResource(R.string.filter_section_folders))
        facets?.folders.orEmpty().forEach { folder ->
            FacetRow(
                icon = Lucide.Folder,
                label = folder.name,
                count = facets?.folderCounts?.get(folder.id) ?: 0,
                selected = selection == FilterSelection.Folder(folder.id),
                onClick = { onSelect(FilterSelection.Folder(folder.id)) },
            )
        }
        FacetSectionLabel(text = stringResource(R.string.filter_section_tags))
        facets?.tags.orEmpty().forEach { tag ->
            val isSelected = selection == FilterSelection.Tag(tag)
            FacetRow(
                icon = Lucide.Tag,
                label = tag,
                count = facets?.tagCounts?.get(tag) ?: 0,
                selected = isSelected,
                onClick = {
                    if (isSelected) {
                        onSelect(FilterSelection.Status(StatusView.ALL))
                    } else {
                        onSelect(FilterSelection.Tag(tag))
                    }
                },
            )
        }
    }
}

/** 回收站入口：分隔线下方独立一行，计数与选中态同其它维度。 */
@Composable
internal fun TrashRow(
    count: Int,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier.fillMaxWidth()) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 6.dp)
                .height(1.dp)
                .background(FullfoldTheme.colors.divider),
        )
        Spacer(Modifier.height(6.dp))
        FacetRow(
            icon = Lucide.Trash2,
            label = stringResource(R.string.status_trash),
            count = count,
            selected = selected,
            onClick = onClick,
        )
    }
}

/** 手机全屏筛选面板：选择任一项后立即应用并返回列表。 */
@Composable
internal fun FilterPanel(
    facets: ScopeFacets?,
    selection: FilterSelection,
    onSelect: (FilterSelection) -> Unit,
    onDismiss: () -> Unit,
    remoteState: RemoteRepoState? = null,
) {
    val colors = FullfoldTheme.colors
    val remoteActive = libraryPresentationOf(remoteState) == LibraryPresentation.REMOTE
    BackHandler(onBack = onDismiss)
    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(colors.background),
    ) {
        TopBar(
            title = stringResource(R.string.filter_title),
            horizontalPadding = 16.dp,
            onBack = onDismiss,
            actions = {
                ReadOnlyBadge(
                    text = stringResource(
                        if (remoteActive) R.string.read_only_badge_remote else R.string.read_only_badge,
                    ),
                )
            },
        )
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f)
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .padding(top = 4.dp, bottom = 28.dp),
        ) {
            FilterGroups(
                facets = facets,
                selection = selection,
                onSelect = { selected ->
                    onSelect(selected)
                    onDismiss()
                },
                modifier = Modifier.padding(horizontal = 12.dp),
            )
            TrashRow(
                count = facets?.counts?.trashed ?: 0,
                selected = selection == FilterSelection.Trash,
                onClick = {
                    onSelect(FilterSelection.Trash)
                    onDismiss()
                },
                modifier = Modifier.padding(horizontal = 12.dp, vertical = 4.dp),
            )
        }
    }
}
