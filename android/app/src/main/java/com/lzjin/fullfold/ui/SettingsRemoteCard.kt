package com.lzjin.fullfold.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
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
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.composables.icons.lucide.Link
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.RefreshCw
import com.composables.icons.lucide.Server
import com.composables.icons.lucide.TriangleAlert
import com.composables.icons.lucide.WifiOff
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.remote.CatalogMode
import com.lzjin.fullfold.data.remote.RemoteRepoState
import com.lzjin.fullfold.data.remote.RemoteRepoStatus
import com.lzjin.fullfold.ui.components.FfButton
import com.lzjin.fullfold.ui.components.FfButtonStyle
import com.lzjin.fullfold.ui.components.FfHorizontalDivider
import com.lzjin.fullfold.ui.components.formatBytes
import com.lzjin.fullfold.ui.sync.SyncTextField
import com.lzjin.fullfold.ui.theme.FullfoldTheme
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * 设置页「远程只读目录（Worker）」连接卡（M3）：
 * - 未连接/错误态：URL + 一次性配对码 + 可选设备标签 → 连接并同步目录（只读 `qm_` 凭据，不提供编辑/删除/上传）；
 * - 已连接/离线缓存态：状态胶囊、库 ID、标签、目录条目数、catalogMode、最近同步、L2 缓存统计与刷新/断开/重试；
 * - 与演示 CloudSync 状态完全独立，不展示 token 或诊断详情。
 */
@Composable
internal fun RemoteLibraryCard(
    state: RemoteRepoState,
    compact: Boolean,
    onConnect: (baseUrl: String, code: String, label: String?) -> Unit,
    onDisconnect: () -> Unit,
    onRefresh: () -> Unit,
    onCancel: () -> Unit,
) {
    val statusText = when (state.status) {
        RemoteRepoStatus.CONNECTED_CATALOG -> stringResource(R.string.settings_remote_status_connected)
        RemoteRepoStatus.CONNECTED_TREE_FALLBACK -> stringResource(R.string.settings_remote_status_fallback)
        RemoteRepoStatus.OFFLINE_CACHE -> stringResource(R.string.settings_remote_status_offline)
        RemoteRepoStatus.CONNECTING -> stringResource(R.string.settings_remote_busy)
        RemoteRepoStatus.ERROR -> stringResource(R.string.settings_remote_status_error)
        RemoteRepoStatus.DISCONNECTED -> stringResource(R.string.settings_remote_status_unconnected)
    }
    // 离线缓存态点「重试」时仓库先置 CONNECTING（connected=false）；只要仍持有目录条目就保持已连接视图，
    // 避免刷新瞬间跳回连接表单。
    val showConnected = state.connected ||
        (state.status == RemoteRepoStatus.CONNECTING && state.itemCount > 0)
    if (showConnected) {
        RemoteConnectedCard(
            state = state,
            statusText = statusText,
            compact = compact,
            onDisconnect = onDisconnect,
            onRefresh = onRefresh,
            onCancel = onCancel,
        )
    } else {
        RemoteConnectCard(
            state = state,
            statusText = statusText,
            compact = compact,
            onConnect = onConnect,
            onCancel = onCancel,
        )
    }
}

@Composable
private fun RemoteConnectCard(
    state: RemoteRepoState,
    statusText: String,
    compact: Boolean,
    onConnect: (baseUrl: String, code: String, label: String?) -> Unit,
    onCancel: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val defaultLabel = stringResource(R.string.settings_remote_label_default)
    var url by rememberSaveable { mutableStateOf("") }
    var code by rememberSaveable { mutableStateOf("") }
    var deviceLabel by rememberSaveable { mutableStateOf(defaultLabel) }
    val error = state.error?.takeIf { !state.busy }

    SettingsCard(
        icon = Lucide.Server,
        title = stringResource(R.string.settings_remote_title),
        compact = compact,
        trailing = {
            StatusPill(text = statusText, showDot = true)
        },
    ) {
        Text(
            text = stringResource(R.string.settings_remote_desc),
            style = FullfoldTheme.type.bodyCompact,
            color = colors.textSecondary,
        )
        Spacer(Modifier.height(if (compact) 8.dp else 12.dp))
        SyncTextField(
            label = stringResource(R.string.settings_remote_url_label),
            value = url,
            onValueChange = { url = it },
            placeholder = stringResource(R.string.settings_remote_url_placeholder),
        )
        Spacer(Modifier.height(if (compact) 7.dp else 10.dp))
        SyncTextField(
            label = stringResource(R.string.settings_remote_code_label),
            value = code,
            onValueChange = { code = it },
            placeholder = stringResource(R.string.settings_remote_code_placeholder),
        )
        Spacer(Modifier.height(if (compact) 7.dp else 10.dp))
        SyncTextField(
            label = stringResource(R.string.settings_remote_label_label),
            value = deviceLabel,
            onValueChange = { deviceLabel = it },
            placeholder = defaultLabel,
        )
        if (error != null) {
            Spacer(Modifier.height(if (compact) 8.dp else 10.dp))
            RemoteErrorLine(message = error.message, code = error.code)
        }
        Spacer(Modifier.height(if (compact) 9.dp else 12.dp))
        FfButton(
            text = stringResource(R.string.settings_remote_connect),
            onClick = {
                val label = deviceLabel.trim().ifEmpty { defaultLabel }
                onConnect(url.trim(), code.trim(), label)
            },
            modifier = Modifier.fillMaxWidth(),
            style = FfButtonStyle.Primary,
            leadingIcon = Lucide.Link,
            enabled = !state.busy,
        )
        if (state.busy) {
            Spacer(Modifier.height(if (compact) 7.dp else 9.dp))
            RemoteBusyRow()
            Spacer(Modifier.height(if (compact) 6.dp else 8.dp))
            FfButton(
                text = stringResource(R.string.settings_remote_cancel),
                onClick = onCancel,
                modifier = Modifier.fillMaxWidth(),
                style = FfButtonStyle.Secondary,
            )
        }
        Spacer(Modifier.height(if (compact) 8.dp else 10.dp))
        FfHorizontalDivider()
        Spacer(Modifier.height(if (compact) 8.dp else 10.dp))
        Text(
            text = stringResource(R.string.settings_remote_readonly_note),
            style = FullfoldTheme.type.caption,
            color = colors.textTertiary,
        )
    }
}

@Composable
private fun RemoteConnectedCard(
    state: RemoteRepoState,
    statusText: String,
    compact: Boolean,
    onDisconnect: () -> Unit,
    onRefresh: () -> Unit,
    onCancel: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val offline = state.status == RemoteRepoStatus.OFFLINE_CACHE ||
        (state.status == RemoteRepoStatus.CONNECTING && state.loadedFromCache)
    val fallback = state.catalogMode == CatalogMode.TREE_FALLBACK ||
        state.status == RemoteRepoStatus.CONNECTED_TREE_FALLBACK

    SettingsCard(
        icon = Lucide.Server,
        title = stringResource(R.string.settings_remote_title),
        compact = compact,
        trailing = {
            StatusPill(text = statusText, showDot = true)
        },
    ) {
        if (fallback) {
            RemoteNotice(
                icon = Lucide.TriangleAlert,
                text = stringResource(R.string.settings_remote_tree_fallback_notice),
                warning = true,
            )
            Spacer(Modifier.height(if (compact) 8.dp else 10.dp))
        }
        if (offline) {
            RemoteNotice(
                icon = Lucide.WifiOff,
                text = stringResource(R.string.settings_remote_offline_notice),
                warning = false,
            )
            Spacer(Modifier.height(if (compact) 8.dp else 10.dp))
        }
        val error = state.error
        if (offline && error != null) {
            RemoteErrorLine(message = error.message, code = error.code, prefixOffline = true)
            Spacer(Modifier.height(if (compact) 8.dp else 10.dp))
        }
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(radii.controlShape)
                .background(colors.surfaceSecondary)
                .padding(horizontal = 12.dp, vertical = 8.dp),
        ) {
            IdentityRow(
                label = stringResource(R.string.settings_identity_id),
                value = state.libraryId ?: "—",
            )
            IdentityRow(
                label = stringResource(R.string.settings_remote_label_row),
                value = state.label?.takeIf { it.isNotBlank() } ?: "—",
            )
            IdentityRow(
                label = stringResource(R.string.settings_remote_counts_label),
                value = stringResource(
                    R.string.settings_remote_counts_value,
                    state.galleryCount,
                    state.clipCount,
                ),
            )
            IdentityRow(
                label = stringResource(R.string.settings_remote_mode_label),
                value = when (state.catalogMode) {
                    CatalogMode.CATALOG -> stringResource(R.string.settings_remote_mode_catalog)
                    CatalogMode.TREE_FALLBACK -> stringResource(R.string.settings_remote_mode_fallback)
                    null -> "—"
                },
            )
            IdentityRow(
                label = stringResource(R.string.settings_remote_last_sync_label),
                value = state.lastSyncMs?.let { formatRemoteSyncTime(it) } ?: "—",
            )
            IdentityRow(
                label = stringResource(R.string.settings_remote_l2_label),
                value = state.cacheStats?.let { stats ->
                    stringResource(
                        R.string.settings_remote_l2_value,
                        formatBytes(stats.l2UsedBytes),
                        formatBytes(stats.l2MaxBytes),
                        stats.l2Entries,
                    )
                } ?: "—",
                showDivider = false,
            )
        }
        Spacer(Modifier.height(if (compact) 9.dp else 12.dp))
        if (offline) {
            FfButton(
                text = stringResource(R.string.settings_remote_retry),
                onClick = onRefresh,
                modifier = Modifier.fillMaxWidth(),
                style = FfButtonStyle.Primary,
                leadingIcon = Lucide.RefreshCw,
                enabled = !state.busy,
            )
            Spacer(Modifier.height(if (compact) 6.dp else 8.dp))
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            FfButton(
                text = stringResource(R.string.settings_remote_refresh),
                onClick = onRefresh,
                modifier = Modifier.weight(1f),
                style = if (offline) FfButtonStyle.Secondary else FfButtonStyle.Primary,
                leadingIcon = Lucide.RefreshCw,
                enabled = !state.busy,
            )
            FfButton(
                text = stringResource(R.string.settings_remote_disconnect),
                onClick = onDisconnect,
                modifier = Modifier.weight(1f),
                style = FfButtonStyle.Secondary,
                enabled = !state.busy,
            )
        }
        if (state.busy) {
            Spacer(Modifier.height(if (compact) 7.dp else 9.dp))
            RemoteBusyRow()
            Spacer(Modifier.height(if (compact) 6.dp else 8.dp))
            FfButton(
                text = stringResource(R.string.settings_remote_cancel),
                onClick = onCancel,
                modifier = Modifier.fillMaxWidth(),
                style = FfButtonStyle.Secondary,
            )
        }
        Spacer(Modifier.height(if (compact) 8.dp else 10.dp))
        Text(
            text = stringResource(R.string.settings_remote_readonly_note),
            style = FullfoldTheme.type.caption,
            color = colors.textTertiary,
        )
    }
}

@Composable
private fun RemoteNotice(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    text: String,
    warning: Boolean,
) {
    val colors = FullfoldTheme.colors
    val background = if (warning) colors.favorite.copy(alpha = 0.12f) else colors.accentSoft
    val tint = if (warning) colors.favorite else colors.accentStrong
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(FullfoldTheme.radii.controlShape)
            .background(background)
            .padding(horizontal = 11.dp, vertical = 9.dp),
        verticalAlignment = Alignment.Top,
        horizontalArrangement = Arrangement.spacedBy(7.dp),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = tint,
            modifier = Modifier
                .padding(top = 1.dp)
                .size(14.dp),
        )
        Text(
            text = text,
            style = FullfoldTheme.type.caption,
            color = if (warning) colors.textPrimary else colors.accentStrong,
            modifier = Modifier.weight(1f),
        )
    }
}

@Composable
private fun RemoteErrorLine(
    message: String,
    code: String,
    prefixOffline: Boolean = false,
) {
    val colors = FullfoldTheme.colors
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.Top,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        Icon(
            imageVector = Lucide.TriangleAlert,
            contentDescription = null,
            tint = colors.favorite,
            modifier = Modifier
                .padding(top = 1.dp)
                .size(13.dp),
        )
        Text(
            text = stringResource(
                if (prefixOffline) R.string.settings_remote_offline_error else R.string.settings_remote_error_line,
                message,
                code,
            ),
            style = FullfoldTheme.type.captionMedium,
            color = colors.favorite,
            modifier = Modifier.weight(1f),
        )
    }
}

@Composable
private fun RemoteBusyRow() {
    val colors = FullfoldTheme.colors
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        CircularProgressIndicator(
            color = colors.accent,
            trackColor = colors.progressTrack,
            strokeWidth = 2.dp,
            modifier = Modifier.size(15.dp),
        )
        Text(
            text = stringResource(R.string.settings_remote_busy),
            style = FullfoldTheme.type.captionMedium,
            color = colors.textSecondary,
        )
    }
}

/** 最近同步时间（本地时区 `yyyy-MM-dd HH:mm:ss`）；纯格式化，便于单测。 */
internal fun formatRemoteSyncTime(epochMs: Long): String =
    SimpleDateFormat("yyyy-MM-dd HH:mm:ss", Locale.US).format(Date(epochMs))
