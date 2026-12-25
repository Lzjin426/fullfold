package com.lzjin.fullfold.data.update

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.SocketTimeoutException
import java.net.URL
import java.security.MessageDigest
import kotlin.coroutines.coroutineContext

/** 清单 GET 结果（仅用户点击时触发；不跟随重定向、不落盘缓存）。 */
sealed interface ManifestFetchResult {
    data class Ok(val body: String) : ManifestFetchResult
    data class HttpError(val statusCode: Int) : ManifestFetchResult
    data object Timeout : ManifestFetchResult
    data object TooLarge : ManifestFetchResult
    data object NetworkError : ManifestFetchResult
}

fun interface UpdateManifestFetcher {
    suspend fun fetch(url: String): ManifestFetchResult
}

/** APK 流式下载结果；失败时下载器负责删除目标临时文件。 */
sealed interface ApkDownloadResult {
    data class Success(val bytes: Long) : ApkDownloadResult
    data class HttpError(val statusCode: Int) : ApkDownloadResult
    data object Timeout : ApkDownloadResult
    data object NetworkError : ApkDownloadResult
    data class TooLarge(val limitBytes: Long) : ApkDownloadResult
    data class SizeMismatch(val expected: Long, val actual: Long) : ApkDownloadResult
    data object IoError : ApkDownloadResult
}

fun interface ApkDownloader {
    suspend fun download(
        url: String,
        destination: File,
        expectedBytes: Long,
        maxBytes: Long,
        onProgress: (downloadedBytes: Long, totalBytes: Long) -> Unit,
    ): ApkDownloadResult
}

/** 真实 HTTPS 清单请求：连接/读取各 5 s、响应体上限 64 KiB、拒绝非 HTTPS 与重定向。 */
class HttpUpdateManifestFetcher(
    private val connectTimeoutMs: Int = UPDATE_CONNECT_TIMEOUT_MS,
    private val readTimeoutMs: Int = UPDATE_READ_TIMEOUT_MS,
    private val maxBytes: Int = UPDATE_MANIFEST_MAX_BYTES,
) : UpdateManifestFetcher {
    override suspend fun fetch(url: String): ManifestFetchResult = withContext(Dispatchers.IO) {
        if (!isHttpsUrl(url)) return@withContext ManifestFetchResult.NetworkError
        var connection: HttpURLConnection? = null
        val handle = coroutineContext[Job]?.invokeOnCompletion { cause ->
            if (cause != null) runCatching { connection?.disconnect() }
        }
        try {
            connection = openConnection(url, connectTimeoutMs, readTimeoutMs).apply {
                setRequestProperty("Accept", "application/json")
            }
            val code = connection.responseCode
            if (code != HttpURLConnection.HTTP_OK) return@withContext ManifestFetchResult.HttpError(code)
            val body = connection.inputStream.use { input ->
                val out = ByteArrayOutputStream()
                val buffer = ByteArray(4096)
                while (true) {
                    val read = input.read(buffer)
                    if (read < 0) break
                    if (out.size() + read > maxBytes) return@withContext ManifestFetchResult.TooLarge
                    out.write(buffer, 0, read)
                }
                out.toByteArray().toString(Charsets.UTF_8)
            }
            ManifestFetchResult.Ok(body)
        } catch (e: SocketTimeoutException) {
            coroutineContext.ensureActive()
            ManifestFetchResult.Timeout
        } catch (e: IOException) {
            coroutineContext.ensureActive()
            ManifestFetchResult.NetworkError
        } catch (e: SecurityException) {
            coroutineContext.ensureActive()
            ManifestFetchResult.NetworkError
        } finally {
            handle?.dispose()
            runCatching { connection?.disconnect() }
        }
    }
}

/** 真实 APK 流式下载：写入应用私有缓存目录的临时文件，限制声明大小与 500 MB 上限。 */
class HttpApkDownloader(
    private val connectTimeoutMs: Int = UPDATE_APK_CONNECT_TIMEOUT_MS,
    private val readTimeoutMs: Int = UPDATE_APK_READ_TIMEOUT_MS,
) : ApkDownloader {
    override suspend fun download(
        url: String,
        destination: File,
        expectedBytes: Long,
        maxBytes: Long,
        onProgress: (downloadedBytes: Long, totalBytes: Long) -> Unit,
    ): ApkDownloadResult = withContext(Dispatchers.IO) {
        if (!isHttpsUrl(url)) return@withContext ApkDownloadResult.NetworkError
        var connection: HttpURLConnection? = null
        var output: FileOutputStream? = null
        var succeeded = false
        val handle = coroutineContext[Job]?.invokeOnCompletion { cause ->
            if (cause != null) runCatching { connection?.disconnect() }
        }
        try {
            val parent = destination.parentFile
            if (parent != null && !parent.isDirectory && !parent.mkdirs()) return@withContext ApkDownloadResult.IoError
            connection = openConnection(url, connectTimeoutMs, readTimeoutMs).apply {
                setRequestProperty("Accept", "application/octet-stream")
            }
            val code = connection.responseCode
            if (code != HttpURLConnection.HTTP_OK) return@withContext ApkDownloadResult.HttpError(code)
            val limit = minOf(maxBytes, if (expectedBytes > 0) expectedBytes else maxBytes)
            val stream = FileOutputStream(destination)
            output = stream
            var total = 0L
            connection.inputStream.use { input ->
                val buffer = ByteArray(16 * 1024)
                while (true) {
                    val read = input.read(buffer)
                    if (read < 0) break
                    total += read
                    if (total > maxBytes) return@withContext ApkDownloadResult.TooLarge(maxBytes)
                    if (expectedBytes > 0 && total > expectedBytes) {
                        return@withContext ApkDownloadResult.SizeMismatch(expectedBytes, total)
                    }
                    if (total > limit) return@withContext ApkDownloadResult.TooLarge(limit)
                    stream.write(buffer, 0, read)
                    onProgress(total, expectedBytes)
                }
            }
            stream.flush()
            if (expectedBytes > 0 && total != expectedBytes) {
                return@withContext ApkDownloadResult.SizeMismatch(expectedBytes, total)
            }
            succeeded = true
            ApkDownloadResult.Success(total)
        } catch (e: SocketTimeoutException) {
            coroutineContext.ensureActive()
            ApkDownloadResult.Timeout
        } catch (e: IOException) {
            coroutineContext.ensureActive()
            ApkDownloadResult.NetworkError
        } catch (e: SecurityException) {
            coroutineContext.ensureActive()
            ApkDownloadResult.IoError
        } finally {
            handle?.dispose()
            runCatching { output?.close() }
            runCatching { connection?.disconnect() }
            if (!succeeded) runCatching { destination.delete() }
        }
    }
}

/** 流式计算文件 SHA-256（小写十六进制）；仅用于下载校验。 */
fun sha256File(file: File): String {
    val digest = MessageDigest.getInstance("SHA-256")
    file.inputStream().use { input ->
        val buffer = ByteArray(64 * 1024)
        while (true) {
            val read = input.read(buffer)
            if (read < 0) break
            digest.update(buffer, 0, read)
        }
    }
    return digest.digest().toHexLower()
}

private fun ByteArray.toHexLower(): String {
    val hex = CharArray(size * 2)
    for (i in indices) {
        val value = this[i].toInt() and 0xFF
        hex[i * 2] = HEX_DIGITS[value ushr 4]
        hex[i * 2 + 1] = HEX_DIGITS[value and 0x0F]
    }
    return String(hex)
}

private const val HEX_DIGITS = "0123456789abcdef"

private fun isHttpsUrl(raw: String): Boolean =
    raw.startsWith("https://", ignoreCase = true) && raw.length > "https://".length

private fun openConnection(url: String, connectTimeoutMs: Int, readTimeoutMs: Int): HttpURLConnection =
    (URL(url).openConnection() as HttpURLConnection).apply {
        requestMethod = "GET"
        instanceFollowRedirects = false
        useCaches = false
        connectTimeout = connectTimeoutMs
        readTimeout = readTimeoutMs
    }
