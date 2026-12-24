package com.lzjin.fullfold.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Sparkles
import com.composables.icons.lucide.Trash2
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.CacheState
import com.lzjin.fullfold.data.ClipSummary
import com.lzjin.fullfold.data.ItemStatus
import com.lzjin.fullfold.ui.shouldShowReadingMinutes
import com.lzjin.fullfold.ui.theme.FullfoldTheme

/**
 * 剪藏卡片（v3 版式）：左侧标题/摘要/来源日期/徽标，右侧封面。
 * 标题使用 Heading 断行策略避免孤字，摘要与徽标之间固定保留 16dp 间距。
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ClipCard(
    clip: ClipSummary,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    selected: Boolean = false,
    highlightQuery: String? = null,
    coverWidth: Dp = 90.dp,
    coverHeight: Dp = 94.dp,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val titleText: AnnotatedString = if (highlightQuery.isNullOrBlank()) {
        AnnotatedString(clip.title)
    } else {
        highlightMatches(clip.title, highlightQuery, colors.accentStrong)
    }
    val titleStyle = FullfoldTheme.type.itemTitle.copy(
        fontSize = 16.sp,
        lineHeight = 23.sp,
        lineBreak = LineBreak.Heading,
    )
    FfCard(
        modifier = modifier.fillMaxWidth(),
        onClick = onClick,
        shape = radii.cardShape,
        borderColor = if (selected) colors.accent else colors.cardBorder,
        elevation = if (selected) 0.dp else if (colors.isDark) 0.dp else 1.dp,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(12.dp),
            verticalAlignment = Alignment.Top,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = titleText,
                    style = titleStyle,
                    color = colors.textPrimary,
                    maxLines = 2,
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
                Spacer(Modifier.height(7.dp))
                val publishedDate = formatDate(clip.publishedAt)
                Text(
                    text = if (clip.source.isNotBlank()) {
                        stringResource(R.string.clips_source_date, clip.source, publishedDate)
                    } else {
                        publishedDate
                    },
                    style = FullfoldTheme.type.caption,
                    color = colors.textSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(16.dp))
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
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
                    if (shouldShowReadingMinutes(clip.readingMinutes)) {
                        Text(
                            text = stringResource(R.string.reading_minutes, clip.readingMinutes),
                            style = FullfoldTheme.type.micro,
                            color = colors.textTertiary,
                            maxLines = 1,
                        )
                    }
                    if (clip.cacheState != CacheState.CACHED) {
                        CacheStateChip(state = clip.cacheState)
                    }
                    if (clip.status == ItemStatus.TRASHED) {
                        Row(
                            modifier = Modifier
                                .clip(radii.capsuleShape)
                                .border(1.dp, colors.border, radii.capsuleShape)
                                .padding(horizontal = 7.dp, vertical = 3.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Icon(
                                imageVector = Lucide.Trash2,
                                contentDescription = null,
                                tint = colors.textTertiary,
                                modifier = Modifier.size(11.dp),
                            )
                            Text(
                                text = stringResource(R.string.status_trash),
                                style = FullfoldTheme.type.micro,
                                color = colors.textSecondary,
                                maxLines = 1,
                            )
                        }
                    }
                }
            }
            Spacer(Modifier.width(12.dp))
            AssetImage(
                assetPath = clip.coverAsset,
                contentDescription = null,
                modifier = Modifier
                    .width(coverWidth)
                    .height(coverHeight),
                contentScale = ContentScale.Crop,
                cornerRadius = radii.small,
                maxDecodePx = 360,
            )
        }
    }
}
