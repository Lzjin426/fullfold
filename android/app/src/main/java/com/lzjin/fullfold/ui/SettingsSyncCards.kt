package com.lzjin.fullfold.ui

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
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.composables.icons.lucide.Cloud
import com.composables.icons.lucide.HardDrive
import com.composables.icons.lucide.Images
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.RefreshCw
import com.composables.icons.lucide.Server
import com.lzjin.fullfold.DemoEmptyPreview
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.CloudSyncState
import com.lzjin.fullfold.data.SyncStatus
import com.lzjin.fullfold.ui.components.FfButton
import com.lzjin.fullfold.ui.components.FfButtonStyle
import com.lzjin.fullfold.ui.components.FfHorizontalDivider
import com.lzjin.fullfold.ui.sync.SyncDemoSwitcher
import com.lzjin.fullfold.ui.sync.SyncProgressBar
import com.lzjin.fullfold.ui.sync.SyncStatusBadge
import com.lzjin.fullfold.ui.sync.providerIcon
import com.lzjin.fullfold.ui.theme.FullfoldTheme

/** 设置页演示与模拟卡：空图库/空剪藏空态预览（仅演示，走正常空态代码路径，不删除演示数据）+ FFI 只读链路入口。 */
@Composable
internal fun DemoEmptyCard(
    preview: DemoEmptyPreview,
    compact: Boolean,
    onSelect: (DemoEmptyPreview) -> Unit,
    onOpenFfiReadOnly: () -> Unit,
) {
    SettingsCard(
        icon = Lucide.Images,
        title = stringResource(R.string.settings_demo_title),
        compact = compact,
    ) {
        SyncDemoSwitcher(
            label = stringResource(R.string.settings_demo_empty_label),
            options = listOf(
                stringResource(R.string.settings_demo_empty_normal),
                stringResource(R.string.settings_demo_empty_gallery),
                stringResource(R.string.settings_demo_empty_clips),
            ),
            selectedIndex = DemoEmptyPreview.entries.indexOf(preview),
            onSelect = { index -> onSelect(DemoEmptyPreview.entries[index]) },
            note = stringResource(R.string.settings_demo_empty_note),
        )
        Spacer(Modifier.height(if (compact) 8.dp else 12.dp))
        FfHorizontalDivider()
        Spacer(Modifier.height(if (compact) 8.dp else 10.dp))
        Text(
            text = stringResource(R.string.ffi_entry_note),
            style = FullfoldTheme.type.caption,
            color = FullfoldTheme.colors.textSecondary,
        )
        Spacer(Modifier.height(if (compact) 7.dp else 9.dp))
        FfButton(
            text = stringResource(R.string.ffi_entry_button),
            onClick = onOpenFfiReadOnly,
            modifier = Modifier.fillMaxWidth(),
            style = FfButtonStyle.Secondary,
            leadingIcon = Lucide.Server,
        )
    }
}

/** 设置页同步卡（未连接）：状态胶囊 + 说明 + 连接入口。 */
@Composable
internal fun SyncCardUnconnected(
    compact: Boolean,
    onConnect: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    SettingsCard(
        icon = Lucide.Cloud,
        title = stringResource(R.string.settings_sync_title),
        compact = compact,
        trailing = {
            StatusPill(
                text = stringResource(R.string.settings_sync_status),
                showDot = true,
            )
        },
    ) {
        Text(
            text = stringResource(R.string.settings_sync_unconnected_desc),
            style = FullfoldTheme.type.bodyCompact,
            color = colors.textSecondary,
        )
        Spacer(Modifier.height(if (compact) 8.dp else 12.dp))
        FfButton(
            text = stringResource(R.string.sync_connect_cta),
            onClick = onConnect,
            modifier = Modifier.fillMaxWidth(),
            style = FfButtonStyle.Primary,
        )
    }
}

/** 设置页同步卡（已连接）：状态徽章/标题/说明 + 主操作或进度条 + 演示状态切换。 */
@Composable
internal fun SyncCardConnected(
    syncState: CloudSyncState,
    compact: Boolean,
    onSyncNow: () -> Unit,
    onRecheck: () -> Unit,
    onUpdateCredentials: () -> Unit,
    onSetDemoStatus: (SyncStatus) -> Unit,
) {
    val colors = FullfoldTheme.colors
    val status = syncState.status
    SettingsCard(
        icon = Lucide.Cloud,
        title = stringResource(R.string.settings_sync_title),
        compact = compact,
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            SyncStatusBadge(status = status, size = 42)
            Spacer(Modifier.width(11.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = stringResource(status.titleRes),
                    style = FullfoldTheme.type.sectionTitle,
                    color = colors.textPrimary,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    text = stringResource(status.descRes),
                    style = FullfoldTheme.type.caption,
                    color = colors.textSecondary,
                )
            }
        }
        Spacer(Modifier.height(if (compact) 9.dp else 12.dp))
        if (status == SyncStatus.SYNCING) {
            Text(
                text = stringResource(
                    R.string.first_sync_progress,
                    syncState.syncedCount,
                    syncState.totalCount,
                ),
                style = FullfoldTheme.type.label,
                color = colors.textPrimary,
            )
            Spacer(Modifier.height(6.dp))
            SyncProgressBar(
                fraction = syncState.syncedCount.toFloat() / syncState.totalCount.toFloat(),
                height = 7,
            )
        } else {
            val actionRes = status.actionRes
            if (actionRes != null) {
                FfButton(
                    text = stringResource(actionRes),
                    onClick = when (status) {
                        SyncStatus.SYNCED -> onSyncNow
                        SyncStatus.CREDENTIAL_EXPIRED -> onUpdateCredentials
                        else -> onRecheck
                    },
                    modifier = Modifier.fillMaxWidth(),
                    style = FfButtonStyle.Primary,
                )
            }
        }
        Spacer(Modifier.height(if (compact) 9.dp else 12.dp))
        FfHorizontalDivider()
        Spacer(Modifier.height(if (compact) 8.dp else 10.dp))
        SyncDemoSwitcher(
            label = stringResource(R.string.settings_sync_demo_title),
            options = SyncStatus.entries.map { stringResource(it.titleRes) },
            selectedIndex = SyncStatus.entries.indexOf(status),
            onSelect = { index -> onSetDemoStatus(SyncStatus.entries[index]) },
            note = stringResource(R.string.settings_sync_demo_note),
        )
    }
}

/** 设置页当前存储卡：未连接显示本地演示库；已连接显示 provider + 掩码地址 + 更换/断开。 */
@Composable
internal fun CurrentStorageCard(
    syncState: CloudSyncState,
    compact: Boolean,
    onConnect: () -> Unit,
    onChangeStorage: () -> Unit,
    onDisconnect: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val connection = syncState.connection
    if (connection == null) {
        SettingsCard(
            icon = Lucide.HardDrive,
            title = stringResource(R.string.settings_storage_title),
            compact = compact,
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(radii.controlShape)
                    .background(colors.surfaceSecondary)
                    .padding(horizontal = 11.dp, vertical = if (compact) 8.dp else 10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    imageVector = Lucide.HardDrive,
                    contentDescription = null,
                    tint = colors.textTertiary,
                    modifier = Modifier.size(16.dp),
                )
                Spacer(Modifier.width(9.dp))
                Text(
                    text = stringResource(R.string.settings_storage_unconnected),
                    style = FullfoldTheme.type.label,
                    color = colors.textPrimary,
                    modifier = Modifier.weight(1f),
                )
            }
            Spacer(Modifier.height(if (compact) 8.dp else 10.dp))
            FfButton(
                text = stringResource(R.string.sync_connect_cta),
                onClick = onConnect,
                modifier = Modifier.fillMaxWidth(),
                style = FfButtonStyle.Secondary,
            )
        }
        return
    }

    SettingsCard(
        icon = providerIcon(connection.provider),
        title = stringResource(R.string.settings_storage_title),
        compact = compact,
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(38.dp)
                    .clip(radii.smallShape)
                    .background(colors.accentSoft),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = providerIcon(connection.provider),
                    contentDescription = null,
                    tint = colors.accentStrong,
                    modifier = Modifier.size(18.dp),
                )
            }
            Spacer(Modifier.width(11.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = stringResource(connection.provider.nameRes),
                    style = FullfoldTheme.type.itemTitle,
                    color = colors.textPrimary,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    text = connection.maskedAddress,
                    style = FullfoldTheme.type.caption,
                    color = colors.textSecondary,
                )
            }
        }
        Spacer(Modifier.height(if (compact) 8.dp else 12.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            FfButton(
                text = stringResource(R.string.settings_storage_change),
                onClick = onChangeStorage,
                modifier = Modifier.weight(1f),
                style = FfButtonStyle.Secondary,
            )
            FfButton(
                text = stringResource(R.string.settings_storage_disconnect),
                onClick = onDisconnect,
                modifier = Modifier.weight(1f),
                style = FfButtonStyle.Secondary,
            )
        }
    }
}

/** 设置页同步范围卡（仅已连接显示）。 */
@Composable
internal fun SyncScopeCard(compact: Boolean) {
    val colors = FullfoldTheme.colors
    SettingsCard(
        icon = Lucide.Images,
        title = stringResource(R.string.settings_scope_title),
        compact = compact,
    ) {
        ScopeRow(
            title = stringResource(R.string.settings_scope_media_title),
            body = stringResource(R.string.settings_scope_media_body),
        )
        Spacer(Modifier.height(if (compact) 7.dp else 10.dp))
        FfHorizontalDivider()
        Spacer(Modifier.height(if (compact) 7.dp else 10.dp))
        ScopeRow(
            title = stringResource(R.string.settings_scope_clips_title),
            body = stringResource(R.string.settings_scope_clips_body),
        )
    }
}

@Composable
private fun ScopeRow(
    title: String,
    body: String,
) {
    val colors = FullfoldTheme.colors
    Column(modifier = Modifier.fillMaxWidth()) {
        Text(
            text = title,
            style = FullfoldTheme.type.label,
            color = colors.textPrimary,
        )
        Spacer(Modifier.height(1.dp))
        Text(
            text = body,
            style = FullfoldTheme.type.caption,
            color = colors.textSecondary,
        )
    }
}

/** 设置页最近同步记录卡（演示静态 4 条，仅已连接显示）。 */
@Composable
internal fun RecentSyncCard(compact: Boolean) {
    val colors = FullfoldTheme.colors
    val records = listOf(
        R.string.settings_recent_1_title to R.string.settings_recent_1_time,
        R.string.settings_recent_2_title to R.string.settings_recent_2_time,
        R.string.settings_recent_3_title to R.string.settings_recent_3_time,
        R.string.settings_recent_4_title to R.string.settings_recent_4_time,
    )
    SettingsCard(
        icon = Lucide.RefreshCw,
        title = stringResource(R.string.settings_recent_title),
        compact = compact,
    ) {
        records.forEachIndexed { index, (titleRes, timeRes) ->
            if (index > 0) {
                Spacer(Modifier.height(if (compact) 6.dp else 8.dp))
                FfHorizontalDivider()
                Spacer(Modifier.height(if (compact) 6.dp else 8.dp))
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = stringResource(titleRes),
                    style = FullfoldTheme.type.label,
                    color = colors.textPrimary,
                    modifier = Modifier.weight(1f),
                )
                Spacer(Modifier.width(8.dp))
                Text(
                    text = stringResource(timeRes),
                    style = FullfoldTheme.type.caption,
                    color = colors.textTertiary,
                    textAlign = TextAlign.End,
                )
            }
        }
    }
}
