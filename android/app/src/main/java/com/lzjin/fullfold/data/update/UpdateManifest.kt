package com.lzjin.fullfold.data.update

/**
 * 应用内手动检查更新：清单地址、上限常量、清单模型、严格解析与版本比较。
 * 纯 Kotlin（不依赖 Android/网络），便于 JVM 单测；仅用户点击「检查更新」时单次 GET 清单。
 */

/** 更新清单固定地址（HTTPS，仅用户点击时请求，不落盘缓存）。 */
const val UPDATE_MANIFEST_URL = "https://fullfold.xyz/android/update.json"
const val UPDATE_MANIFEST_SCHEMA = 1
const val UPDATE_CHANNEL_ANDROID = "android"

/** 清单响应体上限（64 KiB）与连接/读取超时（各 5 s，总计 ≤10 s）。 */
const val UPDATE_MANIFEST_MAX_BYTES = 64 * 1024
const val UPDATE_CONNECT_TIMEOUT_MS = 5_000
const val UPDATE_READ_TIMEOUT_MS = 5_000

/** APK 下载：连接超时 10 s、读取超时 15 s、单包上限 500 MB。 */
const val UPDATE_APK_CONNECT_TIMEOUT_MS = 10_000
const val UPDATE_APK_READ_TIMEOUT_MS = 15_000
const val UPDATE_APK_MAX_BYTES = 500L * 1024 * 1024

/** 私有缓存子目录（仅存放更新 APK，不清理 cacheDir 其它内容）。 */
const val UPDATE_CACHE_DIR_NAME = "update_apk"
const val UPDATE_APK_MIME_TYPE = "application/vnd.android.package-archive"

private const val MAX_VERSION_NAME_LENGTH = 32
private const val MAX_URL_LENGTH = 512
private const val MAX_NOTES_LENGTH = 500
private const val MIN_MANIFEST_MIN_SDK = 29
private val ALLOWED_ABIS = setOf("arm64-v8a", "x86_64", "armeabi-v7a")
private val SHA256_RE = Regex("^[0-9a-f]{64}$")
private val PUBLISHED_AT_RE = Regex("^\\d{4}-\\d{2}-\\d{2}T\\d{2}:\\d{2}:\\d{2}Z$")

data class UpdateManifest(
    val versionName: String,
    val versionCode: Int,
    val minSdk: Int,
    val abi: String,
    val abis: List<String>,
    val apkUrl: String,
    val sha256: String,
    val sizeBytes: Long,
    val publishedAt: String,
    val notes: String,
)

sealed interface ManifestParseResult {
    data class Valid(val manifest: UpdateManifest) : ManifestParseResult
    data class Invalid(val reason: String) : ManifestParseResult
}

sealed interface UpdateDecision {
    data object UpToDate : UpdateDecision
    data class Available(val manifest: UpdateManifest) : UpdateDecision
    data class MinSdkTooHigh(val manifest: UpdateManifest) : UpdateDecision
    data class AbiUnsupported(val manifest: UpdateManifest) : UpdateDecision
}

/** 严格解析平铺清单 JSON；任何必填字段缺失/类型不符/越界/非法值均拒绝整份清单。 */
fun parseUpdateManifest(raw: String): ManifestParseResult {
    if (raw.isBlank()) return ManifestParseResult.Invalid("empty")
    if (raw.toByteArray(Charsets.UTF_8).size > UPDATE_MANIFEST_MAX_BYTES) {
        return ManifestParseResult.Invalid("too_large")
    }
    val fields = try {
        FlatJsonParser.parseObject(raw)
    } catch (e: JsonFormatException) {
        return ManifestParseResult.Invalid("json:${e.message}")
    }
    if (fields.isEmpty()) return ManifestParseResult.Invalid("empty")

    val schema = fields["schema"].intOrNull() ?: return ManifestParseResult.Invalid("schema")
    if (schema != UPDATE_MANIFEST_SCHEMA.toLong()) return ManifestParseResult.Invalid("schema")

    val channel = fields["channel"].stringOrNull() ?: return ManifestParseResult.Invalid("channel")
    if (channel != UPDATE_CHANNEL_ANDROID) return ManifestParseResult.Invalid("channel")

    val versionName = fields["versionName"].stringOrNull() ?: return ManifestParseResult.Invalid("versionName")
    if (versionName.isBlank() || versionName.length > MAX_VERSION_NAME_LENGTH) {
        return ManifestParseResult.Invalid("versionName")
    }

    val versionCodeValue = fields["versionCode"].intOrNull() ?: return ManifestParseResult.Invalid("versionCode")
    if (versionCodeValue <= 0 || versionCodeValue > Int.MAX_VALUE) {
        return ManifestParseResult.Invalid("versionCode")
    }

    val minSdkValue = fields["minSdk"].intOrNull() ?: return ManifestParseResult.Invalid("minSdk")
    if (minSdkValue < MIN_MANIFEST_MIN_SDK || minSdkValue > Int.MAX_VALUE) {
        return ManifestParseResult.Invalid("minSdk")
    }

    val abi = fields["abi"].stringOrNull() ?: return ManifestParseResult.Invalid("abi")
    val abis = parseAbiList(abi) ?: return ManifestParseResult.Invalid("abi")

    val apkUrl = fields["apkUrl"].stringOrNull() ?: return ManifestParseResult.Invalid("apkUrl")
    if (!isValidHttpsUrl(apkUrl)) return ManifestParseResult.Invalid("apkUrl")

    val sha256 = fields["sha256"].stringOrNull() ?: return ManifestParseResult.Invalid("sha256")
    if (!SHA256_RE.matches(sha256)) return ManifestParseResult.Invalid("sha256")

    val sizeBytes = fields["sizeBytes"].intOrNull() ?: return ManifestParseResult.Invalid("sizeBytes")
    if (sizeBytes <= 0 || sizeBytes > UPDATE_APK_MAX_BYTES) return ManifestParseResult.Invalid("sizeBytes")

    val publishedAt = fields["publishedAt"].stringOrNull() ?: return ManifestParseResult.Invalid("publishedAt")
    if (!PUBLISHED_AT_RE.matches(publishedAt)) return ManifestParseResult.Invalid("publishedAt")

    val notes = when (val rawNotes = fields["notes"]) {
        null -> ""
        is JsonValue.Str -> rawNotes.value.take(MAX_NOTES_LENGTH)
        else -> return ManifestParseResult.Invalid("notes")
    }

    return ManifestParseResult.Valid(
        UpdateManifest(
            versionName = versionName,
            versionCode = versionCodeValue.toInt(),
            minSdk = minSdkValue.toInt(),
            abi = abi,
            abis = abis,
            apkUrl = apkUrl,
            sha256 = sha256,
            sizeBytes = sizeBytes,
            publishedAt = publishedAt,
            notes = notes,
        ),
    )
}

/** 版本比较：仅用 `versionCode` 严格递增判定；再检查 `minSdk` 与设备 ABI 兼容性。 */
fun evaluateUpdate(
    manifest: UpdateManifest,
    currentVersionCode: Int,
    deviceSdk: Int,
    supportedAbis: List<String>,
): UpdateDecision {
    if (manifest.versionCode <= currentVersionCode) return UpdateDecision.UpToDate
    if (manifest.minSdk > deviceSdk) return UpdateDecision.MinSdkTooHigh(manifest)
    val device = supportedAbis.map { it.lowercase() }.toSet()
    if (manifest.abis.none { it.lowercase() in device }) return UpdateDecision.AbiUnsupported(manifest)
    return UpdateDecision.Available(manifest)
}

/** 清单 `abi` 允许单值或以 `+` 连接的多值（如 `arm64-v8a+x86_64`）。 */
private fun parseAbiList(raw: String): List<String>? {
    if (raw.isBlank()) return null
    val parts = raw.split("+")
    if (parts.isEmpty() || parts.size > ALLOWED_ABIS.size) return null
    if (parts.any { it !in ALLOWED_ABIS }) return null
    if (parts.toSet().size != parts.size) return null
    return parts
}

private fun isValidHttpsUrl(raw: String): Boolean {
    if (raw.length > MAX_URL_LENGTH) return false
    if (!raw.startsWith("https://", ignoreCase = true)) return false
    return try {
        val uri = java.net.URI(raw)
        uri.scheme.equals("https", ignoreCase = true) && !uri.host.isNullOrBlank()
    } catch (e: Exception) {
        false
    }
}

/** Android API 级别到发行版本名的展示映射（仅用于系统版本过低提示）。 */
fun androidVersionName(apiLevel: Int): String = when (apiLevel) {
    29 -> "10"
    30 -> "11"
    31, 32 -> "12"
    33 -> "13"
    34 -> "14"
    35 -> "15"
    36 -> "16"
    37 -> "17"
    else -> "API $apiLevel"
}
