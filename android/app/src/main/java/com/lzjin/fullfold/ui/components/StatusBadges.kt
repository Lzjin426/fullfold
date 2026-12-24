package com.lzjin.fullfold.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.composables.icons.lucide.CircleCheck
import com.composables.icons.lucide.CloudOff
import com.composables.icons.lucide.Lock
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.RefreshCw
import com.composables.icons.lucide.Trash2
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.CacheState
import com.lzjin.fullfold.data.ItemStatus
import com.lzjin.fullfold.ui.theme.FullfoldTheme

/** 缓存状态短标签：已缓存 / 未缓存 / 已过期。 */
@Composable
fun cacheStateShortLabel(state: CacheState): String = stringResource(
    when (state) {
        CacheState.CACHED -> R.string.cache_state_cached_short
        CacheState.UNCACHED -> R.string.cache_state_uncached_short
        CacheState.STALE -> R.string.cache_state_stale_short
    },
)

/** 缓存状态详情文案，用于信息面板解释离线可用性。 */
@Composable
fun cacheStateDetailLabel(state: CacheState): String = stringResource(
    when (state) {
        CacheState.CACHED -> R.string.cache_state_cached
        CacheState.UNCACHED -> R.string.cache_state_uncached
        CacheState.STALE -> R.string.cache_state_stale
    },
)

/** 条目生命周期标签：收件箱 / 已整理 / 归档 / 回收站。 */
@Composable
fun itemStatusLabel(status: ItemStatus): String = stringResource(
    when (status) {
        ItemStatus.INBOX -> R.string.status_inbox
        ItemStatus.NORMAL -> R.string.status_normal
        ItemStatus.ARCHIVED -> R.string.status_archive
        ItemStatus.TRASHED -> R.string.status_trash
    },
)

/**
 * 缓存状态胶囊：图片角标使用半透明深色底，普通卡片使用浅色描边。
 * [showCached] 为 false 时 CACHED 不渲染，保持列表清爽。
 */
@Composable
fun CacheStateChip(
    state: CacheState,
    modifier: Modifier = Modifier,
    onImage: Boolean = false,
    showCached: Boolean = false,
) {
    if (state == CacheState.CACHED && !showCached) return
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val label = cacheStateShortLabel(state)
    val icon = when (state) {
        CacheState.CACHED -> Lucide.CircleCheck
        CacheState.UNCACHED -> Lucide.CloudOff
        CacheState.STALE -> Lucide.RefreshCw
    }
    val shape = radii.capsuleShape
    val background = if (onImage) Color.Black.copy(alpha = 0.56f) else colors.surfaceSecondary
    val contentColor = if (onImage) Color.White else colors.textSecondary
    val iconTint = when {
        onImage -> Color.White
        state == CacheState.STALE -> colors.annotationYellow
        else -> colors.textTertiary
    }
    Row(
        modifier = modifier
            .clip(shape)
            .background(background)
            .then(if (onImage) Modifier else Modifier.border(1.dp, colors.border, shape))
            .padding(horizontal = 7.dp, vertical = 3.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = iconTint,
            modifier = Modifier.size(11.dp),
        )
        Text(
            text = label,
            style = FullfoldTheme.type.micro,
            color = contentColor,
            maxLines = 1,
        )
    }
}

/** 只读回收站提示条：明确“可查看、不可恢复/永久删除”。 */
@Composable
fun ReadOnlyTrashNotice(
    text: String,
    modifier: Modifier = Modifier,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    Row(
        modifier = modifier
            .fillMaxWidth()
            .clip(radii.controlShape)
            .background(colors.accentSoft)
            .padding(horizontal = 12.dp, vertical = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(
            imageVector = Lucide.Trash2,
            contentDescription = null,
            tint = colors.accentStrong,
            modifier = Modifier.size(14.dp),
        )
        Text(
            text = text,
            style = FullfoldTheme.type.caption,
            color = colors.accentStrong,
        )
        Spacer(Modifier.width(2.dp))
        Icon(
            imageVector = Lucide.Lock,
            contentDescription = null,
            tint = colors.accentStrong,
            modifier = Modifier.size(12.dp),
        )
    }
}

/** 分页底部：展示已加载边界，并提供显式「加载更多」。 */
@Composable
fun PagerFooter(
    shown: Int,
    total: Int,
    loadingMore: Boolean,
    onLoadMore: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = FullfoldTheme.colors
    val hasMore = shown < total
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(top = 8.dp, bottom = 12.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        if (hasMore) {
            Text(
                text = stringResource(R.string.pager_shown, shown, total),
                style = FullfoldTheme.type.caption,
                color = colors.textTertiary,
            )
            Spacer(Modifier.height(8.dp))
            FfButton(
                text = if (loadingMore) {
                    stringResource(R.string.pager_loading)
                } else {
                    stringResource(R.string.pager_load_more_remaining, total - shown)
                },
                onClick = onLoadMore,
                enabled = !loadingMore,
                style = FfButtonStyle.Secondary,
            )
        } else {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Box(
                    modifier = Modifier
                        .height(1.dp)
                        .width(24.dp)
                        .background(colors.divider),
                )
                Text(
                    text = stringResource(R.string.pager_shown_all, total),
                    style = FullfoldTheme.type.caption,
                    color = colors.textTertiary,
                )
                Box(
                    modifier = Modifier
                        .height(1.dp)
                        .width(24.dp)
                        .background(colors.divider),
                )
            }
        }
    }
}
