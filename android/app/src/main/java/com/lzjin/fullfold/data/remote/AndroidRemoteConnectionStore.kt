package com.lzjin.fullfold.data.remote

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Android 连接存储：独立 `SharedPreferences` 文件 `fullfold-remote-sync`（`MODE_PRIVATE`）。
 *
 * - 非敏感元数据（baseUrl / libraryId / label / connectedAtMs）明文存于该私有文件；
 * - `qm_` 令牌只以 Keystore AES-256-GCM 密文形式落盘（`AndroidKeystoreSecretCodec`），
 *   密文格式为 `base64(iv_len || iv || ciphertext+tag)`；
 * - 解密失败/密钥丢失视为未连接（返回 null），不崩溃、不打印令牌；
 * - 不写任何日志，也不把令牌放进异常或返回值之外的字段。
 */
class AndroidRemoteConnectionStore(
    context: Context,
    private val codec: RemoteSecretCodec = AndroidKeystoreSecretCodec(),
) : RemoteConnectionStore {

    private val prefs = context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    override fun read(): RemoteConnection? {
        val baseUrl = prefs.getString(KEY_BASE_URL, null)?.takeIf { it.isNotBlank() } ?: return null
        val libraryId = prefs.getString(KEY_LIBRARY_ID, null)?.takeIf { it.isNotBlank() } ?: return null
        val cipherText = prefs.getString(KEY_TOKEN_CIPHER, null)?.takeIf { it.isNotBlank() } ?: return null
        val token = runCatching { codec.decrypt(cipherText) }.getOrNull()?.takeIf { it.isNotBlank() } ?: return null
        return RemoteConnection(
            baseUrl = baseUrl,
            token = token,
            libraryId = libraryId,
            label = prefs.getString(KEY_LABEL, "").orEmpty(),
            connectedAtMs = prefs.getLong(KEY_CONNECTED_AT, 0L),
        )
    }

    override fun write(connection: RemoteConnection): Boolean {
        val cipherText = runCatching { codec.encrypt(connection.token) }.getOrNull()
            ?.takeIf { it.isNotBlank() }
            ?: return false
        return prefs.edit()
            .putString(KEY_BASE_URL, connection.baseUrl)
            .putString(KEY_TOKEN_CIPHER, cipherText)
            .putString(KEY_LIBRARY_ID, connection.libraryId)
            .putString(KEY_LABEL, connection.label)
            .putLong(KEY_CONNECTED_AT, connection.connectedAtMs)
            .commit()
    }

    override fun clear() {
        prefs.edit()
            .remove(KEY_BASE_URL)
            .remove(KEY_TOKEN_CIPHER)
            .remove(KEY_LIBRARY_ID)
            .remove(KEY_LABEL)
            .remove(KEY_CONNECTED_AT)
            .commit()
    }

    companion object {
        /** 独立配置文件：不混入应用其他设置，断开时可整体清理。 */
        const val PREFS_NAME = "fullfold-remote-sync"

        private const val KEY_BASE_URL = "base_url"
        private const val KEY_TOKEN_CIPHER = "token_cipher"
        private const val KEY_LIBRARY_ID = "library_id"
        private const val KEY_LABEL = "label"
        private const val KEY_CONNECTED_AT = "connected_at_ms"
    }
}

/**
 * Android Keystore AES-256-GCM 凭据包裹器：密钥不可导出，仅本应用可用。
 * 任何异常一律吞掉并返回 null（不泄露明文，调用方按未连接/写入失败处理）。
 */
class AndroidKeystoreSecretCodec(
    private val keyAlias: String = DEFAULT_KEY_ALIAS,
) : RemoteSecretCodec {

    override fun encrypt(plaintext: String): String? {
        return try {
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.ENCRYPT_MODE, secretKey())
            val iv = cipher.iv
            val encrypted = cipher.doFinal(plaintext.toByteArray(Charsets.UTF_8))
            val combined = ByteArray(1 + iv.size + encrypted.size)
            combined[0] = iv.size.toByte()
            System.arraycopy(iv, 0, combined, 1, iv.size)
            System.arraycopy(encrypted, 0, combined, 1 + iv.size, encrypted.size)
            Base64.encodeToString(combined, Base64.NO_WRAP)
        } catch (_: Throwable) {
            null
        }
    }

    override fun decrypt(ciphertext: String): String? {
        return try {
            val combined = Base64.decode(ciphertext, Base64.NO_WRAP)
            if (combined.size < 2) return null
            val ivSize = combined[0].toInt() and 0xFF
            if (ivSize < MIN_IV_BYTES || combined.size <= 1 + ivSize) return null
            val iv = combined.copyOfRange(1, 1 + ivSize)
            val encrypted = combined.copyOfRange(1 + ivSize, combined.size)
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, secretKey(), GCMParameterSpec(GCM_TAG_BITS, iv))
            String(cipher.doFinal(encrypted), Charsets.UTF_8)
        } catch (_: Throwable) {
            null
        }
    }

    @Synchronized
    private fun secretKey(): SecretKey {
        val keyStore = KeyStore.getInstance(KEYSTORE_PROVIDER).apply { load(null) }
        (keyStore.getKey(keyAlias, null) as? SecretKey)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE_PROVIDER)
        generator.init(
            KeyGenParameterSpec.Builder(
                keyAlias,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(KEY_SIZE_BITS)
                .build(),
        )
        return generator.generateKey()
    }

    companion object {
        const val KEYSTORE_PROVIDER = "AndroidKeyStore"
        const val DEFAULT_KEY_ALIAS = "fullfold_remote_sync_token"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
        private const val GCM_TAG_BITS = 128
        private const val MIN_IV_BYTES = 12
        private const val KEY_SIZE_BITS = 256
    }
}
