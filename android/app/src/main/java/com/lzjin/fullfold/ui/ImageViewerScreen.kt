package com.lzjin.fullfold.ui

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChanged
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import com.composables.icons.lucide.ArrowLeft
import com.composables.icons.lucide.ChevronLeft
import com.composables.icons.lucide.ChevronRight
import com.composables.icons.lucide.Folder
import com.composables.icons.lucide.Info
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Play
import com.composables.icons.lucide.Trash2
import com.composables.icons.lucide.X
import com.lzjin.fullfold.MainViewModel
import com.lzjin.fullfold.OverlayRoute
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.CacheState
import com.lzjin.fullfold.data.GalleryItem
import com.lzjin.fullfold.data.ItemStatus
import com.lzjin.fullfold.data.MediaType
import com.lzjin.fullfold.ui.components.AssetImage
import com.lzjin.fullfold.ui.components.CacheStateChip
import com.lzjin.fullfold.ui.components.FfButton
import com.lzjin.fullfold.ui.components.FfButtonStyle
import com.lzjin.fullfold.ui.components.FfHorizontalDivider
import com.lzjin.fullfold.ui.components.IconActionButton
import com.lzjin.fullfold.ui.components.ReadOnlyTrashNotice
import com.lzjin.fullfold.ui.components.ReadOnlyBadge
import com.lzjin.fullfold.ui.components.cacheStateDetailLabel
import com.lzjin.fullfold.ui.components.formatBytes
import com.lzjin.fullfold.ui.components.formatDate
import com.lzjin.fullfold.ui.components.formatDuration
import com.lzjin.fullfold.ui.components.itemStatusLabel
import com.lzjin.fullfold.ui.theme.FullfoldTheme
import kotlinx.coroutines.launch

private val ViewerBackground = Color(0xFF0C0C0E)
private const val MIN_ZOOM = 1f
private const val MAX_ZOOM = 5f

@Composable
fun ImageViewerScreen(
    route: OverlayRoute.Viewer,
    viewModel: MainViewModel,
    onBack: () -> Unit,
) {
    var items by remember(route.itemIds) { mutableStateOf<List<GalleryItem>?>(null) }
    LaunchedEffect(route.itemIds) {
        items = route.itemIds.mapNotNull { id -> viewModel.loadGalleryItem(id) }
    }

    BoxWithConstraints(
        modifier = Modifier
            .fillMaxSize()
            .background(ViewerBackground),
    ) {
        val loaded = items
        when {
            loaded == null -> {
                ViewerBackButton(
                    onBack = onBack,
                    modifier = Modifier
                        .align(Alignment.TopStart)
                        .statusBarsPadding()
                        .padding(12.dp),
                )
                CircularProgressIndicator(
                    color = Color.White,
                    strokeWidth = 2.5.dp,
                    modifier = Modifier
                        .align(Alignment.Center)
                        .size(28.dp),
                )
            }

            loaded.isEmpty() -> {
                ViewerBackButton(
                    onBack = onBack,
                    modifier = Modifier
                        .align(Alignment.TopStart)
                        .statusBarsPadding()
                        .padding(12.dp),
                )
                Column(
                    modifier = Modifier
                        .align(Alignment.Center)
                        .padding(horizontal = 32.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Text(
                        text = stringResource(R.string.viewer_unavailable),
                        style = FullfoldTheme.type.sectionTitle,
                        color = Color.White,
                    )
                    Spacer(Modifier.height(12.dp))
                    FfButton(
                        text = stringResource(R.string.back),
                        onClick = onBack,
                        style = FfButtonStyle.Secondary,
                    )
                }
            }

            else -> ViewerContent(
                items = loaded,
                initialIndex = route.startIndex.coerceIn(0, loaded.lastIndex),
                onBack = onBack,
            )
        }
    }
}

@Composable
private fun ViewerContent(
    items: List<GalleryItem>,
    initialIndex: Int,
    onBack: () -> Unit,
) {
    val pagerState = rememberPagerState(
        initialPage = initialIndex,
        pageCount = { items.size },
    )
    val scope = rememberCoroutineScope()
    var zoomedPage by remember { mutableStateOf<Int?>(null) }
    var showInfo by remember { mutableStateOf(false) }

    LaunchedEffect(pagerState.currentPage) {
        zoomedPage = null
        showInfo = false
    }

    BackHandler(enabled = showInfo) {
        showInfo = false
    }

    BoxWithConstraints(modifier = Modifier.fillMaxSize()) {
        val currentPage = pagerState.currentPage.coerceIn(0, items.lastIndex)
        val currentItem = items[currentPage]
        val sheetMaxHeight = maxHeight * 0.88f

        HorizontalPager(
            state = pagerState,
            modifier = Modifier.fillMaxSize(),
            userScrollEnabled = zoomedPage == null,
            beyondViewportPageCount = 1,
            key = { page -> items[page].id },
        ) { page ->
            ZoomableImage(
                item = items[page],
                onZoomChanged = { zoomed ->
                    if (zoomed) {
                        zoomedPage = page
                    } else if (zoomedPage == page) {
                        zoomedPage = null
                    }
                },
            )
        }

        // 顶部渐变与返回/计数/信息按钮。
        Box(
            modifier = Modifier
                .align(Alignment.TopCenter)
                .fillMaxWidth()
                .background(
                    Brush.verticalGradient(
                        colors = listOf(Color.Black.copy(alpha = 0.62f), Color.Transparent),
                    ),
                )
                .statusBarsPadding(),
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(58.dp)
                    .padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                ViewerIconButton(
                    icon = Lucide.ArrowLeft,
                    contentDescription = stringResource(R.string.viewer_back),
                    onClick = onBack,
                )
                Box(
                    modifier = Modifier.weight(1f),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = stringResource(
                            R.string.viewer_counter,
                            currentPage + 1,
                            items.size,
                        ),
                        style = FullfoldTheme.type.captionMedium,
                        color = Color.White,
                        modifier = Modifier
                            .clip(RoundedCornerShape(percent = 50))
                            .background(Color.White.copy(alpha = 0.14f))
                            .padding(horizontal = 11.dp, vertical = 5.dp),
                        maxLines = 1,
                    )
                }
                ViewerIconButton(
                    icon = Lucide.Info,
                    contentDescription = stringResource(R.string.viewer_info),
                    onClick = { showInfo = true },
                )
            }
        }

        // 左右切换按钮：放大时隐藏，避免与拖动手势冲突。
        AnimatedVisibility(
            visible = zoomedPage == null && currentPage > 0,
            modifier = Modifier
                .align(Alignment.CenterStart)
                .padding(start = 8.dp),
            enter = fadeIn(),
            exit = fadeOut(),
        ) {
            ViewerIconButton(
                icon = Lucide.ChevronLeft,
                contentDescription = stringResource(R.string.viewer_prev),
                onClick = {
                    scope.launch { pagerState.animateScrollToPage((pagerState.currentPage - 1).coerceAtLeast(0)) }
                },
            )
        }
        AnimatedVisibility(
            visible = zoomedPage == null && currentPage < items.lastIndex,
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .padding(end = 8.dp),
            enter = fadeIn(),
            exit = fadeOut(),
        ) {
            ViewerIconButton(
                icon = Lucide.ChevronRight,
                contentDescription = stringResource(R.string.viewer_next),
                onClick = {
                    scope.launch { pagerState.animateScrollToPage((pagerState.currentPage + 1).coerceAtMost(items.lastIndex)) }
                },
            )
        }

        // 底部渐变说明。
        Column(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .background(
                    Brush.verticalGradient(
                        colors = listOf(Color.Transparent, Color.Black.copy(alpha = 0.82f)),
                    ),
                )
                .navigationBarsPadding()
                .padding(start = 20.dp, end = 20.dp, top = 40.dp, bottom = 18.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (currentItem.mediaType == MediaType.VIDEO) {
                    val duration = currentItem.durationSeconds?.let { formatDuration(it) }.orEmpty()
                    Row(
                        modifier = Modifier
                            .clip(RoundedCornerShape(percent = 50))
                            .background(Color.White.copy(alpha = 0.16f))
                            .padding(horizontal = 9.dp, vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Icon(
                            imageVector = Lucide.Play,
                            contentDescription = null,
                            tint = Color.White,
                            modifier = Modifier.size(11.dp),
                        )
                        Text(
                            text = stringResource(R.string.viewer_video_chip_duration, duration),
                            style = FullfoldTheme.type.micro,
                            color = Color.White,
                            maxLines = 1,
                        )
                    }
                }
                Spacer(Modifier.weight(1f))
                if (currentItem.status == ItemStatus.TRASHED) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Icon(
                            imageVector = Lucide.Trash2,
                            contentDescription = null,
                            tint = Color.White.copy(alpha = 0.86f),
                            modifier = Modifier.size(11.dp),
                        )
                        Text(
                            text = stringResource(R.string.status_trash),
                            style = FullfoldTheme.type.micro,
                            color = Color.White.copy(alpha = 0.86f),
                            maxLines = 1,
                        )
                    }
                }
                if (currentItem.cacheState != CacheState.CACHED) {
                    CacheStateChip(state = currentItem.cacheState, onImage = true)
                }
            }
            Spacer(Modifier.height(8.dp))
            Text(
                text = currentItem.title,
                style = FullfoldTheme.type.sectionTitle,
                color = Color.White,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Spacer(Modifier.height(4.dp))
            Text(
                text = buildString {
                    append(currentItem.folderName)
                    if (currentItem.tags.isNotEmpty()) {
                        append(" · ")
                        append(currentItem.tags.joinToString(" · "))
                    }
                },
                style = FullfoldTheme.type.caption,
                color = Color.White.copy(alpha = 0.72f),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Spacer(Modifier.height(5.dp))
            Text(
                text = stringResource(R.string.viewer_zoom_hint),
                style = FullfoldTheme.type.micro,
                color = Color.White.copy(alpha = 0.52f),
                maxLines = 1,
            )
        }

        // 只读信息底部抽屉。
        Box(
            modifier = Modifier
                .fillMaxSize()
                .zIndex(10f),
        ) {
            AnimatedVisibility(
                visible = showInfo,
                enter = fadeIn(),
                exit = fadeOut(),
            ) {
                val interactionSource = remember { MutableInteractionSource() }
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(Color.Black.copy(alpha = 0.58f))
                        .clickable(
                            interactionSource = interactionSource,
                            indication = null,
                            onClick = { showInfo = false },
                        ),
                )
            }
            AnimatedVisibility(
                visible = showInfo,
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .fillMaxWidth(),
                enter = slideInVertically { fullHeight -> fullHeight } + fadeIn(),
                exit = slideOutVertically { fullHeight -> fullHeight } + fadeOut(),
            ) {
                Box(
                    modifier = Modifier.fillMaxWidth(),
                    contentAlignment = Alignment.BottomCenter,
                ) {
                    InfoSheet(
                        item = currentItem,
                        maxHeight = sheetMaxHeight,
                        onClose = { showInfo = false },
                    )
                }
            }
        }
    }
}

@Composable
private fun ViewerIconButton(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    contentDescription: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    IconActionButton(
        icon = icon,
        contentDescription = contentDescription,
        onClick = onClick,
        modifier = modifier,
        size = 40.dp,
        iconSize = 19.dp,
        background = Color.White.copy(alpha = 0.14f),
        tint = Color.White,
    )
}

@Composable
private fun ViewerBackButton(
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    ViewerIconButton(
        icon = Lucide.ArrowLeft,
        contentDescription = stringResource(R.string.viewer_back),
        onClick = onBack,
        modifier = modifier,
    )
}

@Composable
private fun ZoomableImage(
    item: GalleryItem,
    onZoomChanged: (Boolean) -> Unit,
) {
    var scale by remember(item.id) { mutableFloatStateOf(1f) }
    var offset by remember(item.id) { mutableStateOf(Offset.Zero) }
    var viewport by remember(item.id) { mutableStateOf(IntSize.Zero) }
    val isVideo = item.mediaType == MediaType.VIDEO

    LaunchedEffect(scale > 1.001f) {
        onZoomChanged(scale > 1.001f)
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .clipToBounds()
            .onSizeChanged { viewport = it }
            .pointerInput(item.id) {
                awaitEachGesture {
                    awaitFirstDown(requireUnconsumed = false)
                    do {
                        val event = awaitPointerEvent()
                        val pressedCount = event.changes.count { it.pressed }
                        val zoomChange = event.calculateZoom()
                        val panChange = event.calculatePan()
                        val centroid = event.calculateCentroid(useCurrent = false)
                        val shouldTransform = pressedCount >= 2 || scale > 1.001f || zoomChange != 1f
                        if (shouldTransform && viewport.width > 0 && viewport.height > 0) {
                            val oldScale = scale
                            val newScale = (oldScale * zoomChange).coerceIn(MIN_ZOOM, MAX_ZOOM)
                            if (newScale > 1.001f) {
                                val center = Offset(viewport.width / 2f, viewport.height / 2f)
                                val ratio = newScale / oldScale
                                val candidate = offset * ratio + (centroid - center) * (1f - ratio) + panChange
                                val maxX = (newScale - 1f) * viewport.width / 2f
                                val maxY = (newScale - 1f) * viewport.height / 2f
                                scale = newScale
                                offset = Offset(
                                    x = candidate.x.coerceIn(-maxX, maxX),
                                    y = candidate.y.coerceIn(-maxY, maxY),
                                )
                            } else {
                                scale = MIN_ZOOM
                                offset = Offset.Zero
                            }
                            if (pressedCount >= 2 || scale > 1.001f) {
                                event.changes.forEach { change ->
                                    if (change.positionChanged()) {
                                        change.consume()
                                    }
                                }
                            }
                        }
                    } while (event.changes.any { it.pressed })
                }
            }
            .pointerInput(item.id) {
                detectTapGestures(
                    onDoubleTap = { tap ->
                        if (viewport.width > 0 && viewport.height > 0) {
                            if (scale > 1.01f) {
                                scale = MIN_ZOOM
                                offset = Offset.Zero
                            } else {
                                val target = 2.5f
                                val center = Offset(viewport.width / 2f, viewport.height / 2f)
                                val raw = (tap - center) * (1f - target)
                                val maxX = (target - 1f) * viewport.width / 2f
                                val maxY = (target - 1f) * viewport.height / 2f
                                scale = target
                                offset = Offset(
                                    x = raw.x.coerceIn(-maxX, maxX),
                                    y = raw.y.coerceIn(-maxY, maxY),
                                )
                            }
                        }
                    },
                )
            },
        contentAlignment = Alignment.Center,
    ) {
        AssetImage(
            assetPath = item.assetPath,
            contentDescription = if (isVideo) {
                stringResource(R.string.viewer_cover_cd, item.title)
            } else {
                stringResource(R.string.viewer_image_cd, item.title)
            },
            modifier = Modifier
                .fillMaxSize()
                .graphicsLayer {
                    scaleX = scale
                    scaleY = scale
                    translationX = offset.x
                    translationY = offset.y
                },
            contentScale = ContentScale.Fit,
            cornerRadius = 0.dp,
            maxDecodePx = 1440,
            placeholderColor = Color(0xFF18181B),
            iconTint = Color.White.copy(alpha = 0.35f),
        )
    }
}

@Composable
private fun InfoSheet(
    item: GalleryItem,
    maxHeight: androidx.compose.ui.unit.Dp,
    onClose: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val shape = radii.sheetShape
    val isVideo = item.mediaType == MediaType.VIDEO
    val scrollState = rememberScrollState()

    Column(
        modifier = Modifier
            .widthIn(max = 560.dp)
            .fillMaxWidth()
            .heightIn(max = maxHeight)
            .shadow(
                elevation = 16.dp,
                shape = shape,
                clip = false,
                ambientColor = Color.Black.copy(alpha = 0.35f),
                spotColor = Color.Black.copy(alpha = 0.35f),
            )
            .clip(shape)
            .background(colors.surface)
            .border(1.dp, colors.border, shape)
            .navigationBarsPadding()
            .verticalScroll(scrollState)
            .padding(horizontal = 20.dp)
            .padding(top = 10.dp, bottom = 18.dp),
    ) {
        Box(
            modifier = Modifier
                .align(Alignment.CenterHorizontally)
                .width(36.dp)
                .height(4.dp)
                .clip(radii.capsuleShape)
                .background(colors.border),
        )
        Spacer(Modifier.height(12.dp))

        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = stringResource(
                        if (isVideo) R.string.viewer_info_title_video else R.string.viewer_info_title_image,
                    ),
                    style = FullfoldTheme.type.sectionTitle,
                    color = colors.textPrimary,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    text = stringResource(R.string.viewer_info_subtitle),
                    style = FullfoldTheme.type.caption,
                    color = colors.textSecondary,
                )
            }
            ReadOnlyBadge(text = stringResource(R.string.read_only))
            Spacer(Modifier.width(8.dp))
            IconActionButton(
                icon = Lucide.X,
                contentDescription = stringResource(R.string.close),
                onClick = onClose,
                size = 34.dp,
                iconSize = 17.dp,
                background = colors.surfaceSecondary,
                tint = colors.textPrimary,
            )
        }
        Spacer(Modifier.height(14.dp))

        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            AssetImage(
                assetPath = item.assetPath,
                contentDescription = null,
                modifier = Modifier
                    .size(64.dp),
                contentScale = ContentScale.Crop,
                cornerRadius = radii.control,
                maxDecodePx = 300,
            )
            Spacer(Modifier.width(12.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = item.title,
                    style = FullfoldTheme.type.itemTitle,
                    color = colors.textPrimary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(5.dp))
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                ) {
                    Icon(
                        imageVector = Lucide.Folder,
                        contentDescription = null,
                        tint = colors.textSecondary,
                        modifier = Modifier.size(12.dp),
                    )
                    Text(
                        text = item.folderName,
                        style = FullfoldTheme.type.caption,
                        color = colors.textSecondary,
                        maxLines = 1,
                    )
                }
            }
        }
        Spacer(Modifier.height(14.dp))
        FfHorizontalDivider()

        InfoRow(
            label = stringResource(R.string.field_title),
            value = item.title,
        )
        InfoRow(
            label = stringResource(R.string.field_type),
            value = stringResource(
                if (isVideo) R.string.field_type_video else R.string.field_type_image,
            ),
        )
        if (isVideo && item.durationSeconds != null) {
            InfoRow(
                label = stringResource(R.string.field_duration),
                value = formatDuration(item.durationSeconds),
            )
        }
        InfoRow(
            label = stringResource(R.string.field_dimensions),
            value = stringResource(R.string.dimensions_format, item.width, item.height),
        )
        InfoRow(
            label = stringResource(R.string.field_format),
            value = item.format,
        )
        InfoRow(
            label = stringResource(R.string.field_source),
            value = item.source,
        )
        InfoRow(
            label = stringResource(R.string.field_folder),
            value = item.folderName,
        )
        InfoRow(
            label = stringResource(R.string.field_tags),
            value = item.tags.joinToString(" · "),
        )
        InfoRow(
            label = stringResource(R.string.field_status),
            value = itemStatusLabel(item.status),
        )
        InfoRow(
            label = stringResource(R.string.field_cache_state),
            value = cacheStateDetailLabel(item.cacheState),
        )
        InfoRow(
            label = stringResource(R.string.field_added_at),
            value = formatDate(item.addedAt),
        )
        InfoRow(
            label = stringResource(R.string.field_size),
            value = formatBytes(item.fileSizeBytes),
            showDivider = false,
        )

        if (item.status == ItemStatus.TRASHED) {
            Spacer(Modifier.height(10.dp))
            ReadOnlyTrashNotice(text = stringResource(R.string.trash_note_item))
        }

        if (isVideo) {
            Spacer(Modifier.height(10.dp))
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(radii.controlShape)
                    .background(colors.accentSoft)
                    .padding(horizontal = 11.dp, vertical = 9.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(7.dp),
            ) {
                Icon(
                    imageVector = Lucide.Play,
                    contentDescription = null,
                    tint = colors.accentStrong,
                    modifier = Modifier.size(13.dp),
                )
                Text(
                    text = stringResource(R.string.viewer_video_note),
                    style = FullfoldTheme.type.caption,
                    color = colors.accentStrong,
                )
            }
        }
    }
}

@Composable
private fun InfoRow(
    label: String,
    value: String,
    showDivider: Boolean = true,
) {
    val colors = FullfoldTheme.colors
    Column {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(vertical = 10.dp),
            verticalAlignment = Alignment.Top,
        ) {
            Text(
                text = label,
                style = FullfoldTheme.type.caption,
                color = colors.textSecondary,
                modifier = Modifier.width(76.dp),
            )
            Spacer(Modifier.width(10.dp))
            Text(
                text = value,
                style = FullfoldTheme.type.bodyCompact,
                color = colors.textPrimary,
                modifier = Modifier.weight(1f),
            )
        }
        if (showDivider) {
            FfHorizontalDivider()
        }
    }
}
