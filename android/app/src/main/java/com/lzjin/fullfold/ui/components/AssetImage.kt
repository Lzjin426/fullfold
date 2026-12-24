package com.lzjin.fullfold.ui.components

import androidx.compose.foundation.Image as FoundationImage
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.composables.icons.lucide.Image
import com.composables.icons.lucide.Lucide
import com.lzjin.fullfold.data.DemoImageLoader
import com.lzjin.fullfold.data.RemoteImageLoader
import com.lzjin.fullfold.data.remote.RemoteAssetUri
import com.lzjin.fullfold.ui.theme.FullfoldTheme
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/** 远端预览失败后的最多尝试次数（首次 + 重试 1 次）与重试等待。 */
private const val REMOTE_PREVIEW_MAX_ATTEMPTS = 2
private const val REMOTE_PREVIEW_RETRY_DELAY_MS = 250L

/**
 * 远端只读预览字节提供者（由 `FullfoldApp` 从 `MainViewModel` 注入）：入参为
 * `remote-preview://<sha256>` / `remote-item://<id>`，返回已校验的预览字节或 null。
 * 默认空实现：未注入时远端资源保持占位图标，不崩溃、不阻塞主线程。
 */
val LocalRemotePreviewProvider = staticCompositionLocalOf<suspend (String) -> ByteArray?> { { null } }

/**
 * 轻量图片组件：
 * - 随包演示资源走 [DemoImageLoader]（IO 线程降采样解码 + 有界内存缓存）；
 * - 远端只读资源（`remote-preview://` / `remote-item://`）经 [LocalRemotePreviewProvider] 取字节
 *   （L2 命中不联网、未命中按需下载后落 L2），再用 [RemoteImageLoader] 解码缓存；
 *   provider 为空/失败/无缓存时保持占位图标。
 * 圆形/圆角统一由 [cornerRadius] 控制；不引入第三方图片加载框架。
 */
@Composable
fun AssetImage(
    assetPath: String,
    contentDescription: String?,
    modifier: Modifier = Modifier,
    contentScale: ContentScale = ContentScale.Crop,
    cornerRadius: Dp? = null,
    maxDecodePx: Int = 480,
    placeholderColor: Color? = null,
    alignment: Alignment = Alignment.Center,
    iconTint: Color? = null,
) {
    val context = LocalContext.current
    val colors = FullfoldTheme.colors
    val radius = cornerRadius ?: FullfoldTheme.radii.card
    val shape = RoundedCornerShape(radius)
    val background = placeholderColor ?: colors.placeholder
    val fallbackIconTint = iconTint ?: colors.textTertiary.copy(alpha = 0.55f)
    // 空/空白路径（远端文章 preview=null 等）直接保持占位，不发起任何 IO。
    val hasAsset = assetPath.isNotBlank()
    val isRemote = hasAsset && RemoteAssetUri.isRemote(assetPath)
    val previewProvider by rememberUpdatedState(LocalRemotePreviewProvider.current)

    val initialBitmap = remember(assetPath, maxDecodePx, hasAsset, isRemote) {
        when {
            !hasAsset -> null
            isRemote -> RemoteImageLoader.peek(assetPath, maxDecodePx)
            else -> DemoImageLoader.peek(assetPath, maxDecodePx)
        }
    }
    var bitmap by remember(assetPath, maxDecodePx) {
        mutableStateOf<ImageBitmap?>(initialBitmap)
    }
    LaunchedEffect(assetPath, maxDecodePx, isRemote, hasAsset) {
        if (!hasAsset || bitmap != null) return@LaunchedEffect
        // 远端预览首次失败（provider 为空/暂时失败）时延迟重试 1 次；仍失败保持占位。
        // 仅针对当前可见卡片的首次展示，不做轮询或后台预取。
        val loaded = withContext(Dispatchers.IO) {
            val maxAttempts = if (isRemote) REMOTE_PREVIEW_MAX_ATTEMPTS else 1
            var attempt = 0
            var result: ImageBitmap? = null
            while (result == null && attempt < maxAttempts) {
                if (attempt > 0) delay(REMOTE_PREVIEW_RETRY_DELAY_MS)
                result = try {
                    if (isRemote) {
                        loadRemotePreview(assetPath, maxDecodePx, previewProvider)
                    } else {
                        DemoImageLoader.load(context.assets, assetPath, maxDecodePx)
                    }
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Throwable) {
                    null
                }
                attempt++
            }
            result
        }
        if (loaded != null) bitmap = loaded
    }

    Box(
        modifier = modifier
            .clip(shape)
            .background(background),
        contentAlignment = Alignment.Center,
    ) {
        val current = bitmap
        if (current != null) {
            FoundationImage(
                bitmap = current,
                contentDescription = contentDescription,
                modifier = Modifier.fillMaxSize(),
                contentScale = contentScale,
                alignment = alignment,
            )
        } else {
            Icon(
                imageVector = Lucide.Image,
                contentDescription = null,
                tint = fallbackIconTint,
                modifier = Modifier.size(20.dp),
            )
        }
    }
}

/** 远端预览：先查内存缓存，再经 provider 取字节（L2/下载）并解码；任一步失败返回 null。 */
private suspend fun loadRemotePreview(
    uri: String,
    maxDecodePx: Int,
    provider: suspend (String) -> ByteArray?,
): ImageBitmap? {
    RemoteImageLoader.peek(uri, maxDecodePx)?.let { return it }
    val bytes = try {
        provider(uri)
    } catch (e: CancellationException) {
        throw e
    } catch (_: Throwable) {
        null
    } ?: return null
    return RemoteImageLoader.load(uri, bytes, maxDecodePx)
}
