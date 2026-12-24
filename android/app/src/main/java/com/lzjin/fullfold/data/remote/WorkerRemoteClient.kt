package com.lzjin.fullfold.data.remote

import com.lzjin.fullfold.data.cache.LocalCacheStore
import java.io.File
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import uniffi.fullfold_android_ffi.FfiException

/** 可展示的配对失败：`code` 为稳定错误码，`message` 为固定中文文案，均不含任何 token/短码。 */
data class PairFailure(
    val code: String,
    val message: String,
    val retryable: Boolean,
    /** 已脱敏的诊断详情（移除 `qm_`/`qp_`/Bearer 片段），仅供日志/调试，不可直接展示给用户。 */
    val detail: String = "",
) {
    override fun toString(): String =
        "PairFailure(code=$code, message=$message, retryable=$retryable, detail=$detail)"
}

class PairException(val failure: PairFailure) : Exception(failure.message)

sealed interface ConnectResult {
    data class Connected(val connection: RemoteConnection) : ConnectResult
    data class Failed(val failure: PairFailure) : ConnectResult
}

/**
 * Worker v1 配对 + 会话 + 预览门面（不触碰 UI/数据库，纯 Kotlin 可 JVM 单测）。
 *
 * - 所有阻塞 FFI 调用切到 [ioDispatcher]，调用方无需再自行切换；
 * - 配对错误映射为 [PairFailure]（保留稳定 code，绝不回显 token/配对码）；
 * - [openSession] 每次关闭旧会话并新建（保证刷新看到最新 catalog）；[fetchPreview] 复用当前活动会话；
 * - 不自动轮询；取消/关闭安全可重复调用。
 */
class WorkerRemoteClient(
    private val sessionFactory: WorkerSessionFactory = UniffiWorkerSessionFactory,
    private val pairer: WorkerPairer = UniffiWorkerPairer,
    val timeoutMs: Int = DEFAULT_TIMEOUT_MS,
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
    private val clock: () -> Long = { System.currentTimeMillis() },
    private val tempDirProvider: () -> File = { File(System.getProperty("java.io.tmpdir"), "fullfold-preview") },
) {
    private val sessionMutex = Mutex()
    private val lock = Any()
    private val tempSeq = AtomicLong(0L)

    @Volatile
    private var activeSession: WorkerSessionFacade? = null

    @Volatile
    private var activeConnection: RemoteConnection? = null

    /** 配对：校验参数后调用 `pairMobile(baseUrl, code, label, timeoutMs)`；失败抛 [PairException]。 */
    suspend fun pair(baseUrl: String, code: String, label: String? = null): MobilePairResult {
        val normalizedUrl = normalizeWorkerBaseUrl(baseUrl)
            ?: throw PairException(
                PairFailure("invalid_config", "连接地址无效，请填写以 http:// 或 https:// 开头的 Worker 地址。", false),
            )
        if (timeoutMs !in RemoteReadConfig.MIN_TIMEOUT_MS..RemoteReadConfig.MAX_TIMEOUT_MS) {
            throw PairException(PairFailure("invalid_config", "连接参数无效，请重新打开配对页面。", false))
        }
        val normalizedCode = code.trim()
        if (normalizedCode.isEmpty()) {
            throw PairException(PairFailure("invalid_request", "请输入桌面端生成的一次性配对码。", false))
        }
        val normalizedLabel = label?.trim()?.takeIf { it.isNotEmpty() }
        if (normalizedLabel != null && normalizedLabel.length > MAX_LABEL_LENGTH) {
            throw PairException(PairFailure("invalid_request", "设备名称过长（最多 64 个字符）。", false))
        }
        return withContext(ioDispatcher) {
            try {
                pairer.pair(normalizedUrl, normalizedCode, normalizedLabel, timeoutMs)
            } catch (e: PairException) {
                throw e
            } catch (e: CancellationException) {
                throw e
            } catch (e: Throwable) {
                throw PairException(mapPairFailure(e))
            }
        }
    }

    /**
     * 配对 → 保存连接 → 返回连接信息；配对失败不触碰 [store]（旧连接保持不变）。
     */
    suspend fun connect(
        baseUrl: String,
        code: String,
        label: String? = null,
        store: RemoteConnectionStore,
    ): ConnectResult {
        val paired = try {
            pair(baseUrl, code, label)
        } catch (e: PairException) {
            return ConnectResult.Failed(e.failure)
        }
        val normalizedUrl = normalizeWorkerBaseUrl(baseUrl) ?: return ConnectResult.Failed(
            PairFailure("invalid_config", "连接地址无效，请填写以 http:// 或 https:// 开头的 Worker 地址。", false),
        )
        val connection = RemoteConnection(
            baseUrl = normalizedUrl,
            token = paired.token,
            libraryId = paired.libraryId,
            label = label?.trim().orEmpty(),
            connectedAtMs = clock(),
        )
        val saved = try {
            withContext(ioDispatcher) { store.write(connection) }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Throwable) {
            false
        }
        if (!saved) {
            return ConnectResult.Failed(
                PairFailure("store_failed", "无法保存连接信息，请检查本机存储后重试。", true),
            )
        }
        return ConnectResult.Connected(connection)
    }

    /** 打开新会话（关闭旧会话）；失败抛 [RemoteReadException]（不包含 token）。 */
    suspend fun openSession(connection: RemoteConnection): WorkerSessionFacade = withContext(ioDispatcher) {
        if (connection.token.isBlank()) {
            throw RemoteReadException(RemoteReadError.InvalidConfig("missing mobile token"))
        }
        val baseUrl = normalizeWorkerBaseUrl(connection.baseUrl)
            ?: throw RemoteReadException(RemoteReadError.InvalidConfig("invalid baseUrl"))
        if (timeoutMs !in RemoteReadConfig.MIN_TIMEOUT_MS..RemoteReadConfig.MAX_TIMEOUT_MS) {
            throw RemoteReadException(RemoteReadError.InvalidConfig("timeoutMs out of range: $timeoutMs"))
        }
        sessionMutex.withLock {
            val previous = synchronized(lock) {
                val old = activeSession
                activeSession = null
                activeConnection = null
                old
            }
            previous?.let { closeQuietly(it) }
            val created = try {
                sessionFactory.open(baseUrl, connection.token, timeoutMs)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Throwable) {
                throw toRemoteReadException(e)
            }
            synchronized(lock) {
                activeSession = created
                activeConnection = connection
            }
            created
        }
    }

    /**
     * 下载并校验预览：调 `fetchPreview(preview.sha256, preview.bytes, destDir)`，读取字节并删除临时文件。
     * 只有 FFI `verified=true`、长度与 SHA-256 全部吻合才返回字节；否则抛 [RemoteReadException]。
     */
    suspend fun fetchPreview(
        itemId: String,
        preview: RemoteMobilePreview,
        tempRoot: File? = null,
    ): ByteArray {
        val session = activeSession
            ?: throw RemoteReadException(RemoteReadError.InvalidConfig("session not opened"))
        if (!PREVIEW_SHA256_RE.matches(preview.sha256) || preview.bytes !in 1L..MAX_PREVIEW_BYTES) {
            throw RemoteReadException(RemoteReadError.InvalidConfig("invalid preview reference for $itemId"))
        }
        return withContext(ioDispatcher) {
            val root = tempRoot ?: tempDirProvider()
            if (!root.isDirectory && !root.mkdirs()) {
                throw RemoteReadException(RemoteReadError.Io("cannot create preview temp dir"))
            }
            val destDir = File(root, "p_${preview.sha256.take(16)}_${tempSeq.incrementAndGet()}")
            if (!destDir.mkdirs()) {
                throw RemoteReadException(RemoteReadError.Io("cannot create preview work dir"))
            }
            try {
                val fetched = try {
                    session.fetchPreview(preview.sha256, preview.bytes, destDir.absolutePath)
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Throwable) {
                    throw toRemoteReadException(e)
                }
                val file = File(fetched.path)
                val bytes = try {
                    if (file.isFile) file.readBytes() else null
                } catch (_: Throwable) {
                    null
                } ?: throw RemoteReadException(RemoteReadError.Io("preview file missing after download"))
                val shaOk = LocalCacheStore.sha256Hex(bytes).equals(preview.sha256, ignoreCase = true)
                if (!fetched.verified || !fetched.sha256.equals(preview.sha256, ignoreCase = true) ||
                    fetched.bytes != preview.bytes || bytes.size.toLong() != preview.bytes || !shaOk
                ) {
                    throw RemoteReadException(RemoteReadError.Protocol("preview verification failed for $itemId"))
                }
                bytes
            } finally {
                runCatching { destDir.deleteRecursively() }
            }
        }
    }

    /**
     * 按需读取条目正文与 `files/` 清单：经当前活动会话调用 `fetchItemContent(itemId)`。
     * 参数非法/未开会话/底层失败均抛 [RemoteReadException]（错误文案已脱敏，不含 token）。
     */
    suspend fun fetchItemContent(itemId: String): RemoteMobileItemContent {
        if (!RemoteAssetUri.isSafeItemId(itemId)) {
            throw RemoteReadException(RemoteReadError.InvalidConfig("invalid itemId"))
        }
        val session = activeSession
            ?: throw RemoteReadException(RemoteReadError.InvalidConfig("session not opened"))
        return withContext(ioDispatcher) {
            try {
                val content = session.fetchItemContent(itemId)
                if (content.itemId != itemId) {
                    throw RemoteReadException(RemoteReadError.Protocol("item content id mismatch"))
                }
                content
            } catch (e: CancellationException) {
                throw e
            } catch (e: Throwable) {
                throw toRemoteReadException(e)
            }
        }
    }

    /**
     * 按需读取条目 `files/` 下文件：经当前活动会话调用 `fetchItemFile(itemId, relativePath, destDir)`，
     * 返回已校验落盘的元数据（路径在 `destDir/<itemId>/<relativePath>`，由调用方读取后清理）。
     */
    suspend fun fetchItemFile(
        itemId: String,
        relativePath: String,
        destDir: File,
    ): RemoteMediaFile {
        if (!RemoteAssetUri.isSafeItemId(itemId)) {
            throw RemoteReadException(RemoteReadError.InvalidConfig("invalid itemId"))
        }
        if (!RemoteAssetUri.isSafeItemRelativePath(relativePath)) {
            throw RemoteReadException(RemoteReadError.InvalidConfig("invalid relativePath"))
        }
        val session = activeSession
            ?: throw RemoteReadException(RemoteReadError.InvalidConfig("session not opened"))
        return withContext(ioDispatcher) {
            try {
                val fetched = session.fetchItemFile(itemId, relativePath, destDir.absolutePath)
                if (fetched.itemId != itemId) {
                    throw RemoteReadException(RemoteReadError.Protocol("item file id mismatch"))
                }
                fetched
            } catch (e: CancellationException) {
                throw e
            } catch (e: Throwable) {
                throw toRemoteReadException(e)
            }
        }
    }

    /** 协作式取消当前在途请求；无会话时安全空操作。 */
    fun cancel() {
        val current = activeSession ?: return
        runCatching { current.cancel() }
    }

    /** 释放当前会话与活动连接；可重复调用。 */
    fun close() {
        val current = synchronized(lock) {
            val existing = activeSession
            activeSession = null
            activeConnection = null
            existing
        }
        current?.let { closeQuietly(it) }
    }

    /** 当前活动连接（可能为 null）；仅用于会话状态判断，不用于展示 token。 */
    internal fun activeConnectionOrNull(): RemoteConnection? = activeConnection

    private fun closeQuietly(session: WorkerSessionFacade) {
        runCatching { session.cancel() }
        runCatching { session.close() }
    }

    companion object {
        const val DEFAULT_TIMEOUT_MS: Int = 4_000
        const val MAX_LABEL_LENGTH: Int = 64
        const val MAX_PREVIEW_BYTES: Long = 33_554_432L
        private val PREVIEW_SHA256_RE = Regex("^[0-9a-fA-F]{64}$")
    }
}

/** 规范化 Worker 根地址：仅 http/https、无空白、去掉结尾 `/`；非法返回 null。 */
internal fun normalizeWorkerBaseUrl(raw: String): String? {
    val trimmed = raw.trim().trimEnd('/')
    if (!trimmed.startsWith("http://") && !trimmed.startsWith("https://")) return null
    if (trimmed.any { it.isWhitespace() }) return null
    val schemeEnd = trimmed.indexOf("://") + 3
    return if (trimmed.length > schemeEnd) trimmed else null
}

/** 去除可能混入详情文本的令牌/配对码片段。 */
internal fun redactSecrets(text: String): String {
    var out = text
    SECRET_PATTERNS.forEach { regex -> out = regex.replace(out, "<redacted>") }
    return out
}

/**
 * `FfiException`/异常 → [PairFailure] 的可展示映射。
 * 只依赖白名单错误码前缀，不包含 token、配对码或响应体。
 */
internal fun mapPairFailure(error: Throwable): PairFailure {
    val mapped: RemoteReadError = when (error) {
        is RemoteReadException -> error.error
        is FfiException -> mapFfiException(error)
        else -> RemoteReadErrorMapper.fromThrowable(error)
    }
    val rawDetail = when (mapped) {
        is RemoteReadError.NotFound -> mapped.detail
        is RemoteReadError.Network -> mapped.detail
        is RemoteReadError.Timeout -> mapped.detail
        is RemoteReadError.Cancelled -> mapped.detail
        is RemoteReadError.Protocol -> mapped.detail
        is RemoteReadError.InvalidConfig -> mapped.detail
        is RemoteReadError.Io -> mapped.detail
        is RemoteReadError.Unavailable -> mapped.detail
    }
    val detail = redactSecrets(rawDetail)
    return when (mapped) {
        is RemoteReadError.Protocol -> when {
            rawDetail.startsWith("pair_expired:") -> PairFailure(
                "pair_expired", "配对码已过期，请在桌面端重新生成。", false, detail,
            )
            rawDetail.startsWith("pair_used:") -> PairFailure(
                "pair_used", "配对码已被使用，请在桌面端重新生成。", false, detail,
            )
            rawDetail.startsWith("pair_invalid:") -> PairFailure(
                "pair_invalid", "配对码无效，请检查后重试。", false, detail,
            )
            else -> PairFailure("pair_protocol", "配对响应异常，请升级服务端后重试。", true, detail)
        }
        is RemoteReadError.InvalidConfig -> when {
            rawDetail.startsWith("invalid_request:") -> PairFailure(
                "invalid_request", "配对请求参数非法，请检查配对码与设备名称。", false, detail,
            )
            else -> PairFailure("invalid_config", "连接地址或参数无效，请检查服务地址。", false, detail)
        }
        is RemoteReadError.NotFound -> PairFailure(
            "server_outdated", "服务端版本过旧，不支持移动配对，请先升级 Worker。", false, detail,
        )
        is RemoteReadError.Network -> when {
            rawDetail.startsWith("too_many_mobile_tokens:") -> PairFailure(
                "too_many_mobile_tokens", "手机只读凭据数量已达上限，请在桌面端吊销旧设备后重试。", false, detail,
            )
            detail.contains("401") -> PairFailure(
                "pair_unauthorized", "配对请求未通过认证，请检查配对码后重试。", true, detail,
            )
            detail.contains("503") -> PairFailure(
                "service_unavailable", "配对服务暂不可用，请稍后重试。", true, detail,
            )
            else -> PairFailure("network", "无法连接配对服务，请检查网络后重试。", true, detail)
        }
        is RemoteReadError.Timeout -> PairFailure("timeout", "配对请求超时，请检查网络后重试。", true, detail)
        is RemoteReadError.Cancelled -> PairFailure("cancelled", "配对已取消。", true, detail)
        is RemoteReadError.Io -> PairFailure("io", "本机存储读写失败，请重试。", true, detail)
        is RemoteReadError.Unavailable -> PairFailure("unavailable", "原生同步组件不可用。", true, detail)
    }
}

private fun toRemoteReadException(error: Throwable): RemoteReadException {
    val mapped = when (error) {
        is RemoteReadException -> error.error
        is FfiException -> mapFfiException(error)
        else -> RemoteReadErrorMapper.fromThrowable(error)
    }
    return RemoteReadException(redactReadError(mapped))
}

/** 纵深防御：即便底层异常文案带入令牌/配对码片段，也先脱敏再外抛。 */
private fun redactReadError(error: RemoteReadError): RemoteReadError = when (error) {
    is RemoteReadError.NotFound -> RemoteReadError.NotFound(redactSecrets(error.detail))
    is RemoteReadError.Network -> RemoteReadError.Network(redactSecrets(error.detail))
    is RemoteReadError.Timeout -> RemoteReadError.Timeout(redactSecrets(error.detail))
    is RemoteReadError.Cancelled -> RemoteReadError.Cancelled(redactSecrets(error.detail))
    is RemoteReadError.Protocol -> RemoteReadError.Protocol(redactSecrets(error.detail))
    is RemoteReadError.InvalidConfig -> RemoteReadError.InvalidConfig(redactSecrets(error.detail))
    is RemoteReadError.Io -> RemoteReadError.Io(redactSecrets(error.detail))
    is RemoteReadError.Unavailable -> RemoteReadError.Unavailable(redactSecrets(error.detail))
}

private val SECRET_PATTERNS = listOf(
    Regex("qm_[A-Za-z0-9_-]{8,}"),
    Regex("qp_[A-Za-z0-9_-]{8,}"),
    Regex("(?i)bearer\\s+[A-Za-z0-9._~+/=<>-]+"),
)
