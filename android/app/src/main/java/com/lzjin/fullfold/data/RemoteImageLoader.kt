package com.lzjin.fullfold.data

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap

/**
 * 远端只读预览图的有界内存解码缓存（与 [DemoImageLoader] 同构，输入为已校验的预览字节）。
 *
 * - 键为 `资源 URI + 目标尺寸`（`remote-preview://<sha256>` 随内容变化，天然避免旧图串用）；
 * - 32 MB LruCache，按 [maxDecodePx] 做 2 的幂次级 inSampleSize 降采样；
 * - 解码/异常一律返回 null，由调用方回落到占位图标；不联网、不写磁盘（落盘由 LocalCacheStore L2 负责）。
 */
object RemoteImageLoader {

    private const val MAX_CACHE_BYTES = 32 * 1024 * 1024
    private val lock = Any()

    private val cache = object : LruCache<String, Bitmap>(MAX_CACHE_BYTES) {
        override fun sizeOf(key: String, value: Bitmap): Int = value.byteCount
    }

    private fun cacheKey(uri: String, maxSizePx: Int): String = "$uri@$maxSizePx"

    /** 内存缓存命中（不触发 IO）；用于 Compose 首帧直接显示已解码图片。 */
    fun peek(uri: String, maxSizePx: Int): ImageBitmap? {
        val bitmap = synchronized(lock) { cache.get(cacheKey(uri, maxSizePx)) }
        return bitmap?.asImageBitmap()
    }

    /** 在 IO 线程解码预览字节并按 [maxSizePx] 降采样；失败返回 null（不抛）。 */
    fun load(uri: String, bytes: ByteArray, maxSizePx: Int): ImageBitmap? {
        if (bytes.isEmpty()) return null
        val key = cacheKey(uri, maxSizePx)
        synchronized(lock) { cache.get(key)?.let { return it.asImageBitmap() } }
        return try {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null

            val options = BitmapFactory.Options().apply {
                inSampleSize = remoteSampleSize(bounds.outWidth, bounds.outHeight, maxSizePx)
                inPreferredConfig = Bitmap.Config.ARGB_8888
            }
            val bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options) ?: return null
            synchronized(lock) { cache.put(key, bitmap) }
            bitmap.asImageBitmap()
        } catch (_: Throwable) {
            null
        }
    }

    fun clear() {
        synchronized(lock) { cache.evictAll() }
    }
}

/** 按最长边与目标解码上限计算 2 的幂次 inSampleSize（纯函数，便于 JVM 单测）。 */
internal fun remoteSampleSize(width: Int, height: Int, maxDecodePx: Int): Int {
    if (width <= 0 || height <= 0) return 1
    val cap = maxDecodePx.coerceAtLeast(1)
    var sampleSize = 1
    val longestSide = maxOf(width, height)
    while (longestSide / sampleSize > cap && sampleSize < MAX_SAMPLE_SIZE) {
        sampleSize *= 2
    }
    return sampleSize
}

private const val MAX_SAMPLE_SIZE = 1 shl 30
