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
import androidx.compose.runtime.setValue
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
import com.lzjin.fullfold.ui.theme.FullfoldTheme
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * 读取随包演示图片的轻量图片组件：IO 线程降采样解码 + 有界内存缓存，
 * 不使用第三方图片加载框架；圆形/圆角统一由 [cornerRadius] 控制。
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

    val initialBitmap = remember(assetPath, maxDecodePx) {
        DemoImageLoader.peek(assetPath, maxDecodePx)
    }
    var bitmap by remember(assetPath, maxDecodePx) {
        mutableStateOf<ImageBitmap?>(initialBitmap)
    }
    LaunchedEffect(assetPath, maxDecodePx) {
        if (bitmap == null) {
            bitmap = withContext(Dispatchers.IO) {
                DemoImageLoader.load(context.assets, assetPath, maxDecodePx)
            }
        }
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
