package com.lzjin.fullfold.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.composables.icons.lucide.ChevronDown
import com.composables.icons.lucide.ChevronUp
import com.composables.icons.lucide.Folder
import com.composables.icons.lucide.ImageOff
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Play
import com.composables.icons.lucide.Star
import com.composables.icons.lucide.Tag
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.GalleryFilter
import com.lzjin.fullfold.data.GalleryItem
import com.lzjin.fullfold.data.GalleryStats
import com.lzjin.fullfold.data.LibraryMeta
import com.lzjin.fullfold.data.MediaType
import com.lzjin.fullfold.ui.components.AssetImage
import com.lzjin.fullfold.ui.components.EmptyState
import com.lzjin.fullfold.ui.components.FfCard
import com.lzjin.fullfold.ui.components.FfChip
import com.lzjin.fullfold.ui.components.LoadingState
import com.lzjin.fullfold.ui.components.PageHeader
import com.lzjin.fullfold.ui.components.formatDuration
import com.lzjin.fullfold.ui.theme.FullfoldTheme

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun GalleryScreen(
    items: List<GalleryItem>?,
    stats: GalleryStats?,
    meta: LibraryMeta?,
    filter: GalleryFilter,
    onSelectAll: () -> Unit,
    onToggleFavorites: () -> Unit,
    onToggleFolder: (String) -> Unit,
    onToggleTag: (String) -> Unit,
    onClearTags: () -> Unit,
    onClearFilter: () -> Unit,
    onOpenItem: (List<GalleryItem>, Int) -> Unit,
) {
    val colors = FullfoldTheme.colors
    var tagPanelOpen by rememberSaveable { mutableStateOf(false) }
    val gridState = rememberLazyGridState()
    val tagScrollState = rememberScrollState()
    val chipsScrollState = rememberScrollState()

    val subtitle = when {
        filter.isActive && items != null && stats != null ->
            stringResource(R.string.gallery_subtitle_filtered, items.size, stats.totalItems)
        stats != null ->
            stringResource(R.string.gallery_subtitle, stats.totalItems, stats.favoriteItems, stats.folderCount)
        else -> null
    }

    BoxWithConstraints(
        modifier = Modifier
            .fillMaxSize()
            .background(colors.background),
    ) {
        val horizontalPadding: Dp = if (maxWidth >= 720.dp) 28.dp else 20.dp
        val columns = when {
            maxWidth < 520.dp -> 3
            maxWidth < 760.dp -> 4
            maxWidth < 1040.dp -> 5
            else -> 6
        }

        Column(modifier = Modifier.fillMaxSize()) {
            PageHeader(
                title = stringResource(R.string.gallery_title),
                subtitle = subtitle,
                horizontalPadding = horizontalPadding,
            )

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(chipsScrollState)
                    .padding(horizontal = horizontalPadding, vertical = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                FfChip(
                    text = stringResource(R.string.filter_all),
                    selected = !filter.isActive,
                    onClick = {
                        tagPanelOpen = false
                        onSelectAll()
                    },
                )
                FfChip(
                    text = stringResource(R.string.filter_favorites),
                    selected = filter.favoriteOnly,
                    onClick = onToggleFavorites,
                    leadingIcon = Lucide.Star,
                )
                meta?.galleryFolders.orEmpty().forEach { folder ->
                    FfChip(
                        text = folder.name,
                        selected = filter.folderId == folder.id,
                        onClick = { onToggleFolder(folder.id) },
                        leadingIcon = if (filter.folderId == folder.id) Lucide.Folder else null,
                    )
                }
                FfChip(
                    text = if (filter.tags.isEmpty()) {
                        stringResource(R.string.filter_tags)
                    } else {
                        stringResource(R.string.filter_tags_count, filter.tags.size)
                    },
                    selected = tagPanelOpen || filter.tags.isNotEmpty(),
                    onClick = { tagPanelOpen = !tagPanelOpen },
                    leadingIcon = Lucide.Tag,
                    trailingIcon = if (tagPanelOpen) Lucide.ChevronUp else Lucide.ChevronDown,
                )
            }

            AnimatedVisibility(visible = tagPanelOpen) {
                FfCard(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = horizontalPadding, vertical = 6.dp),
                    elevation = 0.dp,
                    color = colors.surface,
                ) {
                    Column(modifier = Modifier.padding(12.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = stringResource(R.string.filter_panel_title),
                                style = FullfoldTheme.type.label,
                                color = colors.textPrimary,
                                modifier = Modifier.weight(1f),
                            )
                            if (filter.tags.isNotEmpty()) {
                                Text(
                                    text = stringResource(R.string.filter_panel_clear),
                                    style = FullfoldTheme.type.captionMedium,
                                    color = colors.accentStrong,
                                    modifier = Modifier
                                        .clip(FullfoldTheme.radii.capsuleShape)
                                        .clickable(role = Role.Button, onClick = onClearTags)
                                        .padding(horizontal = 8.dp, vertical = 4.dp),
                                )
                            }
                        }
                        Spacer(Modifier.height(10.dp))
                        FlowRow(
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(max = 200.dp)
                                .verticalScroll(tagScrollState),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            meta?.galleryTags.orEmpty().forEach { tag ->
                                FfChip(
                                    text = tag,
                                    selected = tag in filter.tags,
                                    onClick = { onToggleTag(tag) },
                                    compact = true,
                                )
                            }
                        }
                    }
                }
            }

            Spacer(Modifier.height(2.dp))

            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f),
            ) {
                val currentItems = items
                when {
                    currentItems == null -> LoadingState(
                        modifier = Modifier
                            .align(Alignment.Center)
                            .padding(top = 48.dp),
                    )

                    currentItems.isEmpty() -> EmptyState(
                        icon = Lucide.ImageOff,
                        title = stringResource(R.string.gallery_empty_title),
                        body = stringResource(R.string.gallery_empty_body),
                        actionLabel = stringResource(R.string.gallery_empty_action),
                        onAction = {
                            tagPanelOpen = false
                            onClearFilter()
                        },
                        modifier = Modifier.align(Alignment.Center),
                    )

                    else -> LazyVerticalGrid(
                        columns = GridCells.Fixed(columns),
                        state = gridState,
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(
                            start = horizontalPadding,
                            end = horizontalPadding,
                            top = 10.dp,
                            bottom = 24.dp,
                        ),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        verticalArrangement = Arrangement.spacedBy(14.dp),
                    ) {
                        itemsIndexed(
                            items = currentItems,
                            key = { _, item -> item.id },
                        ) { index, item ->
                            GalleryTile(
                                item = item,
                                onClick = { onOpenItem(currentItems, index) },
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun GalleryTile(
    item: GalleryItem,
    onClick: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val shape = radii.cardShape
    val isVideo = item.mediaType == MediaType.VIDEO
    val duration = item.durationSeconds?.let { formatDuration(it) }
    val imageDescription = if (isVideo && duration != null) {
        stringResource(R.string.cd_gallery_video_item, item.title, duration)
    } else {
        stringResource(R.string.cd_gallery_item, item.title)
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .clickable(role = Role.Button, onClick = onClick),
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .aspectRatio(1f),
        ) {
            AssetImage(
                assetPath = item.assetPath,
                contentDescription = imageDescription,
                modifier = Modifier.fillMaxSize(),
                contentScale = androidx.compose.ui.layout.ContentScale.Crop,
                cornerRadius = radii.card,
                maxDecodePx = 480,
            )
            Box(
                modifier = Modifier
                    .matchParentSize()
                    .border(1.dp, colors.cardBorder, shape),
            )
            if (isVideo) {
                Box(
                    modifier = Modifier
                        .align(Alignment.Center)
                        .size(36.dp)
                        .clip(CircleShape)
                        .background(Color.Black.copy(alpha = 0.42f)),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = Lucide.Play,
                        contentDescription = null,
                        tint = Color.White,
                        modifier = Modifier.size(15.dp),
                    )
                }
                if (duration != null) {
                    Box(
                        modifier = Modifier
                            .align(Alignment.BottomEnd)
                            .padding(7.dp)
                            .clip(radii.capsuleShape)
                            .background(Color.Black.copy(alpha = 0.64f))
                            .padding(horizontal = 6.dp, vertical = 2.5.dp),
                    ) {
                        Text(
                            text = duration,
                            style = FullfoldTheme.type.micro,
                            color = Color.White,
                            maxLines = 1,
                        )
                    }
                }
            }
            if (item.isFavorite) {
                Box(
                    modifier = Modifier
                        .align(Alignment.TopEnd)
                        .padding(7.dp)
                        .size(24.dp)
                        .clip(CircleShape)
                        .background(Color(0xF2FFFFFF)),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = Lucide.Star,
                        contentDescription = stringResource(R.string.cd_favorite),
                        tint = colors.favorite,
                        modifier = Modifier.size(13.dp),
                    )
                }
            }
        }
        Spacer(Modifier.height(6.dp))
        Text(
            text = item.title,
            style = FullfoldTheme.type.tileTitle,
            color = colors.textPrimary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(horizontal = 2.dp),
        )
        Spacer(Modifier.height(4.dp))
    }
}
