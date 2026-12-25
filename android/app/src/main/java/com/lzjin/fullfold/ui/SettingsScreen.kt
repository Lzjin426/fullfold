package com.lzjin.fullfold.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.composables.icons.lucide.Check
import com.composables.icons.lucide.CircleCheck
import com.composables.icons.lucide.Cloud
import com.composables.icons.lucide.Globe
import com.composables.icons.lucide.HardDrive
import com.composables.icons.lucide.Info
import com.composables.icons.lucide.Lock
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Moon
import com.composables.icons.lucide.RefreshCw
import com.composables.icons.lucide.Shield
import com.composables.icons.lucide.Sun
import com.composables.icons.lucide.Trash
import com.composables.icons.lucide.WifiOff
import com.lzjin.fullfold.BuildConfig
import com.lzjin.fullfold.DemoEmptyPreview
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.CloudSyncState
import com.lzjin.fullfold.data.DEFAULT_CACHE_LIMIT_BYTES
import com.lzjin.fullfold.data.LibraryKind
import com.lzjin.fullfold.data.LibraryMeta
import com.lzjin.fullfold.data.SyncStatus
import com.lzjin.fullfold.data.cache.CacheStats
import com.lzjin.fullfold.data.remote.RemoteRepoState
import com.lzjin.fullfold.data.update.UpdateUiState
import com.lzjin.fullfold.ui.components.FfButton
import com.lzjin.fullfold.ui.components.FfButtonStyle
import com.lzjin.fullfold.ui.components.FfCard
import com.lzjin.fullfold.ui.components.FfHorizontalDivider
import com.lzjin.fullfold.ui.components.ReadOnlyBadge
import com.lzjin.fullfold.ui.components.TopBar
import com.lzjin.fullfold.ui.components.formatBytes
import com.lzjin.fullfold.ui.theme.DarkFullfoldColors
import com.lzjin.fullfold.ui.theme.FullfoldColors
import com.lzjin.fullfold.ui.theme.FullfoldTheme
import com.lzjin.fullfold.ui.theme.LightFullfoldColors

@Composable
fun SettingsScreen(
    darkTheme: Boolean,
    meta: LibraryMeta?,
    cacheCleared: Boolean,
    cacheStats: CacheStats?,
    syncState: CloudSyncState,
    remoteState: RemoteRepoState,
    updateState: UpdateUiState,
    demoEmptyPreview: DemoEmptyPreview,
    onClearCache: () -> Unit,
    onSetDemoEmptyPreview: (DemoEmptyPreview) -> Unit,
    onConnectCloud: () -> Unit,
    onChangeStorage: () -> Unit,
    onDisconnect: () -> Unit,
    onSyncNow: () -> Unit,
    onRecheck: () -> Unit,
    onUpdateCredentials: () -> Unit,
    onSetDemoStatus: (SyncStatus) -> Unit,
    onOpenFfiReadOnly: () -> Unit,
    onRemoteConnect: (baseUrl: String, code: String, label: String?) -> Unit,
    onRemoteDisconnect: () -> Unit,
    onRemoteRefresh: () -> Unit,
    onRemoteCancel: () -> Unit,
    onUpdateCheck: () -> Unit,
    onUpdateDownload: () -> Unit,
    onUpdateCancelDownload: () -> Unit,
    onUpdateInstall: () -> Unit,
    onUpdateOpenPermissionSettings: () -> Unit,
    onUpdateResumed: () -> Unit,
    onUpdatePageLeft: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    BoxWithConstraints(
        modifier = Modifier
            .fillMaxSize()
            .background(colors.background),
    ) {
        val horizontalPadding: Dp = if (maxWidth >= 720.dp) 28.dp else 20.dp
        val twoColumn = maxWidth >= 760.dp
        // 平板横屏两列首屏高度有限：收紧纵向节奏，保证「清理演示缓存」卡片完整露出。
        val compactTwoColumn = twoColumn && maxWidth > maxHeight
        val columnSpacing = if (compactTwoColumn) 10.dp else 14.dp
        val connected = syncState.isConnected
        val presentation = settingsPresentationOf(remoteState)

        Column(modifier = Modifier.fillMaxSize()) {
            TopBar(
                title = stringResource(R.string.settings_title),
                subtitle = stringResource(R.string.settings_subtitle),
                horizontalPadding = horizontalPadding,
                actions = {
                    ReadOnlyBadge(
                        text = stringResource(
                            if (presentation.isRemote) {
                                R.string.read_only_badge_remote
                            } else {
                                R.string.read_only_badge
                            },
                        ),
                    )
                },
            )

            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f)
                    .verticalScroll(rememberScrollState())
                    .navigationBarsPadding()
                    .padding(horizontal = horizontalPadding),
            ) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(top = 8.dp, bottom = 40.dp),
                    contentAlignment = Alignment.TopCenter,
                ) {
                    if (twoColumn) {
                        Row(
                            modifier = Modifier
                                .widthIn(max = 1080.dp)
                                .fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(16.dp),
                        ) {
                            Column(
                                modifier = Modifier.weight(1f),
                                verticalArrangement = Arrangement.spacedBy(columnSpacing),
                            ) {
                                AppearanceCard(darkTheme = darkTheme, compact = compactTwoColumn)
                                if (presentation.showCloudSync) {
                                    SyncSection(
                                        syncState = syncState,
                                        compact = compactTwoColumn,
                                        onConnectCloud = onConnectCloud,
                                        onSyncNow = onSyncNow,
                                        onRecheck = onRecheck,
                                        onUpdateCredentials = onUpdateCredentials,
                                        onSetDemoStatus = onSetDemoStatus,
                                    )
                                }
                                // 演示卡放左列，右列首位缓存卡与「清理演示缓存」按钮的首屏位置保持不变。
                                if (presentation.showDemoCard) {
                                    DemoEmptyCard(
                                        preview = demoEmptyPreview,
                                        compact = compactTwoColumn,
                                        onSelect = onSetDemoEmptyPreview,
                                        onOpenFfiReadOnly = onOpenFfiReadOnly,
                                    )
                                }
                                // 远程只读连接卡（M3）：独立于演示 CloudSync，放左列避免挤占右列首屏缓存卡。
                                RemoteLibraryCard(
                                    state = remoteState,
                                    compact = compactTwoColumn,
                                    onConnect = onRemoteConnect,
                                    onDisconnect = onRemoteDisconnect,
                                    onRefresh = onRemoteRefresh,
                                    onCancel = onRemoteCancel,
                                )
                            }
                            Column(
                                modifier = Modifier.weight(1f),
                                verticalArrangement = Arrangement.spacedBy(columnSpacing),
                            ) {
                                // 缓存卡固定右列首位：加同步卡后平板横屏首屏仍完整露出「清理演示缓存」。
                                CacheCard(
                                    meta = meta,
                                    cacheStats = cacheStats,
                                    cacheCleared = cacheCleared,
                                    onClearCache = onClearCache,
                                    compact = compactTwoColumn,
                                    useRemoteCopy = presentation.useRemoteCopy,
                                )
                                if (presentation.showCloudSync) {
                                    CurrentStorageCard(
                                        syncState = syncState,
                                        compact = compactTwoColumn,
                                        onConnect = onConnectCloud,
                                        onChangeStorage = onChangeStorage,
                                        onDisconnect = onDisconnect,
                                    )
                                }
                                if (connected && presentation.showCloudSync) {
                                    SyncScopeCard(compact = compactTwoColumn)
                                    RecentSyncCard(compact = compactTwoColumn)
                                }
                                AboutCard(
                                    compact = compactTwoColumn,
                                    useRemoteCopy = presentation.useRemoteCopy,
                                    updateState = updateState,
                                    onUpdateCheck = onUpdateCheck,
                                    onUpdateDownload = onUpdateDownload,
                                    onUpdateCancelDownload = onUpdateCancelDownload,
                                    onUpdateInstall = onUpdateInstall,
                                    onUpdateOpenPermissionSettings = onUpdateOpenPermissionSettings,
                                    onUpdateResumed = onUpdateResumed,
                                    onUpdatePageLeft = onUpdatePageLeft,
                                )
                                ReadOnlyCard(
                                    meta = meta,
                                    compact = compactTwoColumn,
                                    useRemoteCopy = presentation.useRemoteCopy,
                                )
                            }
                        }
                    } else {
                        Column(
                            modifier = Modifier
                                .widthIn(max = 680.dp)
                                .fillMaxWidth(),
                            verticalArrangement = Arrangement.spacedBy(14.dp),
                        ) {
                            AppearanceCard(darkTheme = darkTheme)
                            if (presentation.showCloudSync) {
                                SyncSection(
                                    syncState = syncState,
                                    compact = false,
                                    onConnectCloud = onConnectCloud,
                                    onSyncNow = onSyncNow,
                                    onRecheck = onRecheck,
                                    onUpdateCredentials = onUpdateCredentials,
                                    onSetDemoStatus = onSetDemoStatus,
                                )
                                CurrentStorageCard(
                                    syncState = syncState,
                                    compact = false,
                                    onConnect = onConnectCloud,
                                    onChangeStorage = onChangeStorage,
                                    onDisconnect = onDisconnect,
                                )
                            }
                            if (connected && presentation.showCloudSync) {
                                SyncScopeCard(compact = false)
                                RecentSyncCard(compact = false)
                            }
                            CacheCard(
                                meta = meta,
                                cacheStats = cacheStats,
                                cacheCleared = cacheCleared,
                                onClearCache = onClearCache,
                                useRemoteCopy = presentation.useRemoteCopy,
                            )
                            if (presentation.showDemoCard) {
                                DemoEmptyCard(
                                    preview = demoEmptyPreview,
                                    compact = false,
                                    onSelect = onSetDemoEmptyPreview,
                                    onOpenFfiReadOnly = onOpenFfiReadOnly,
                                )
                            }
                            RemoteLibraryCard(
                                state = remoteState,
                                compact = false,
                                onConnect = onRemoteConnect,
                                onDisconnect = onRemoteDisconnect,
                                onRefresh = onRemoteRefresh,
                                onCancel = onRemoteCancel,
                            )
                            AboutCard(
                                useRemoteCopy = presentation.useRemoteCopy,
                                updateState = updateState,
                                onUpdateCheck = onUpdateCheck,
                                onUpdateDownload = onUpdateDownload,
                                onUpdateCancelDownload = onUpdateCancelDownload,
                                onUpdateInstall = onUpdateInstall,
                                onUpdateOpenPermissionSettings = onUpdateOpenPermissionSettings,
                                onUpdateResumed = onUpdateResumed,
                                onUpdatePageLeft = onUpdatePageLeft,
                            )
                            ReadOnlyCard(meta = meta, useRemoteCopy = presentation.useRemoteCopy)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SyncSection(
    syncState: CloudSyncState,
    compact: Boolean,
    onConnectCloud: () -> Unit,
    onSyncNow: () -> Unit,
    onRecheck: () -> Unit,
    onUpdateCredentials: () -> Unit,
    onSetDemoStatus: (SyncStatus) -> Unit,
) {
    if (syncState.isConnected) {
        SyncCardConnected(
            syncState = syncState,
            compact = compact,
            onSyncNow = onSyncNow,
            onRecheck = onRecheck,
            onUpdateCredentials = onUpdateCredentials,
            onSetDemoStatus = onSetDemoStatus,
        )
    } else {
        SyncCardUnconnected(
            compact = compact,
            onConnect = onConnectCloud,
        )
    }
}

@Composable
internal fun SettingsCard(
    icon: ImageVector,
    title: String,
    modifier: Modifier = Modifier,
    compact: Boolean = false,
    trailing: (@Composable () -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    FfCard(
        modifier = modifier.fillMaxWidth(),
        shape = radii.heroShape,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = if (compact) 12.dp else 16.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    modifier = Modifier
                        .size(36.dp)
                        .clip(radii.smallShape)
                        .background(colors.accentSoft),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = icon,
                        contentDescription = null,
                        tint = colors.accentStrong,
                        modifier = Modifier.size(17.dp),
                    )
                }
                Spacer(Modifier.width(10.dp))
                Text(
                    text = title,
                    style = FullfoldTheme.type.sectionTitle,
                    color = colors.textPrimary,
                    modifier = Modifier.weight(1f),
                )
                trailing?.invoke()
            }
            Spacer(Modifier.height(if (compact) 10.dp else 14.dp))
            content()
        }
    }
}

@Composable
private fun AppearanceCard(darkTheme: Boolean, compact: Boolean = false) {
    val colors = FullfoldTheme.colors
    SettingsCard(
        icon = if (darkTheme) Lucide.Moon else Lucide.Sun,
        title = stringResource(R.string.settings_theme_title),
        compact = compact,
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.Top,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = stringResource(R.string.settings_theme_body),
                    style = FullfoldTheme.type.bodyCompact,
                    color = colors.textPrimary,
                )
                Spacer(Modifier.height(3.dp))
                Text(
                    text = stringResource(R.string.settings_theme_note),
                    style = FullfoldTheme.type.caption,
                    color = colors.textSecondary,
                )
            }
            Spacer(Modifier.width(10.dp))
            Row(
                modifier = Modifier
                    .clip(FullfoldTheme.radii.capsuleShape)
                    .background(colors.accentSoft)
                    .padding(horizontal = 8.dp, vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Icon(
                    imageVector = if (darkTheme) Lucide.Moon else Lucide.Sun,
                    contentDescription = null,
                    tint = colors.accentStrong,
                    modifier = Modifier.size(11.dp),
                )
                Text(
                    text = stringResource(R.string.settings_theme_following),
                    style = FullfoldTheme.type.micro,
                    color = colors.accentStrong,
                    maxLines = 1,
                )
            }
        }
        Spacer(Modifier.height(if (compact) 10.dp else 14.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            ThemePreviewTile(
                isDark = false,
                active = !darkTheme,
                compact = compact,
                modifier = Modifier.weight(1f),
            )
            ThemePreviewTile(
                isDark = true,
                active = darkTheme,
                compact = compact,
                modifier = Modifier.weight(1f),
            )
        }
    }
}

@Composable
private fun ThemePreviewTile(
    isDark: Boolean,
    active: Boolean,
    compact: Boolean = false,
    modifier: Modifier = Modifier,
) {
    val current = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val preview: FullfoldColors = if (isDark) DarkFullfoldColors else LightFullfoldColors
    val shape = radii.controlShape
    val borderWidth = if (active) 1.5.dp else 1.dp
    val borderColor = if (active) current.accent else current.border

    Column(modifier = modifier) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(if (compact) 74.dp else 92.dp)
                .clip(shape)
                .background(preview.background)
                .border(borderWidth, borderColor, shape)
                .padding(9.dp),
        ) {
            Row(modifier = Modifier.fillMaxSize()) {
                Column(
                    modifier = Modifier
                        .width(28.dp)
                        .fillMaxHeight()
                        .clip(radii.tinyShape)
                        .background(preview.sidebarBackground)
                        .padding(4.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Box(
                        modifier = Modifier
                            .size(8.dp)
                            .clip(CircleShape)
                            .background(preview.accent),
                    )
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(4.dp)
                            .clip(RoundedCornerShape(2.dp))
                            .background(preview.accentSoft),
                    )
                    Box(
                        modifier = Modifier
                            .fillMaxWidth(0.7f)
                            .height(4.dp)
                            .clip(RoundedCornerShape(2.dp))
                            .background(preview.border),
                    )
                    Box(
                        modifier = Modifier
                            .fillMaxWidth(0.82f)
                            .height(4.dp)
                            .clip(RoundedCornerShape(2.dp))
                            .background(preview.border),
                    )
                }
                Spacer(Modifier.width(6.dp))
                Column(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxHeight(),
                    verticalArrangement = Arrangement.spacedBy(5.dp),
                ) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth(0.52f)
                            .height(6.dp)
                            .clip(RoundedCornerShape(3.dp))
                            .background(preview.textPrimary.copy(alpha = 0.82f)),
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .height(25.dp)
                                .clip(radii.tinyShape)
                                .background(preview.surface)
                                .border(1.dp, preview.cardBorder, radii.tinyShape),
                        )
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .height(25.dp)
                                .clip(radii.tinyShape)
                                .background(preview.surface)
                                .border(1.dp, preview.cardBorder, radii.tinyShape),
                        )
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .height(15.dp)
                                .clip(radii.tinyShape)
                                .background(preview.accentSoft),
                        )
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .height(15.dp)
                                .clip(radii.tinyShape)
                                .background(preview.surfaceSecondary),
                        )
                    }
                }
            }
            if (active) {
                Box(
                    modifier = Modifier
                        .align(Alignment.TopEnd)
                        .size(19.dp)
                        .clip(CircleShape)
                        .background(current.accent)
                        .border(1.5.dp, preview.background, CircleShape),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = Lucide.Check,
                        contentDescription = null,
                        tint = current.onAccent,
                        modifier = Modifier.size(11.dp),
                    )
                }
            }
        }
        Spacer(Modifier.height(if (compact) 6.dp else 7.dp))
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                text = stringResource(
                    if (isDark) R.string.settings_theme_dark else R.string.settings_theme_light,
                ),
                style = FullfoldTheme.type.label,
                color = if (active) current.textPrimary else current.textSecondary,
                maxLines = 1,
            )
            if (active) {
                Text(
                    text = stringResource(R.string.settings_theme_current),
                    style = FullfoldTheme.type.micro,
                    color = current.accentStrong,
                    modifier = Modifier
                        .clip(FullfoldTheme.radii.capsuleShape)
                        .background(current.accentSoft)
                        .padding(horizontal = 7.dp, vertical = 2.dp),
                    maxLines = 1,
                )
            }
        }
    }
}

@Composable
private fun CacheCard(
    meta: LibraryMeta?,
    cacheStats: CacheStats?,
    cacheCleared: Boolean,
    onClearCache: () -> Unit,
    compact: Boolean = false,
    useRemoteCopy: Boolean = false,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val usedBytes = cacheStats?.totalUsedBytes ?: 0L
    val limitBytes = cacheStats?.totalLimitBytes ?: meta?.cacheLimitBytes ?: DEFAULT_CACHE_LIMIT_BYTES
    val rawFraction = (usedBytes.toFloat() / limitBytes.toFloat().coerceAtLeast(1f)).coerceIn(0f, 1f)
    val visibleFraction = if (usedBytes > 0L) rawFraction.coerceAtLeast(0.012f) else 0f
    val cleared = cacheCleared || usedBytes == 0L
    val l0Entries = cacheStats?.catalogEntries ?: 0
    val l0Bytes = cacheStats?.l0UsedBytes ?: 0L
    val l1Entries = cacheStats?.l1Entries ?: 0
    val l1Bytes = cacheStats?.l1UsedBytes ?: 0L
    val l2Entries = cacheStats?.l2Entries ?: 0
    val l2Bytes = cacheStats?.l2UsedBytes ?: 0L
    val cachedCount = cacheStats?.cachedCount ?: 0
    val uncachedCount = cacheStats?.uncachedCount ?: 0
    val staleCount = cacheStats?.staleCount ?: 0

    SettingsCard(
        icon = Lucide.HardDrive,
        title = stringResource(R.string.settings_cache_title),
        compact = compact,
        trailing = {
            StatusPill(text = stringResource(R.string.settings_cache_limit_short))
        },
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.Bottom,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = stringResource(R.string.settings_cache_used_label),
                    style = FullfoldTheme.type.caption,
                    color = colors.textSecondary,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    text = formatBytes(usedBytes),
                    style = FullfoldTheme.type.sectionTitle,
                    color = colors.textPrimary,
                )
            }
            Column(horizontalAlignment = Alignment.End) {
                Text(
                    text = stringResource(R.string.settings_cache_limit_label),
                    style = FullfoldTheme.type.caption,
                    color = colors.textSecondary,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    text = stringResource(R.string.settings_cache_limit_value),
                    style = FullfoldTheme.type.label,
                    color = colors.textPrimary,
                )
            }
        }
        Spacer(Modifier.height(if (compact) 8.dp else 10.dp))
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(6.dp)
                .clip(radii.capsuleShape)
                .background(colors.progressTrack),
        ) {
            if (visibleFraction > 0f) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth(visibleFraction)
                        .fillMaxHeight()
                        .clip(radii.capsuleShape)
                        .background(colors.accent),
                )
            }
        }
        Spacer(Modifier.height(if (compact) 8.dp else 10.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            CacheLayerStat(
                modifier = Modifier.weight(1f),
                label = stringResource(R.string.settings_cache_layer_l0),
                value = stringResource(R.string.settings_cache_layer_value, l0Entries, formatBytes(l0Bytes)),
            )
            CacheLayerStat(
                modifier = Modifier.weight(1f),
                label = stringResource(R.string.settings_cache_layer_l1),
                value = stringResource(R.string.settings_cache_layer_value, l1Entries, formatBytes(l1Bytes)),
            )
            CacheLayerStat(
                modifier = Modifier.weight(1f),
                label = stringResource(R.string.settings_cache_layer_l2),
                value = stringResource(R.string.settings_cache_layer_value, l2Entries, formatBytes(l2Bytes)),
            )
        }
        Spacer(Modifier.height(if (compact) 6.dp else 8.dp))
        Text(
            text = stringResource(
                R.string.settings_cache_states,
                cachedCount,
                uncachedCount,
                staleCount,
            ),
            style = FullfoldTheme.type.caption,
            color = colors.textSecondary,
        )
        if (!useRemoteCopy) {
            Spacer(Modifier.height(if (compact) 6.dp else 8.dp))
            Text(
                text = stringResource(
                    R.string.settings_cache_demo_assets,
                    formatBytes(meta?.totalDemoContentBytes ?: 0L),
                ),
                style = FullfoldTheme.type.caption,
                color = colors.textSecondary,
            )
        }
        Spacer(Modifier.height(if (compact) 8.dp else 12.dp))
        FfButton(
            text = stringResource(
                when {
                    cleared -> R.string.settings_cache_cleared_button
                    useRemoteCopy -> R.string.settings_cache_clear_remote
                    else -> R.string.settings_cache_clear
                },
            ),
            onClick = onClearCache,
            modifier = Modifier.fillMaxWidth(),
            style = FfButtonStyle.Secondary,
            leadingIcon = if (cleared) Lucide.Check else Lucide.Trash,
            enabled = !cleared,
        )
        Spacer(Modifier.height(if (compact) 7.dp else 9.dp))
        Row(
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            Icon(
                imageVector = if (cleared) Lucide.CircleCheck else Lucide.Info,
                contentDescription = null,
                tint = if (cleared) colors.accentStrong else colors.textTertiary,
                modifier = Modifier
                    .padding(top = 1.dp)
                    .size(13.dp),
            )
            Text(
                text = stringResource(
                    if (cleared) R.string.settings_cache_cleared else R.string.settings_cache_clear_note,
                ),
                style = FullfoldTheme.type.caption,
                color = if (cleared) colors.accentStrong else colors.textTertiary,
            )
        }
    }
}

@Composable
private fun CacheLayerStat(
    label: String,
    value: String,
    modifier: Modifier = Modifier,
) {
    val colors = FullfoldTheme.colors
    Column(modifier = modifier) {
        Text(
            text = label,
            style = FullfoldTheme.type.micro,
            color = colors.textTertiary,
            maxLines = 1,
        )
        Spacer(Modifier.height(1.dp))
        Text(
            text = value,
            style = FullfoldTheme.type.captionMedium,
            color = colors.textPrimary,
            maxLines = 1,
        )
    }
}

@Composable
private fun AboutCard(
    compact: Boolean = false,
    useRemoteCopy: Boolean = false,
    updateState: UpdateUiState,
    onUpdateCheck: () -> Unit,
    onUpdateDownload: () -> Unit,
    onUpdateCancelDownload: () -> Unit,
    onUpdateInstall: () -> Unit,
    onUpdateOpenPermissionSettings: () -> Unit,
    onUpdateResumed: () -> Unit,
    onUpdatePageLeft: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii

    SettingsCard(
        icon = Lucide.Info,
        title = stringResource(R.string.settings_about_title),
        compact = compact,
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Image(
                painter = painterResource(R.drawable.ic_launcher_full),
                contentDescription = null,
                modifier = Modifier
                    .size(46.dp)
                    .clip(radii.controlShape),
            )
            Spacer(Modifier.width(12.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = stringResource(R.string.app_name),
                    style = FullfoldTheme.type.sectionTitle,
                    color = colors.textPrimary,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    text = stringResource(
                        R.string.settings_about_version,
                        BuildConfig.VERSION_NAME,
                        BuildConfig.VERSION_CODE,
                    ),
                    style = FullfoldTheme.type.caption,
                    color = colors.textSecondary,
                )
            }
        }
        Spacer(Modifier.height(12.dp))
        Text(
            text = stringResource(
                if (useRemoteCopy) R.string.settings_about_body_remote else R.string.settings_about_body,
            ),
            style = FullfoldTheme.type.bodyCompact,
            color = colors.textSecondary,
        )
        Spacer(Modifier.height(12.dp))
        FfHorizontalDivider()
        Spacer(Modifier.height(11.dp))
        UpdateSection(
            state = updateState,
            onCheck = onUpdateCheck,
            onDownload = onUpdateDownload,
            onCancelDownload = onUpdateCancelDownload,
            onInstall = onUpdateInstall,
            onOpenPermissionSettings = onUpdateOpenPermissionSettings,
            onResumed = onUpdateResumed,
            onLeftPage = onUpdatePageLeft,
        )
        Spacer(Modifier.height(12.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Icon(
                imageVector = Lucide.Globe,
                contentDescription = null,
                tint = colors.textTertiary,
                modifier = Modifier.size(14.dp),
            )
            Text(
                text = stringResource(R.string.settings_about_website),
                style = FullfoldTheme.type.label,
                color = colors.textPrimary,
                modifier = Modifier.weight(1f),
            )
            Text(
                text = stringResource(R.string.settings_about_website_domain),
                style = FullfoldTheme.type.caption,
                color = colors.textTertiary,
            )
        }
        Spacer(Modifier.height(14.dp))
        Text(
            text = stringResource(R.string.settings_about_copyright),
            style = FullfoldTheme.type.caption,
            color = colors.textTertiary,
            textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth(),
        )
    }
}

@Composable
private fun ReadOnlyCard(meta: LibraryMeta?, compact: Boolean = false, useRemoteCopy: Boolean = false) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val identity = meta?.identity
    SettingsCard(
        icon = Lucide.Shield,
        title = stringResource(
            if (useRemoteCopy) R.string.settings_readonly_title_remote else R.string.settings_readonly_title,
        ),
        compact = compact,
    ) {
        Text(
            text = stringResource(
                if (useRemoteCopy) R.string.settings_readonly_body_remote else R.string.settings_readonly_body,
            ),
            style = FullfoldTheme.type.bodyCompact,
            color = colors.textSecondary,
        )
        Spacer(Modifier.height(12.dp))
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(radii.controlShape)
                .background(colors.surfaceSecondary)
                .padding(horizontal = 12.dp, vertical = 8.dp),
        ) {
            IdentityRow(
                label = stringResource(R.string.settings_identity_library),
                value = identity?.name ?: stringResource(R.string.app_name),
            )
            IdentityRow(
                label = stringResource(R.string.settings_identity_id),
                value = identity?.libraryId ?: "—",
            )
            IdentityRow(
                label = stringResource(R.string.settings_identity_kind),
                value = if (identity?.kind == LibraryKind.REMOTE_WORKER) {
                    stringResource(R.string.settings_identity_kind_remote)
                } else {
                    stringResource(R.string.settings_identity_kind_demo)
                },
            )
            IdentityRow(
                label = stringResource(R.string.settings_identity_access),
                value = stringResource(R.string.settings_identity_access_readonly),
            )
            IdentityRow(
                label = stringResource(R.string.settings_identity_schema),
                value = identity?.version ?: "—",
            )
            IdentityRow(
                label = stringResource(R.string.settings_identity_commit),
                value = identity?.commitHash?.take(16)?.plus("…") ?: "—",
                showDivider = false,
            )
        }
        Spacer(Modifier.height(12.dp))
        Text(
            text = stringResource(R.string.cache_legend),
            style = FullfoldTheme.type.caption,
            color = colors.textTertiary,
        )
        Spacer(Modifier.height(12.dp))
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (useRemoteCopy) {
                ReadOnlyFeature(text = stringResource(R.string.settings_readonly_tag_remote_1))
                ReadOnlyFeature(text = stringResource(R.string.settings_readonly_tag_remote_2))
                ReadOnlyFeature(text = stringResource(R.string.settings_readonly_tag_remote_3))
            } else {
                ReadOnlyFeature(text = stringResource(R.string.settings_readonly_tag_1))
                ReadOnlyFeature(text = stringResource(R.string.settings_readonly_tag_2))
                ReadOnlyFeature(text = stringResource(R.string.settings_readonly_tag_3))
            }
        }
    }
}

@Composable
internal fun IdentityRow(
    label: String,
    value: String,
    showDivider: Boolean = true,
) {
    val colors = FullfoldTheme.colors
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(vertical = 7.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = label,
                style = FullfoldTheme.type.caption,
                color = colors.textSecondary,
                modifier = Modifier.weight(1f),
            )
            Text(
                text = value,
                style = FullfoldTheme.type.captionMedium,
                color = colors.textPrimary,
                maxLines = 1,
            )
        }
        if (showDivider) {
            FfHorizontalDivider()
        }
    }
}

@Composable
private fun ReadOnlyFeature(text: String) {
    val colors = FullfoldTheme.colors
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(
            imageVector = Lucide.CircleCheck,
            contentDescription = null,
            tint = colors.accent,
            modifier = Modifier.size(15.dp),
        )
        Text(
            text = text,
            style = FullfoldTheme.type.label,
            color = colors.textPrimary,
        )
    }
}

@Composable
internal fun StatusPill(
    text: String,
    modifier: Modifier = Modifier,
    showDot: Boolean = false,
) {
    val colors = FullfoldTheme.colors
    Row(
        modifier = modifier
            .clip(FullfoldTheme.radii.capsuleShape)
            .background(colors.surfaceSecondary)
            .border(1.dp, colors.border, FullfoldTheme.radii.capsuleShape)
            .padding(horizontal = 8.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        if (showDot) {
            Box(
                modifier = Modifier
                    .size(6.dp)
                    .clip(CircleShape)
                    .background(colors.textTertiary),
            )
        }
        Text(
            text = text,
            style = FullfoldTheme.type.micro,
            color = colors.textSecondary,
            maxLines = 1,
        )
    }
}
