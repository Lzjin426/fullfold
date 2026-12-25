package com.lzjin.fullfold.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.composables.icons.lucide.CircleCheck
import com.composables.icons.lucide.CloudDownload
import com.composables.icons.lucide.Info
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.RefreshCw
import com.composables.icons.lucide.TriangleAlert
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.update.CheckFailure
import com.lzjin.fullfold.data.update.DownloadFailure
import com.lzjin.fullfold.data.update.InstallFailure
import com.lzjin.fullfold.data.update.UpdateDownloadPhase
import com.lzjin.fullfold.data.update.UpdateManifest
import com.lzjin.fullfold.data.update.UpdateUiState
import com.lzjin.fullfold.data.update.androidVersionName
import com.lzjin.fullfold.ui.components.FfButton
import com.lzjin.fullfold.ui.components.FfButtonStyle
import com.lzjin.fullfold.ui.components.formatBytes
import com.lzjin.fullfold.ui.theme.FullfoldTheme

/**
 * 设置 → 关于 → 手动检查更新：仅在用户点击时联网获取清单，下载到私有缓存并 SHA-256 校验后
 * 交给系统安装器；离开页面/切后台取消在途任务。
 */
@Composable
internal fun UpdateSection(
    state: UpdateUiState,
    onCheck: () -> Unit,
    onDownload: () -> Unit,
    onCancelDownload: () -> Unit,
    onInstall: () -> Unit,
    onOpenPermissionSettings: () -> Unit,
    onResumed: () -> Unit,
    onLeftPage: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val lifecycleOwner = LocalLifecycleOwner.current
    DisposableEffect(lifecycleOwner) {
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_RESUME -> onResumed()
                Lifecycle.Event.ON_STOP -> onLeftPage()
                else -> Unit
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose {
            lifecycleOwner.lifecycle.removeObserver(observer)
            onLeftPage()
        }
    }

    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = stringResource(R.string.settings_about_update),
                style = FullfoldTheme.type.label,
                color = colors.textPrimary,
                modifier = Modifier.weight(1f),
            )
            StatusPill(text = statusLabel(state))
        }
        Spacer(Modifier.height(9.dp))
        Text(
            text = stringResource(R.string.settings_about_update_hint),
            style = FullfoldTheme.type.caption,
            color = colors.textTertiary,
        )
        Spacer(Modifier.height(10.dp))
        when (state) {
            UpdateUiState.Idle -> FfButton(
                text = stringResource(R.string.update_check_action),
                onClick = onCheck,
                modifier = Modifier.fillMaxWidth(),
                style = FfButtonStyle.Secondary,
                leadingIcon = Lucide.RefreshCw,
            )

            UpdateUiState.Checking -> UpdateSpinner(stringResource(R.string.update_checking))

            is UpdateUiState.UpToDate -> {
                UpdateMessage(
                    icon = Lucide.CircleCheck,
                    text = stringResource(
                        R.string.update_up_to_date,
                        state.currentVersionName,
                        state.currentVersionCode,
                    ),
                    tint = colors.accent,
                )
                UpdateActions {
                    FfButton(
                        text = stringResource(R.string.update_recheck),
                        onClick = onCheck,
                        modifier = Modifier.weight(1f),
                        style = FfButtonStyle.Secondary,
                        leadingIcon = Lucide.RefreshCw,
                    )
                }
            }

            is UpdateUiState.Available -> AvailableContent(
                manifest = state.manifest,
                phase = state.phase,
                onDownload = onDownload,
                onCancelDownload = onCancelDownload,
            )

            is UpdateUiState.MinSdkTooHigh -> {
                UpdateMessage(
                    icon = Lucide.TriangleAlert,
                    text = stringResource(
                        R.string.update_error_min_sdk,
                        state.manifest.versionName,
                        state.manifest.versionCode,
                        androidVersionName(state.manifest.minSdk),
                    ),
                    tint = colors.favorite,
                )
                UpdateActions {
                    FfButton(
                        text = stringResource(R.string.update_recheck),
                        onClick = onCheck,
                        modifier = Modifier.weight(1f),
                        style = FfButtonStyle.Secondary,
                    )
                }
            }

            is UpdateUiState.AbiUnsupported -> {
                UpdateMessage(
                    icon = Lucide.TriangleAlert,
                    text = stringResource(
                        R.string.update_error_abi,
                        state.manifest.versionName,
                        state.manifest.versionCode,
                    ),
                    tint = colors.favorite,
                )
                UpdateActions {
                    FfButton(
                        text = stringResource(R.string.update_recheck),
                        onClick = onCheck,
                        modifier = Modifier.weight(1f),
                        style = FfButtonStyle.Secondary,
                    )
                }
            }

            is UpdateUiState.CheckFailed -> {
                UpdateMessage(
                    icon = Lucide.TriangleAlert,
                    text = checkFailureMessage(state.error),
                    tint = colors.favorite,
                )
                UpdateActions {
                    FfButton(
                        text = stringResource(R.string.update_retry),
                        onClick = onCheck,
                        modifier = Modifier.weight(1f),
                        style = FfButtonStyle.Secondary,
                        leadingIcon = Lucide.RefreshCw,
                    )
                }
            }

            is UpdateUiState.VerifyFailed -> {
                UpdateMessage(
                    icon = Lucide.TriangleAlert,
                    text = stringResource(R.string.update_verify_failed),
                    tint = colors.favorite,
                )
                UpdateActions {
                    FfButton(
                        text = stringResource(R.string.update_retry_download),
                        onClick = onDownload,
                        modifier = Modifier.weight(1f),
                        style = FfButtonStyle.Primary,
                    )
                    FfButton(
                        text = stringResource(R.string.update_close),
                        onClick = onCancelDownload,
                        modifier = Modifier.weight(1f),
                        style = FfButtonStyle.Secondary,
                    )
                }
            }

            is UpdateUiState.ReadyToInstall -> {
                if (state.installerOpened) {
                    UpdateMessage(
                        icon = Lucide.Info,
                        text = stringResource(R.string.update_installer_opened),
                        tint = colors.accent,
                    )
                    UpdateActions {
                        FfButton(
                            text = stringResource(R.string.update_reopen_installer),
                            onClick = onInstall,
                            modifier = Modifier.weight(1f),
                            style = FfButtonStyle.Secondary,
                        )
                    }
                } else {
                    UpdateSpinner(stringResource(R.string.update_opening_installer))
                }
            }

            is UpdateUiState.InstallPermissionRequired -> {
                UpdateMessage(
                    icon = Lucide.Info,
                    text = stringResource(R.string.update_permission_required),
                    tint = colors.accentStrong,
                )
                UpdateActions {
                    FfButton(
                        text = stringResource(R.string.update_open_permission_settings),
                        onClick = onOpenPermissionSettings,
                        modifier = Modifier.weight(1f),
                        style = FfButtonStyle.Primary,
                    )
                    FfButton(
                        text = stringResource(R.string.update_continue_install),
                        onClick = onInstall,
                        modifier = Modifier.weight(1f),
                        style = FfButtonStyle.Secondary,
                    )
                }
            }

            is UpdateUiState.InstallFailed -> {
                UpdateMessage(
                    icon = Lucide.TriangleAlert,
                    text = installFailureMessage(state.error),
                    tint = colors.favorite,
                )
                UpdateActions {
                    FfButton(
                        text = stringResource(R.string.update_retry_install),
                        onClick = onInstall,
                        modifier = Modifier.weight(1f),
                        style = FfButtonStyle.Primary,
                    )
                    FfButton(
                        text = stringResource(R.string.update_recheck),
                        onClick = onCheck,
                        modifier = Modifier.weight(1f),
                        style = FfButtonStyle.Secondary,
                    )
                }
            }
        }
    }
}

@Composable
private fun AvailableContent(
    manifest: UpdateManifest,
    phase: UpdateDownloadPhase,
    onDownload: () -> Unit,
    onCancelDownload: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    Column(verticalArrangement = Arrangement.spacedBy(5.dp)) {
        Text(
            text = stringResource(R.string.update_available_title, manifest.versionName, manifest.versionCode),
            style = FullfoldTheme.type.itemTitle,
            color = colors.textPrimary,
        )
        Text(
            text = stringResource(R.string.update_size_line, formatBytes(manifest.sizeBytes)),
            style = FullfoldTheme.type.caption,
            color = colors.textSecondary,
        )
        Text(
            text = stringResource(R.string.update_sha_line, manifest.sha256.take(16)),
            style = FullfoldTheme.type.caption,
            color = colors.textSecondary,
        )
        if (manifest.notes.isNotBlank()) {
            Spacer(Modifier.height(3.dp))
            Text(
                text = stringResource(R.string.update_notes_label),
                style = FullfoldTheme.type.captionMedium,
                color = colors.textPrimary,
            )
            Text(
                text = manifest.notes,
                style = FullfoldTheme.type.bodyCompact,
                color = colors.textSecondary,
            )
        }
    }
    Spacer(Modifier.height(10.dp))
    when (phase) {
        UpdateDownloadPhase.Idle -> FfButton(
            text = stringResource(R.string.update_download_install),
            onClick = onDownload,
            modifier = Modifier.fillMaxWidth(),
            style = FfButtonStyle.Primary,
            leadingIcon = Lucide.CloudDownload,
        )

        is UpdateDownloadPhase.Downloading -> {
            val total = phase.totalBytes.coerceAtLeast(1L)
            val percent = ((phase.downloadedBytes.coerceIn(0L, total) * 100L) / total).toInt()
            UpdateSpinner(
                stringResource(
                    R.string.update_downloading,
                    percent,
                    formatBytes(phase.downloadedBytes),
                    formatBytes(phase.totalBytes),
                ),
            )
            UpdateActions {
                FfButton(
                    text = stringResource(R.string.update_cancel_download),
                    onClick = onCancelDownload,
                    modifier = Modifier.weight(1f),
                    style = FfButtonStyle.Secondary,
                )
            }
        }

        UpdateDownloadPhase.Verifying -> UpdateSpinner(stringResource(R.string.update_verifying))

        is UpdateDownloadPhase.Failed -> {
            UpdateMessage(
                icon = Lucide.TriangleAlert,
                text = downloadFailureMessage(phase.error),
                tint = colors.favorite,
            )
            UpdateActions {
                FfButton(
                    text = stringResource(R.string.update_retry_download),
                    onClick = onDownload,
                    modifier = Modifier.weight(1f),
                    style = FfButtonStyle.Primary,
                )
                FfButton(
                    text = stringResource(R.string.update_cancel),
                    onClick = onCancelDownload,
                    modifier = Modifier.weight(1f),
                    style = FfButtonStyle.Secondary,
                )
            }
        }
    }
}

@Composable
private fun statusLabel(state: UpdateUiState): String = stringResource(
    when (state) {
        UpdateUiState.Idle -> R.string.update_status_idle
        UpdateUiState.Checking -> R.string.update_status_checking
        is UpdateUiState.UpToDate -> R.string.update_status_up_to_date
        is UpdateUiState.Available -> R.string.update_status_available
        is UpdateUiState.MinSdkTooHigh, is UpdateUiState.AbiUnsupported -> R.string.update_status_incompatible
        is UpdateUiState.CheckFailed -> R.string.update_status_check_failed
        is UpdateUiState.VerifyFailed -> R.string.update_status_verify_failed
        is UpdateUiState.ReadyToInstall, is UpdateUiState.InstallPermissionRequired -> R.string.update_status_pending_install
        is UpdateUiState.InstallFailed -> R.string.update_status_install_failed
    },
)

@Composable
private fun checkFailureMessage(error: CheckFailure): String = when (error) {
    CheckFailure.Network -> stringResource(R.string.update_error_offline)
    CheckFailure.Timeout -> stringResource(R.string.update_error_timeout)
    is CheckFailure.Http -> stringResource(R.string.update_error_http, error.statusCode)
    CheckFailure.InvalidManifest -> stringResource(R.string.update_error_manifest)
}

@Composable
private fun downloadFailureMessage(error: DownloadFailure): String = when (error) {
    DownloadFailure.Network -> stringResource(R.string.update_error_download_offline)
    DownloadFailure.Timeout -> stringResource(R.string.update_error_download_timeout)
    is DownloadFailure.Http -> stringResource(R.string.update_error_download_http, error.statusCode)
    is DownloadFailure.TooLarge -> stringResource(R.string.update_error_download_too_large)
    is DownloadFailure.SizeMismatch -> stringResource(R.string.update_error_download_size)
    DownloadFailure.IoError -> stringResource(R.string.update_error_download_io)
}

@Composable
private fun installFailureMessage(error: InstallFailure): String = stringResource(
    when (error) {
        InstallFailure.NO_INSTALLER -> R.string.update_error_no_installer
        InstallFailure.PERMISSION_SETTINGS_UNAVAILABLE -> R.string.update_error_permission_settings
        InstallFailure.LAUNCH_FAILED -> R.string.update_error_install_failed
    },
)

@Composable
private fun UpdateMessage(icon: ImageVector, text: String, tint: Color) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.Top,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = tint,
            modifier = Modifier
                .padding(top = 1.dp)
                .size(15.dp),
        )
        Text(
            text = text,
            style = FullfoldTheme.type.bodyCompact,
            color = FullfoldTheme.colors.textPrimary,
        )
    }
}

@Composable
private fun UpdateSpinner(text: String) {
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
            text = text,
            style = FullfoldTheme.type.captionMedium,
            color = colors.textSecondary,
        )
    }
}

@Composable
private fun UpdateActions(content: @Composable RowScope.() -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
        content = content,
    )
}
