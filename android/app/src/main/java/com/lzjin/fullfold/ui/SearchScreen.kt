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
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Search
import com.composables.icons.lucide.Sparkles
import com.composables.icons.lucide.X
import com.lzjin.fullfold.R
import com.lzjin.fullfold.SearchUiState
import com.lzjin.fullfold.data.CloudSyncState
import com.lzjin.fullfold.data.GalleryItem
import com.lzjin.fullfold.data.SearchResults
import com.lzjin.fullfold.data.SearchScope
import com.lzjin.fullfold.ui.components.ClipCard
import com.lzjin.fullfold.ui.components.EmptyState
import com.lzjin.fullfold.ui.components.FfCard
import com.lzjin.fullfold.ui.components.FfChip
import com.lzjin.fullfold.ui.components.GalleryTile
import com.lzjin.fullfold.ui.components.LoadingState
import com.lzjin.fullfold.ui.components.TopBar
import com.lzjin.fullfold.ui.sync.HomeSyncBanner
import com.lzjin.fullfold.ui.theme.FullfoldTheme

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SearchScreen(
    wideLayout: Boolean,
    syncState: CloudSyncState,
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
        val horizontalPadding: Dp = if (maxWidth >= 720.dp) 24.dp else 16.dp
        val resultColumns = if (maxWidth < 520.dp) 3 else 5

        Column(modifier = Modifier.fillMaxSize()) {
            TopBar(
                title = stringResource(R.string.search_title),
                horizontalPadding = horizontalPadding,
            )

            HomeSyncBanner(
                state = syncState,
                modifier = Modifier.padding(horizontal = horizontalPadding, vertical = 4.dp),
            )

            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f)
                    .widthIn(max = 920.dp)
                    .align(Alignment.CenterHorizontally)
                    .padding(horizontal = horizontalPadding),
            ) {
                SearchField(
                    value = state.query,
                    onValueChange = onQueryChange,
                    onClear = onClearSearch,
                )
                if (!wideLayout) {
                    TextTabs(
                        tabs = listOf(
                            TextTab("all", stringResource(R.string.scope_all)),
                            TextTab("gallery", stringResource(R.string.scope_gallery)),
                            TextTab("clips", stringResource(R.string.scope_clips)),
                        ),
                        selectedKey = when (state.scope) {
                            SearchScope.ALL -> "all"
                            SearchScope.GALLERY -> "gallery"
                            SearchScope.CLIPS -> "clips"
                        },
                        onSelect = { key ->
                            onScopeChange(
                                when (key) {
                                    "gallery" -> SearchScope.GALLERY
                                    "clips" -> SearchScope.CLIPS
                                    else -> SearchScope.ALL
                                },
                            )
                        },
                        modifier = Modifier.padding(top = 4.dp),
                        divider = true,
                    )
                }
                Spacer(Modifier.height(4.dp))

                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .weight(1f),
                ) {
                    val query = state.query.trim()
                    val results = state.results
                    when {
                        state.query.isBlank() -> SearchPrompt(onSuggestionClick = onQueryChange)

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
                            query = query,
                            columns = resultColumns,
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
            .padding(top = 8.dp, bottom = 36.dp),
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
                            text = stringResource(R.string.search_prompt_subtitle),
                            style = FullfoldTheme.type.caption,
                            color = colors.textSecondary,
                        )
                    }
                }
                Spacer(Modifier.height(14.dp))
                Text(
                    text = stringResource(R.string.search_prompt_body),
                    style = FullfoldTheme.type.bodyCompact,
                    color = colors.textSecondary,
                )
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
        Spacer(Modifier.height(12.dp))
        Row(
            modifier = Modifier.padding(horizontal = 6.dp),
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Icon(
                imageVector = Lucide.Search,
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
    results: SearchResults,
    query: String,
    columns: Int,
    onOpenGalleryResults: (List<GalleryItem>, Int) -> Unit,
    onOpenClip: (String) -> Unit,
) {
    val colors = FullfoldTheme.colors
    val listState = rememberLazyListState()
    val galleryRows = results.gallery.chunked(columns)

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        state = listState,
        contentPadding = PaddingValues(bottom = 36.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (results.gallery.isNotEmpty()) {
            item(key = "header_gallery") {
                ResultHeader(
                    title = stringResource(R.string.search_result_gallery),
                    countText = stringResource(R.string.search_result_count_items, results.gallery.size),
                )
            }
            itemsIndexed(
                items = galleryRows,
                key = { rowIndex, _ -> "gallery_row_$rowIndex" },
            ) { rowIndex, rowItems ->
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    rowItems.forEachIndexed { col, item ->
                        val index = rowIndex * columns + col
                        GalleryTile(
                            item = item,
                            onClick = { onOpenGalleryResults(results.gallery, index) },
                            modifier = Modifier.weight(1f),
                            cornerRadius = 10.dp,
                            aspectRatio = 1f,
                            maxDecodePx = 360,
                        )
                    }
                    repeat(columns - rowItems.size) {
                        Spacer(Modifier.weight(1f))
                    }
                }
            }
        }
        if (results.clips.isNotEmpty()) {
            item(key = "header_clips") {
                if (results.gallery.isNotEmpty()) {
                    Spacer(Modifier.height(4.dp))
                }
                ResultHeader(
                    title = stringResource(R.string.search_result_clips),
                    countText = stringResource(R.string.search_result_count_clips, results.clips.size),
                )
            }
            itemsIndexed(
                items = results.clips,
                key = { _, clip -> "clip_${clip.id}" },
            ) { _, clip ->
                ClipCard(
                    clip = clip,
                    onClick = { onOpenClip(clip.id) },
                    highlightQuery = query,
                )
            }
        }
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

@Composable
private fun ResultHeader(
    title: String,
    countText: String,
) {
    val colors = FullfoldTheme.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = 6.dp, bottom = 2.dp, start = 2.dp, end = 2.dp),
        verticalAlignment = Alignment.Bottom,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = title,
            style = FullfoldTheme.type.itemTitle,
            color = colors.textPrimary,
        )
        Text(
            text = countText,
            style = FullfoldTheme.type.caption,
            color = colors.textSecondary,
            modifier = Modifier.padding(bottom = 2.dp),
        )
    }
}
