package com.lzjin.fullfold.data

import android.content.res.AssetManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap

/**
 * 随包演示图片的有界内存解码缓存。
 *
 * - 只解码 assets/demo/images 下的本地静态图，不联网、不写磁盘；
 * - 使用 48 MB LruCache，按请求尺寸做 2 的幂次级降采样（inSampleSize）；
 * - 解码在 IO 线程执行，缓存清理只影响内存，不影响随包资源。
 */
object DemoImageLoader {

    private const val MAX_CACHE_BYTES = 48 * 1024 * 1024
    private val lock = Any()

    private val cache = object : LruCache<String, Bitmap>(MAX_CACHE_BYTES) {
        override fun sizeOf(key: String, value: Bitmap): Int = value.byteCount
    }

    private fun cacheKey(path: String, maxSizePx: Int): String = "$path@$maxSizePx"

    fun peek(path: String, maxSizePx: Int): ImageBitmap? {
        val bitmap = synchronized(lock) { cache.get(cacheKey(path, maxSizePx)) }
        return bitmap?.asImageBitmap()
    }

    fun load(assets: AssetManager, path: String, maxSizePx: Int): ImageBitmap? {
        // 空/空白路径（如远端条目无预览时的占位路径）不触碰 AssetManager，直接回落占位。
        if (path.isBlank()) return null
        val key = cacheKey(path, maxSizePx)
        synchronized(lock) { cache.get(key)?.let { return it.asImageBitmap() } }

        return try {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            assets.open(path).use { stream -> BitmapFactory.decodeStream(stream, null, bounds) }
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null

            var sampleSize = 1
            val longestSide = maxOf(bounds.outWidth, bounds.outHeight)
            while (longestSide / sampleSize > maxSizePx) {
                sampleSize *= 2
            }

            val options = BitmapFactory.Options().apply {
                inSampleSize = sampleSize
                inPreferredConfig = Bitmap.Config.ARGB_8888
            }
            val bitmap = assets.open(path).use { stream ->
                BitmapFactory.decodeStream(stream, null, options)
            } ?: return null
            synchronized(lock) { cache.put(key, bitmap) }
            bitmap.asImageBitmap()
        } catch (_: Exception) {
            // 资源缺失（FileNotFoundException/IOException）或解码失败：返回 null 由界面保持占位，不崩溃。
            null
        } catch (_: OutOfMemoryError) {
            null
        }
    }

    fun clear() {
        synchronized(lock) { cache.evictAll() }
    }
}
