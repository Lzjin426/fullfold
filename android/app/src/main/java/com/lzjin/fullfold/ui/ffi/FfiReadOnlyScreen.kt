package com.lzjin.fullfold.ui.ffi

import android.graphics.BitmapFactory
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.composables.icons.lucide.ChevronRight
import com.composables.icons.lucide.CircleCheck
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.TriangleAlert
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.remote.FfiLogCode
import com.lzjin.fullfold.data.remote.FfiLogEntry
import com.lzjin.fullfold.data.remote.FfiReadOnlyState
import com.lzjin.fullfold.data.remote.RemoteCatalogItem
import com.lzjin.fullfold.data.remote.RemoteCatalogPage
import com.lzjin.fullfold.data.remote.RemoteMediaFile
import com.lzjin.fullfold.data.remote.RemoteReadConfig
import com.lzjin.fullfold.data.remote.RemoteReadError
import com.lzjin.fullfold.ui.components.FfButton
import com.lzjin.fullfold.ui.components.FfButtonStyle
import com.lzjin.fullfold.ui.components.FfCard
import com.lzjin.fullfold.ui.components.ReadOnlyBadge
import com.lzjin.fullfold.ui.components.TopBar
import com.lzjin.fullfold.ui.theme.FullfoldTheme
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File

/**
 * FFI 只读链路最小验证页（预集成）：仅连接本机只读测试服务，不访问真实云端。
 * 所有可见文案入 `strings.xml`，样式复用 `FullfoldTheme` token 与共享组件。
 */
@Composable
fun FfiReadOnlyScreen(
    state: FfiReadOnlyState,
    onBack: () -> Unit,
    onReadCatalog: () -> Unit,
    onLoadNext: () -> Unit,
    onSelectItem: (String) -> Unit,
    onOpenMedia: (String) -> Unit,
    onTimeoutTest: () -> Unit,
    onCancelTest: () -> Unit,
    onErrorTest: () -> Unit,
    onClearLog: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val context = LocalContext.current
    val destDir = remember(context) { File(context.filesDir, "ffi-media").absolutePath }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(colors.background),
    ) {
        TopBar(
            title = stringResource(R.string.ffi_title),
            subtitle = stringResource(R.string.ffi_subtitle),
            horizontalPadding = 16.dp,
            onBack = onBack,
            actions = { ReadOnlyBadge(text = stringResource(R.string.ffi_badge)) },
        )
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f)
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .padding(horizontal = 16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Spacer(Modifier.height(2.dp))
            ConfigCard(state)
            ActionButtons(
                state = state,
                onReadCatalog = onReadCatalog,
                onLoadNext = onLoadNext,
                onOpenMedia = { onOpenMedia(destDir) },
                onTimeoutTest = onTimeoutTest,
                onCancelTest = onCancelTest,
                onErrorTest = onErrorTest,
            )
            if (state.busy) {
                BusyRow()
            }
            ErrorCard(state)
            state.page?.let { page -> CatalogCard(state, page) }
            state.items.forEach { item ->
                ItemCard(
                    item = item,
                    selected = state.selectedItemId == item.id,
                    onSelect = { onSelectItem(item.id) },
                )
            }
            state.media?.let { media -> MediaCard(media = media, localVerified = state.mediaVerifiedLocally) }
            LogCard(log = state.log, onClearLog = onClearLog)
            Spacer(Modifier.height(24.dp))
        }
    }
}

@Composable
private fun ConfigCard(state: FfiReadOnlyState) {
    val colors = FullfoldTheme.colors
    FfCard(
        modifier = Modifier.fillMaxWidth(),
        shape = FullfoldTheme.radii.cardShape,
        color = colors.surface,
    ) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    text = stringResource(R.string.ffi_config_title),
                    style = FullfoldTheme.type.label,
                    color = colors.textPrimary,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    text = stringResource(R.string.ffi_local_note),
                    style = FullfoldTheme.type.micro,
                    color = colors.accentStrong,
                )
            }
            Spacer(Modifier.height(6.dp))
            MonoLine(
                stringResource(
                    R.string.ffi_config_line,
                    state.config.baseUrl,
                    state.config.prefix,
                    state.config.timeoutMs,
                    state.pageSize,
                ),
            )
        }
    }
}

@Composable
private fun ActionButtons(
    state: FfiReadOnlyState,
    onReadCatalog: () -> Unit,
    onLoadNext: () -> Unit,
    onOpenMedia: () -> Unit,
    onTimeoutTest: () -> Unit,
    onCancelTest: () -> Unit,
    onErrorTest: () -> Unit,
) {
    val enabled = !state.busy
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FfButton(
                text = stringResource(R.string.ffi_btn_read),
                onClick = onReadCatalog,
                modifier = Modifier.weight(1f),
                style = FfButtonStyle.Primary,
                enabled = enabled,
            )
            FfButton(
                text = stringResource(R.string.ffi_btn_next),
                onClick = onLoadNext,
                modifier = Modifier.weight(1f),
                style = FfButtonStyle.Secondary,
                trailingIcon = Lucide.ChevronRight,
                enabled = enabled && state.hasMore,
            )
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FfButton(
                text = stringResource(R.string.ffi_btn_media),
                onClick = onOpenMedia,
                modifier = Modifier.weight(1f),
                style = FfButtonStyle.Secondary,
                enabled = enabled && state.selectedItem != null,
            )
            FfButton(
                text = stringResource(R.string.ffi_btn_timeout),
                onClick = onTimeoutTest,
                modifier = Modifier.weight(1f),
                style = FfButtonStyle.Secondary,
                enabled = enabled,
            )
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FfButton(
                text = stringResource(R.string.ffi_btn_cancel),
                onClick = onCancelTest,
                modifier = Modifier.weight(1f),
                style = FfButtonStyle.Secondary,
                enabled = enabled,
            )
            FfButton(
                text = stringResource(R.string.ffi_btn_error),
                onClick = onErrorTest,
                modifier = Modifier.weight(1f),
                style = FfButtonStyle.Secondary,
                enabled = enabled,
            )
        }
    }
}

@Composable
private fun BusyRow() {
    val colors = FullfoldTheme.colors
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        CircularProgressIndicator(
            color = colors.accent,
            trackColor = colors.progressTrack,
            strokeWidth = 2.dp,
            modifier = Modifier.size(14.dp),
        )
        Text(
            text = stringResource(R.string.ffi_busy),
            style = FullfoldTheme.type.caption,
            color = colors.accentStrong,
        )
    }
}

@Composable
private fun ErrorCard(state: FfiReadOnlyState) {
    val error = state.error ?: return
    val colors = FullfoldTheme.colors
    val expected = state.errorExpected
    val accent = if (expected) colors.accentStrong else MaterialTheme.colorScheme.error
    FfCard(
        modifier = Modifier.fillMaxWidth(),
        shape = FullfoldTheme.radii.cardShape,
        color = if (expected) colors.accentSoft else colors.surface,
        borderColor = accent.copy(alpha = 0.45f),
    ) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(
                    imageVector = if (expected) Lucide.CircleCheck else Lucide.TriangleAlert,
                    contentDescription = null,
                    tint = accent,
                    modifier = Modifier.size(16.dp),
                )
                Text(
                    text = stringResource(
                        if (expected) R.string.ffi_error_expected else R.string.ffi_error_unexpected,
                        errorKindLabel(error),
                    ),
                    style = FullfoldTheme.type.label,
                    color = accent,
                )
            }
            if (error.detail.isNotBlank()) {
                Spacer(Modifier.height(4.dp))
                Text(
                    text = error.detail,
                    style = FullfoldTheme.type.caption,
                    color = colors.textSecondary,
                )
            }
        }
    }
}

@Composable
private fun errorKindLabel(error: RemoteReadError): String = when (error) {
    is RemoteReadError.NotFound -> stringResource(R.string.ffi_err_not_found)
    is RemoteReadError.Network -> stringResource(R.string.ffi_err_network)
    is RemoteReadError.Timeout -> stringResource(R.string.ffi_err_timeout)
    is RemoteReadError.Cancelled -> stringResource(R.string.ffi_err_cancelled)
    is RemoteReadError.Protocol -> stringResource(R.string.ffi_err_protocol)
    is RemoteReadError.InvalidConfig -> stringResource(R.string.ffi_err_invalid_config)
    is RemoteReadError.Io -> stringResource(R.string.ffi_err_io)
    is RemoteReadError.Unavailable -> stringResource(R.string.ffi_err_unavailable)
}

@Composable
private fun CatalogCard(state: FfiReadOnlyState, page: RemoteCatalogPage) {
    val colors = FullfoldTheme.colors
    FfCard(
        modifier = Modifier.fillMaxWidth(),
        shape = FullfoldTheme.radii.heroShape,
        color = colors.surfaceSecondary,
    ) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    text = stringResource(R.string.ffi_catalog_title),
                    style = FullfoldTheme.type.sectionTitle,
                    color = colors.textPrimary,
                    modifier = Modifier.weight(1f),
                )
                Icon(
                    imageVector = Lucide.CircleCheck,
                    contentDescription = null,
                    tint = colors.accentStrong,
                    modifier = Modifier.size(17.dp),
                )
            }
            Spacer(Modifier.height(6.dp))
            MonoLine(stringResource(R.string.ffi_meta_head, page.headSeq, page.headId))
            MonoLine(stringResource(R.string.ffi_meta_commit, page.commitSha.take(16)))
            MonoLine(stringResource(R.string.ffi_meta_tree, page.treeSha.take(16)))
            MonoLine(
                stringResource(
                    R.string.ffi_meta_counts,
                    page.entriesTotal,
                    page.itemsTotal,
                    page.offset,
                    page.pageSize,
                ),
            )
            MonoLine(
                stringResource(
                    R.string.ffi_meta_loaded,
                    state.items.size,
                    page.itemsTotal,
                    page.requests,
                    page.elapsedMs,
                ),
            )
            Spacer(Modifier.height(4.dp))
            Text(
                text = stringResource(R.string.ffi_catalog_verify_note),
                style = FullfoldTheme.type.caption,
                color = colors.accentStrong,
            )
        }
    }
}

@Composable
private fun ItemCard(
    item: RemoteCatalogItem,
    selected: Boolean,
    onSelect: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    FfCard(
        modifier = Modifier.fillMaxWidth(),
        onClick = onSelect,
        shape = radii.cardShape,
        color = if (selected) colors.accentSoft else colors.surface,
        borderColor = if (selected) colors.accent else colors.cardBorder,
    ) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    text = item.title,
                    style = FullfoldTheme.type.itemTitle,
                    color = colors.textPrimary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                if (item.verified) {
                    Spacer(Modifier.width(8.dp))
                    Text(
                        text = stringResource(R.string.ffi_verified_badge),
                        style = FullfoldTheme.type.micro,
                        color = colors.accentStrong,
                    )
                }
            }
            Spacer(Modifier.height(4.dp))
            MonoLine(stringResource(R.string.ffi_item_line, item.id, item.kind, item.itemBytes))
            MonoLine(stringResource(R.string.ffi_item_path, item.itemPath))
            MonoLine(stringResource(R.string.ffi_item_sha, item.itemSha256.take(16)))
            item.sourceUrl?.takeIf { it.isNotBlank() }?.let { source ->
                MonoLine(stringResource(R.string.ffi_item_source, source))
            }
            Spacer(Modifier.height(4.dp))
            Text(
                text = stringResource(R.string.ffi_item_open_hint),
                style = FullfoldTheme.type.caption,
                color = if (selected) colors.accentStrong else colors.textSecondary,
            )
        }
    }
}

@Composable
private fun MediaCard(media: RemoteMediaFile, localVerified: Boolean?) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    var bitmap by remember(media.path) { mutableStateOf<ImageBitmap?>(null) }
    var decoding by remember(media.path) { mutableStateOf(true) }

    LaunchedEffect(media.path) {
        bitmap = withContext(Dispatchers.IO) {
            runCatching { BitmapFactory.decodeFile(media.path)?.asImageBitmap() }.getOrNull()
        }
        decoding = false
    }

    FfCard(
        modifier = Modifier.fillMaxWidth(),
        shape = radii.heroShape,
        color = colors.surfaceSecondary,
    ) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 12.dp)) {
            Text(
                text = stringResource(R.string.ffi_media_title),
                style = FullfoldTheme.type.sectionTitle,
                color = colors.textPrimary,
            )
            Spacer(Modifier.height(8.dp))
            val previewShape = radii.controlShape
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(180.dp)
                    .clip(previewShape)
                    .background(colors.surface)
                    .border(1.dp, colors.cardBorder, previewShape),
                contentAlignment = Alignment.Center,
            ) {
                val image = bitmap
                when {
                    image != null -> Image(
                        bitmap = image,
                        contentDescription = stringResource(R.string.ffi_image_desc),
                        contentScale = ContentScale.Fit,
                        modifier = Modifier
                            .fillMaxSize()
                            .padding(8.dp),
                    )
                    decoding -> Text(
                        text = stringResource(R.string.ffi_decoding),
                        style = FullfoldTheme.type.caption,
                        color = colors.textSecondary,
                    )
                    else -> Text(
                        text = stringResource(R.string.ffi_decode_failed),
                        style = FullfoldTheme.type.caption,
                        color = MaterialTheme.colorScheme.error,
                    )
                }
            }
            Spacer(Modifier.height(8.dp))
            MonoLine(stringResource(R.string.ffi_media_meta, media.itemId, media.bytes, media.mime))
            val verifiedText = stringResource(
                if (media.verified) R.string.ffi_verified_ok else R.string.ffi_unverified,
            )
            MonoLine(stringResource(R.string.ffi_media_sha, media.sha256, verifiedText))
            localVerified?.let { ok ->
                MonoLine(
                    stringResource(
                        R.string.ffi_media_local,
                        stringResource(if (ok) R.string.ffi_local_ok else R.string.ffi_local_mismatch),
                    ),
                )
            }
            MonoLine(stringResource(R.string.ffi_media_path, media.path))
            MonoLine(stringResource(R.string.ffi_media_requests, media.requests, media.elapsedMs))
        }
    }
}

@Composable
private fun LogCard(log: List<FfiLogEntry>, onClearLog: () -> Unit) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    FfCard(
        modifier = Modifier.fillMaxWidth(),
        shape = radii.cardShape,
        color = colors.surfaceSecondary,
    ) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    text = stringResource(R.string.ffi_log_title),
                    style = FullfoldTheme.type.captionMedium,
                    color = colors.textPrimary,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    text = stringResource(R.string.ffi_log_clear),
                    style = FullfoldTheme.type.captionMedium,
                    color = colors.accentStrong,
                    modifier = Modifier
                        .clip(radii.capsuleShape)
                        .clickable(onClick = onClearLog)
                        .padding(horizontal = 8.dp, vertical = 3.dp),
                )
            }
            Spacer(Modifier.height(6.dp))
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = 220.dp)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                if (log.isEmpty()) {
                    Text(
                        text = stringResource(R.string.ffi_log_empty),
                        style = FullfoldTheme.type.micro,
                        color = colors.textTertiary,
                        fontFamily = FontFamily.Monospace,
                    )
                }
                log.forEach { entry ->
                    val label = stringResource(logLabelRes(entry.code))
                    val line = if (entry.detail.isBlank()) label else "$label ${entry.detail}"
                    Text(
                        text = line,
                        style = FullfoldTheme.type.micro,
                        color = colors.textSecondary,
                        fontFamily = FontFamily.Monospace,
                    )
                }
            }
        }
    }
}

private fun logLabelRes(code: FfiLogCode): Int = when (code) {
    FfiLogCode.READ_START -> R.string.ffi_log_read_start
    FfiLogCode.READ_OK -> R.string.ffi_log_read_ok
    FfiLogCode.READ_FAILED -> R.string.ffi_log_read_failed
    FfiLogCode.NEXT_START -> R.string.ffi_log_next_start
    FfiLogCode.NEXT_OK -> R.string.ffi_log_next_ok
    FfiLogCode.NEXT_FAILED -> R.string.ffi_log_next_failed
    FfiLogCode.NEXT_OUT_OF_RANGE -> R.string.ffi_log_next_out_of_range
    FfiLogCode.MEDIA_START -> R.string.ffi_log_media_start
    FfiLogCode.MEDIA_OK -> R.string.ffi_log_media_ok
    FfiLogCode.MEDIA_FAILED -> R.string.ffi_log_media_failed
    FfiLogCode.TIMEOUT_START -> R.string.ffi_log_timeout_start
    FfiLogCode.TIMEOUT_OK -> R.string.ffi_log_timeout_ok
    FfiLogCode.TIMEOUT_UNEXPECTED -> R.string.ffi_log_timeout_unexpected
    FfiLogCode.CANCEL_START -> R.string.ffi_log_cancel_start
    FfiLogCode.CANCEL_CALLED -> R.string.ffi_log_cancel_called
    FfiLogCode.CANCEL_OK -> R.string.ffi_log_cancel_ok
    FfiLogCode.CANCEL_UNEXPECTED -> R.string.ffi_log_cancel_unexpected
    FfiLogCode.ERROR_START -> R.string.ffi_log_error_start
    FfiLogCode.ERROR_MATCHED -> R.string.ffi_log_error_matched
    FfiLogCode.ERROR_UNEXPECTED -> R.string.ffi_log_error_unexpected
    FfiLogCode.STALE_DROPPED -> R.string.ffi_log_stale_dropped
    FfiLogCode.LEFT_PAGE -> R.string.ffi_log_left_page
}

@Composable
private fun MonoLine(text: String) {
    Text(
        text = text,
        style = FullfoldTheme.type.micro,
        color = FullfoldTheme.colors.textSecondary,
        fontFamily = FontFamily.Monospace,
    )
}
