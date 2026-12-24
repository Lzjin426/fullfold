package com.lzjin.fullfold.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Play
import com.composables.icons.lucide.Trash2
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.CacheState
import com.lzjin.fullfold.data.GalleryItem
import com.lzjin.fullfold.data.ItemStatus
import com.lzjin.fullfold.data.MediaType
import com.lzjin.fullfold.ui.theme.FullfoldTheme

/**
 * 图库 / 搜索结果共用的只读素材磁贴：
 * 无标题、无收藏星标，按 v3 仅保留视频时长角标、缓存状态角标与回收站标记。
 */
@Composable
fun GalleryTile(
    item: GalleryItem,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    cornerRadius: Dp = 10.dp,
    aspectRatio: Float = 1f,
    maxDecodePx: Int = 480,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val shape = RoundedCornerShape(cornerRadius)
    val isVideo = item.mediaType == MediaType.VIDEO
    val duration = item.durationSeconds?.let { formatDuration(it) }
    val description = if (isVideo && duration != null) {
        stringResource(R.string.cd_gallery_video_item, item.title, duration)
    } else {
        stringResource(R.string.cd_gallery_item, item.title)
    }

    Box(
        modifier = modifier
            .fillMaxWidth()
            .aspectRatio(aspectRatio)
            .clip(shape)
            .clickable(role = Role.Button, onClick = onClick),
    ) {
        AssetImage(
            assetPath = item.assetPath,
            contentDescription = description,
            modifier = Modifier.fillMaxSize(),
            contentScale = ContentScale.Crop,
            cornerRadius = cornerRadius,
            maxDecodePx = maxDecodePx,
        )
        Box(
            modifier = Modifier
                .matchParentSize()
                .border(1.dp, colors.cardBorder, shape),
        )
        if (isVideo && duration != null) {
            Row(
                modifier = Modifier
                    .align(Alignment.BottomEnd)
                    .padding(7.dp)
                    .clip(radii.capsuleShape)
                    .background(Color.Black.copy(alpha = 0.62f))
                    .padding(horizontal = 6.dp, vertical = 2.5.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                Icon(
                    imageVector = Lucide.Play,
                    contentDescription = null,
                    tint = Color.White,
                    modifier = Modifier.size(10.dp),
                )
                Text(
                    text = duration,
                    style = FullfoldTheme.type.micro,
                    color = Color.White,
                    maxLines = 1,
                )
            }
        }
        if (item.cacheState != CacheState.CACHED) {
            CacheStateChip(
                state = item.cacheState,
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .padding(6.dp),
                onImage = true,
            )
        }
        if (item.status == ItemStatus.TRASHED) {
            Box(
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .padding(6.dp)
                    .clip(radii.capsuleShape)
                    .background(Color.Black.copy(alpha = 0.56f))
                    .padding(horizontal = 6.dp, vertical = 4.dp),
            ) {
                Icon(
                    imageVector = Lucide.Trash2,
                    contentDescription = stringResource(R.string.status_trash),
                    tint = Color.White,
                    modifier = Modifier.size(11.dp),
                )
            }
        }
    }
}
