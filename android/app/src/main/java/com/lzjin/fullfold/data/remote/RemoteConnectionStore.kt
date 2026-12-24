package com.lzjin.fullfold.data.remote

/**
 * 已保存的 Worker 只读连接。
 *
 * [token] 为配对成功返回的 `qm_` 明文：只允许经 [RemoteConnectionStore] 存入应用私有安全存储，
 * 禁止进入日志、异常文案、界面状态或 URL。`toString()` 已脱敏，避免 data class 默认打印泄露。
 */
data class RemoteConnection(
    val baseUrl: String,
    val token: String,
    val libraryId: String,
    val label: String,
    val connectedAtMs: Long,
) {
    override fun toString(): String =
        "RemoteConnection(baseUrl=$baseUrl, libraryId=$libraryId, label=$label, " +
            "connectedAtMs=$connectedAtMs, token=<redacted>)"
}

/** 连接/凭据持久化契约；Android 实现见 [AndroidRemoteConnectionStore]，JVM 单测用 [InMemoryRemoteConnectionStore]。 */
interface RemoteConnectionStore {
    /** 读取已保存连接；未连接、字段不全或凭据无法解密时返回 null。 */
    fun read(): RemoteConnection?

    /** 原子替换保存新连接；返回是否写入成功（失败时不得破坏旧连接）。 */
    fun write(connection: RemoteConnection): Boolean

    /** 断开并清除连接与凭据；可重复调用。 */
    fun clear()
}

/** 对称加解密原始凭据；Android 实现使用 Keystore AES-GCM，测试可注入 fake。 */
interface RemoteSecretCodec {
    /** 加密明文；失败返回 null（不得回显明文）。 */
    fun encrypt(plaintext: String): String?

    /** 解密并校验完整性；失败返回 null。 */
    fun decrypt(ciphertext: String): String?
}

/** 纯内存连接存储：用于 JVM 单测与不落盘场景。 */
class InMemoryRemoteConnectionStore(
    initial: RemoteConnection? = null,
) : RemoteConnectionStore {
    private val lock = Any()
    private var connection: RemoteConnection? = initial

    override fun read(): RemoteConnection? = synchronized(lock) { connection }

    override fun write(connection: RemoteConnection): Boolean = synchronized(lock) {
        this.connection = connection
        true
    }

    override fun clear() {
        synchronized(lock) { connection = null }
    }
}
