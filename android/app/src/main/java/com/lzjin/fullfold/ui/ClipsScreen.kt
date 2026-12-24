package com.lzjin.fullfold.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.composables.icons.lucide.Bookmark
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Sparkles
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.ClipSummary
import com.lzjin.fullfold.ui.components.AssetImage
import com.lzjin.fullfold.ui.components.EmptyState
import com.lzjin.fullfold.ui.components.FfCard
import com.lzjin.fullfold.ui.components.LoadingState
import com.lzjin.fullfold.ui.components.PageHeader
import com.lzjin.fullfold.ui.components.formatDate
import com.lzjin.fullfold.ui.theme.FullfoldTheme

@Composable
fun ClipsScreen(
    clips: List<ClipSummary>?,
    onOpenClip: (String) -> Unit,
) {
    val colors = FullfoldTheme.colors
    val gridState = rememberLazyGridState()
    val subtitle = clips?.let {
        stringResource(
            R.string.clips_subtitle,
            it.size,
            it.sumOf { clip -> clip.highlightCount },
        )
    }

    BoxWithConstraints(
        modifier = Modifier
            .fillMaxSize()
            .background(colors.background),
    ) {
        val horizontalPadding: Dp = if (maxWidth >= 720.dp) 28.dp else 20.dp
        val columns = if (maxWidth >= 760.dp) 2 else 1

        Column(modifier = Modifier.fillMaxSize()) {
            PageHeader(
                title = stringResource(R.string.clips_title),
                subtitle = subtitle,
                horizontalPadding = horizontalPadding,
            )

            when {
                clips == null -> LoadingState(
                    modifier = Modifier
                        .weight(1f)
                        .padding(top = 48.dp),
                )

                clips.isEmpty() -> EmptyState(
                    icon = Lucide.Bookmark,
                    title = stringResource(R.string.clips_empty_title),
                    body = stringResource(R.string.clips_empty_body),
                    modifier = Modifier
                        .weight(1f)
                        .align(Alignment.CenterHorizontally),
                )

                else -> LazyVerticalGrid(
                    columns = GridCells.Fixed(columns),
                    state = gridState,
                    modifier = Modifier
                        .fillMaxWidth()
                        .weight(1f),
                    contentPadding = PaddingValues(
                        start = horizontalPadding,
                        end = horizontalPadding,
                        top = 8.dp,
                        bottom = 24.dp,
                    ),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    items(
                        items = clips,
                        key = { it.id },
                    ) { clip ->
                        ClipCard(
                            clip = clip,
                            onClick = { onOpenClip(clip.id) },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ClipCard(
    clip: ClipSummary,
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
                .height(146.dp)
                .padding(10.dp),
            verticalAlignment = Alignment.Top,
        ) {
            AssetImage(
                assetPath = clip.coverAsset,
                contentDescription = null,
                modifier = Modifier
                    .width(116.dp)
                    .fillMaxHeight(),
                contentScale = ContentScale.Crop,
                cornerRadius = radii.control,
                maxDecodePx = 480,
            )
            Spacer(Modifier.width(13.dp))
            Column(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxHeight(),
            ) {
                Text(
                    text = clip.title,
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
                Spacer(Modifier.height(5.dp))
                Text(
                    text = clip.summary,
                    style = FullfoldTheme.type.smallBody,
                    color = colors.textSecondary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.weight(1f))
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Row(
                        modifier = Modifier
                            .clip(radii.capsuleShape)
                            .background(colors.accentSoft)
                            .padding(horizontal = 8.dp, vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Icon(
                            imageVector = Lucide.Sparkles,
                            contentDescription = null,
                            tint = colors.accentStrong,
                            modifier = Modifier.size(12.dp),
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
