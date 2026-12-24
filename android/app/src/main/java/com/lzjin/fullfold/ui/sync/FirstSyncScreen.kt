package com.lzjin.fullfold.ui.sync

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.composables.icons.lucide.ArrowLeft
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.RefreshCw
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.CloudSyncState
import com.lzjin.fullfold.data.SyncStatus
import com.lzjin.fullfold.ui.components.FfButton
import com.lzjin.fullfold.ui.components.FfButtonStyle
import com.lzjin.fullfold.ui.components.IconActionButton
import com.lzjin.fullfold.ui.theme.FullfoldTheme

/** 首次同步进度页：8→29 项模拟进度；离开页面后由控制器继续。 */
@Composable
fun FirstSyncScreen(
    syncState: CloudSyncState,
    onBack: () -> Unit,
    onLeave: (openGallery: Boolean) -> Unit,
) {
    val colors = FullfoldTheme.colors
    val complete = syncState.status == SyncStatus.SYNCED && syncState.syncedCount >= syncState.totalCount
    val fraction = if (complete) {
        1f
    } else {
        syncState.syncedCount.toFloat() / syncState.totalCount.toFloat()
    }

    SyncOverlayPage(title = null, onBack = null) {
        Row(modifier = Modifier.fillMaxWidth()) {
            IconActionButton(
                icon = Lucide.ArrowLeft,
                contentDescription = stringResource(R.string.back),
                onClick = onBack,
                background = Color.Transparent,
            )
        }
        Spacer(Modifier.height(40.dp))
        Column(
            modifier = Modifier.fillMaxWidth(),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Box(
                modifier = Modifier
                    .size(72.dp)
                    .clip(CircleShape)
                    .background(colors.accentSoft),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Lucide.RefreshCw,
                    contentDescription = null,
                    tint = colors.accent,
                    modifier = Modifier.size(30.dp),
                )
            }
            Spacer(Modifier.height(18.dp))
            Text(
                text = stringResource(
                    if (complete) R.string.first_sync_title_done else R.string.first_sync_title_running,
                ),
                style = FullfoldTheme.type.pageTitle,
                color = colors.textPrimary,
                textAlign = TextAlign.Center,
            )
            Spacer(Modifier.height(18.dp))
            Text(
                text = stringResource(R.string.first_sync_progress, syncState.syncedCount, syncState.totalCount),
                style = FullfoldTheme.type.label,
                color = colors.textSecondary,
            )
            Spacer(Modifier.height(8.dp))
            SyncProgressBar(fraction = fraction, height = 8)
            Spacer(Modifier.height(14.dp))
            Text(
                text = stringResource(
                    if (complete) R.string.first_sync_body_done else R.string.first_sync_body_running,
                ),
                style = FullfoldTheme.type.bodyCompact,
                color = colors.textSecondary,
                textAlign = TextAlign.Center,
            )
            Spacer(Modifier.height(26.dp))
            FfButton(
                text = stringResource(
                    if (complete) R.string.first_sync_cta_done else R.string.first_sync_cta_running,
                ),
                onClick = { onLeave(complete) },
                modifier = Modifier.fillMaxWidth(),
                style = FfButtonStyle.Primary,
            )
        }
    }
}
