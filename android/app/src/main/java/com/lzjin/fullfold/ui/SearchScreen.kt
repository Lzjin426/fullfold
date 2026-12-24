package com.lzjin.fullfold.ui

import androidx.activity.compose.BackHandler
import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.composables.icons.lucide.Bookmark
import com.composables.icons.lucide.Images
import com.composables.icons.lucide.Layers
import com.composables.icons.lucide.Lock
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Play
import com.composables.icons.lucide.Search
import com.composables.icons.lucide.Sparkles
import com.composables.icons.lucide.Star
import com.composables.icons.lucide.X
import com.lzjin.fullfold.R
import com.lzjin.fullfold.SearchUiState
import com.lzjin.fullfold.data.ClipSummary
import com.lzjin.fullfold.data.GalleryItem
import com.lzjin.fullfold.data.MediaType
import com.lzjin.fullfold.data.SearchScope
import com.lzjin.fullfold.ui.components.AssetImage
import com.lzjin.fullfold.ui.components.EmptyState
import com.lzjin.fullfold.ui.components.FfCard
import com.lzjin.fullfold.ui.components.FfChip
import com.lzjin.fullfold.ui.components.LoadingState
import com.lzjin.fullfold.ui.components.PageHeader
import com.lzjin.fullfold.ui.components.formatDate
import com.lzjin.fullfold.ui.components.highlightMatches
import com.lzjin.fullfold.ui.theme.FullfoldTheme

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SearchScreen(
    state: SearchUiState,
    onQueryChange: (String) -> Unit,
    onScopeChange: (SearchScope) -> Unit,
    onClearSearch: () -> Unit,
    onOpenGalleryResults: (List<GalleryItem>, Int) -> Unit,
    onOpenClip: (String) -> Unit,
) {
    val colors = FullfoldTheme.colors

    BackHandler(enabled = state.query.isNotEmpty()) {
        onClearSearch()
    }

    BoxWithConstraints(
        modifier = Modifier
            .fillMaxSize()
            .background(colors.background),
    ) {
        val horizontalPadding: Dp = if (maxWidth >= 720.dp) 28.dp else 20.dp

        Column(modifier = Modifier.fillMaxSize()) {
            PageHeader(
                title = stringResource(R.string.search_title),
                subtitle = stringResource(R.string.search_subtitle),
                horizontalPadding = horizontalPadding,
            )

            Column(
                modifier = Modifier
                    .weight(1f)
                    .widthIn(max = 820.dp)
                    .fillMaxWidth()
                    .align(Alignment.CenterHorizontally)
                    .padding(horizontal = horizontalPadding),
            ) {
                SearchField(
                    value = state.query,
                    onValueChange = onQueryChange,
                    onClear = onClearSearch,
                )
                Spacer(Modifier.height(10.dp))
                SearchScopeSwitch(
                    selected = state.scope,
                    onSelect = onScopeChange,
                )
                Spacer(Modifier.height(10.dp))

                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .weight(1f),
                ) {
                    val query = state.query.trim()
                    val results = state.results
                    when {
                        state.query.isBlank() -> SearchPrompt(onSuggestionClick = onQueryChange)

                        state.loading && results == null -> LoadingState(
                            modifier = Modifier
                                .align(Alignment.TopCenter)
                                .padding(top = 48.dp),
                        )

                        results == null -> LoadingState(
                            modifier = Modifier
                                .align(Alignment.TopCenter)
                                .padding(top = 48.dp),
                        )

                        results.total == 0 -> EmptyState(
                            icon = Lucide.Search,
                            title = stringResource(R.string.search_empty_title),
                            body = stringResource(R.string.search_empty_body, query),
                            actionLabel = stringResource(R.string.search_empty_action),
                            onAction = onClearSearch,
                            modifier = Modifier.align(Alignment.TopCenter),
                        )

                        else -> SearchResultList(
                            results = results,
                            query = state.query,
                            onOpenGalleryResults = onOpenGalleryResults,
                            onOpenClip = onOpenClip,
                        )
                    }
                }
            }
        }
    }
}

@Suppress("DEPRECATION")
@Composable
private fun SearchField(
    value: String,
    onValueChange: (String) -> Unit,
    onClear: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val shape = radii.controlShape
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    val borderColor by animateColorAsState(
        targetValue = if (focused) colors.accent else colors.border,
        label = "searchFieldBorder",
    )
    val keyboardController = LocalSoftwareKeyboardController.current
    val textStyle = FullfoldTheme.type.bodyCompact.copy(
        fontSize = 15.sp,
        lineHeight = 21.sp,
        color = colors.textPrimary,
    )

    BasicTextField(
        value = value,
        onValueChange = onValueChange,
        modifier = Modifier.fillMaxWidth(),
        singleLine = true,
        textStyle = textStyle,
        cursorBrush = SolidColor(colors.accent),
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        keyboardActions = KeyboardActions(onSearch = { keyboardController?.hide() }),
        interactionSource = interactionSource,
        decorationBox = { innerTextField ->
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(48.dp)
                    .clip(shape)
                    .background(colors.surfaceSecondary)
                    .border(1.dp, borderColor, shape)
                    .padding(start = 14.dp, end = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    imageVector = Lucide.Search,
                    contentDescription = null,
                    tint = if (focused) colors.accent else colors.textTertiary,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(Modifier.width(9.dp))
                Box(
                    modifier = Modifier.weight(1f),
                    contentAlignment = Alignment.CenterStart,
                ) {
                    if (value.isEmpty()) {
                        Text(
                            text = stringResource(R.string.search_placeholder),
                            style = textStyle,
                            color = colors.textTertiary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    innerTextField()
                }
                if (value.isNotEmpty()) {
                    Box(
                        modifier = Modifier
                            .size(32.dp)
                            .clip(CircleShape)
                            .clickable(role = Role.Button, onClick = onClear),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = Lucide.X,
                            contentDescription = stringResource(R.string.search_clear_cd),
                            tint = colors.textSecondary,
                            modifier = Modifier.size(15.dp),
                        )
                    }
                }
            }
        },
    )
}

@Composable
private fun SearchScopeSwitch(
    selected: SearchScope,
    onSelect: (SearchScope) -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val options = listOf(
        Triple(SearchScope.ALL, R.string.scope_all, Lucide.Layers),
        Triple(SearchScope.GALLERY, R.string.scope_gallery, Lucide.Images),
        Triple(SearchScope.CLIPS, R.string.scope_clips, Lucide.Bookmark),
    )
    val shape = radii.controlShape
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(colors.surfaceSecondary)
            .border(1.dp, colors.border, shape)
            .padding(3.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        options.forEach { (scope, labelRes, icon) ->
            val isSelected = scope == selected
            val segmentColor by animateColorAsState(
                targetValue = if (isSelected) colors.surfaceRaised else Color.Transparent,
                label = "scopeSegmentBackground",
            )
            val foreground by animateColorAsState(
                targetValue = if (isSelected) colors.accentStrong else colors.textSecondary,
                label = "scopeSegmentForeground",
            )
            val border by animateColorAsState(
                targetValue = if (isSelected) colors.cardBorder else Color.Transparent,
                label = "scopeSegmentBorder",
            )
            Row(
                modifier = Modifier
                    .weight(1f)
                    .height(34.dp)
                    .clip(radii.smallShape)
                    .background(segmentColor)
                    .border(1.dp, border, radii.smallShape)
                    .selectable(
                        selected = isSelected,
                        role = Role.Tab,
                        onClick = { onSelect(scope) },
                    )
                    .semantics { this.selected = isSelected },
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.Center,
            ) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = foreground,
                    modifier = Modifier.size(13.dp),
                )
                Spacer(Modifier.width(5.dp))
                Text(
                    text = stringResource(labelRes),
                    style = FullfoldTheme.type.label,
                    color = foreground,
                    maxLines = 1,
                )
            }
        }
    }
}

@Composable
private fun SearchPrompt(
    onSuggestionClick: (String) -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val suggestions = listOf(
        stringResource(R.string.search_suggestion_1),
        stringResource(R.string.search_suggestion_2),
        stringResource(R.string.search_suggestion_3),
        stringResource(R.string.search_suggestion_4),
        stringResource(R.string.search_suggestion_5),
        stringResource(R.string.search_suggestion_6),
    )
    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(top = 6.dp, bottom = 24.dp),
    ) {
        FfCard(
            modifier = Modifier.fillMaxWidth(),
            shape = radii.heroShape,
        ) {
            Column(modifier = Modifier.padding(18.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Box(
                        modifier = Modifier
                            .size(40.dp)
                            .clip(CircleShape)
                            .background(colors.accentSoft),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = Lucide.Sparkles,
                            contentDescription = null,
                            tint = colors.accentStrong,
                            modifier = Modifier.size(19.dp),
                        )
                    }
                    Spacer(Modifier.width(12.dp))
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = stringResource(R.string.search_prompt_title),
                            style = FullfoldTheme.type.sectionTitle,
                            color = colors.textPrimary,
                        )
                        Spacer(Modifier.height(2.dp))
                        Text(
                            text = stringResource(R.string.search_prompt_body),
                            style = FullfoldTheme.type.caption,
                            color = colors.textSecondary,
                        )
                    }
                }
                Spacer(Modifier.height(16.dp))
                Text(
                    text = stringResource(R.string.search_suggestions_label),
                    style = FullfoldTheme.type.captionMedium,
                    color = colors.textSecondary,
                )
                Spacer(Modifier.height(10.dp))
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    suggestions.forEach { keyword ->
                        FfChip(
                            text = keyword,
                            selected = false,
                            onClick = { onSuggestionClick(keyword) },
                            leadingIcon = Lucide.Search,
                            compact = true,
                        )
                    }
                }
            }
        }
        Spacer(Modifier.height(14.dp))
        Row(
            modifier = Modifier.padding(horizontal = 6.dp),
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Icon(
                imageVector = Lucide.Lock,
                contentDescription = null,
                tint = colors.textTertiary,
                modifier = Modifier
                    .padding(top = 1.dp)
                    .size(13.dp),
            )
            Text(
                text = stringResource(R.string.search_tip),
                style = FullfoldTheme.type.caption,
                color = colors.textTertiary,
            )
        }
    }
}

@Composable
private fun SearchResultList(
    results: com.lzjin.fullfold.data.SearchResults,
    query: String,
    onOpenGalleryResults: (List<GalleryItem>, Int) -> Unit,
    onOpenClip: (String) -> Unit,
) {
    val listState = rememberLazyListState()
    val colors = FullfoldTheme.colors
    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        state = listState,
        contentPadding = PaddingValues(bottom = 24.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (results.gallery.isNotEmpty()) {
            item(key = "header_gallery") {
                ResultHeader(
                    icon = Lucide.Images,
                    title = stringResource(R.string.search_result_gallery),
                    count = results.gallery.size,
                )
            }
            itemsIndexed(
                items = results.gallery,
                key = { _, item -> "gallery_${item.id}" },
            ) { index, item ->
                GalleryResultRow(
                    item = item,
                    query = query,
                    onClick = { onOpenGalleryResults(results.gallery, index) },
                )
            }
        }
        if (results.clips.isNotEmpty()) {
            item(key = "header_clips") {
                if (results.gallery.isNotEmpty()) {
                    Spacer(Modifier.height(8.dp))
                }
                ResultHeader(
                    icon = Lucide.Bookmark,
                    title = stringResource(R.string.search_result_clips),
                    count = results.clips.size,
                )
            }
            itemsIndexed(
                items = results.clips,
                key = { _, clip -> "clip_${clip.id}" },
            ) { _, clip ->
                ClipResultRow(
                    clip = clip,
                    query = query,
                    onClick = { onOpenClip(clip.id) },
                )
            }
        }
        if (results.gallery.isNotEmpty() && results.clips.isNotEmpty()) {
            item(key = "result_footer") {
                Text(
                    text = stringResource(R.string.search_tip),
                    style = FullfoldTheme.type.caption,
                    color = colors.textTertiary,
                    modifier = Modifier.padding(top = 10.dp, start = 4.dp, end = 4.dp),
                )
            }
        }
    }
}

@Composable
private fun ResultHeader(
    icon: ImageVector,
    title: String,
    count: Int,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = 6.dp, bottom = 2.dp, start = 2.dp, end = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(7.dp),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = colors.accent,
            modifier = Modifier.size(15.dp),
        )
        Text(
            text = title,
            style = FullfoldTheme.type.itemTitle,
            color = colors.textPrimary,
        )
        Text(
            text = count.toString(),
            style = FullfoldTheme.type.micro,
            color = colors.accentStrong,
            modifier = Modifier
                .clip(radii.capsuleShape)
                .background(colors.accentSoft)
                .padding(horizontal = 7.dp, vertical = 2.dp),
        )
    }
}

@Composable
private fun GalleryResultRow(
    item: GalleryItem,
    query: String,
    onClick: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val isVideo = item.mediaType == MediaType.VIDEO
    val videoLabel = stringResource(R.string.media_type_video)
    val meta = buildString {
        if (isVideo) {
            append(videoLabel)
            append(" · ")
        }
        append(item.folderName)
        if (item.tags.isNotEmpty()) {
            append(" · ")
            append(item.tags.take(2).joinToString(" · "))
        }
    }
    FfCard(
        modifier = Modifier.fillMaxWidth(),
        onClick = onClick,
        shape = radii.cardShape,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier.size(56.dp),
                contentAlignment = Alignment.Center,
            ) {
                AssetImage(
                    assetPath = item.assetPath,
                    contentDescription = null,
                    modifier = Modifier.fillMaxSize(),
                    cornerRadius = radii.small,
                    maxDecodePx = 300,
                )
                if (isVideo) {
                    Box(
                        modifier = Modifier
                            .size(22.dp)
                            .clip(CircleShape)
                            .background(Color.Black.copy(alpha = 0.45f)),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = Lucide.Play,
                            contentDescription = null,
                            tint = Color.White,
                            modifier = Modifier.size(10.dp),
                        )
                    }
                }
            }
            Spacer(Modifier.width(12.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = highlightMatches(item.title, query, colors.accentStrong),
                    style = FullfoldTheme.type.itemTitle,
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(4.dp))
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        text = meta,
                        style = FullfoldTheme.type.caption,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    if (item.isFavorite) {
                        Spacer(Modifier.width(6.dp))
                        Icon(
                            imageVector = Lucide.Star,
                            contentDescription = stringResource(R.string.cd_favorite),
                            tint = colors.favorite,
                            modifier = Modifier.size(13.dp),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ClipResultRow(
    clip: ClipSummary,
    query: String,
    onClick: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    FfCard(
        modifier = Modifier.fillMaxWidth(),
        onClick = onClick,
        shape = radii.cardShape,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(10.dp),
            verticalAlignment = Alignment.Top,
        ) {
            AssetImage(
                assetPath = clip.coverAsset,
                contentDescription = null,
                modifier = Modifier.size(64.dp),
                cornerRadius = radii.small,
                maxDecodePx = 300,
            )
            Spacer(Modifier.width(12.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = highlightMatches(clip.title, query, colors.accentStrong),
                    style = FullfoldTheme.type.itemTitle,
                    color = colors.textPrimary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(3.dp))
                Text(
                    text = stringResource(
                        R.string.clips_source_date,
                        clip.source,
                        formatDate(clip.publishedAt),
                    ),
                    style = FullfoldTheme.type.caption,
                    color = colors.textSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(4.dp))
                Text(
                    text = clip.summary,
                    style = FullfoldTheme.type.smallBody,
                    color = colors.textSecondary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(6.dp))
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Row(
                        modifier = Modifier
                            .clip(radii.capsuleShape)
                            .background(colors.accentSoft)
                            .padding(horizontal = 7.dp, vertical = 3.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Icon(
                            imageVector = Lucide.Sparkles,
                            contentDescription = null,
                            tint = colors.accentStrong,
                            modifier = Modifier.size(11.dp),
                        )
                        Text(
                            text = stringResource(R.string.count_highlights, clip.highlightCount),
                            style = FullfoldTheme.type.micro,
                            color = colors.accentStrong,
                            maxLines = 1,
                        )
                    }
                    Text(
                        text = stringResource(R.string.reading_minutes, clip.readingMinutes),
                        style = FullfoldTheme.type.micro,
                        color = colors.textTertiary,
                        maxLines = 1,
                    )
                }
            }
        }
    }
}
