package com.lzjin.fullfold.data.update

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class UpdateManifestTest {

    private val validSha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"

    private fun manifestJson(
        versionName: String = "0.0.2",
        versionCode: Int = 2,
        minSdk: Int = 29,
        abi: String = "arm64-v8a",
        apkUrl: String = "https://fullfold.xyz/android/fullfold-android-0.0.2.apk",
        sha256: String = validSha,
        sizeBytes: Long = 12_000_000,
        publishedAt: String = "2026-12-30T00:00:00Z",
        notes: String = "修复目录同步问题；优化首屏加载。",
        extra: String = "",
    ): String = buildString {
        append("{")
        append("\"schema\":1,\"channel\":\"android\",")
        append("\"versionName\":\"$versionName\",\"versionCode\":$versionCode,")
        append("\"minSdk\":$minSdk,\"abi\":\"$abi\",\"apkUrl\":\"$apkUrl\",")
        append("\"sha256\":\"$sha256\",\"sizeBytes\":$sizeBytes,")
        append("\"publishedAt\":\"$publishedAt\",\"notes\":\"$notes\"")
        if (extra.isNotEmpty()) append(",$extra")
        append("}")
    }

    private fun parsed(json: String): UpdateManifest {
        val result = parseUpdateManifest(json)
        assertTrue("expected valid, got $result", result is ManifestParseResult.Valid)
        return (result as ManifestParseResult.Valid).manifest
    }

    private fun assertInvalid(json: String, reasonPrefix: String = "") {
        val result = parseUpdateManifest(json)
        assertTrue("expected invalid, got $result", result is ManifestParseResult.Invalid)
        if (reasonPrefix.isNotEmpty()) {
            assertTrue((result as ManifestParseResult.Invalid).reason.startsWith(reasonPrefix))
        }
    }

    @Test
    fun validManifestParsesAllFieldsAndIgnoresUnknown() {
        val manifest = parsed(manifestJson(extra = "\"futureField\":{\"nested\":[1,2,3]},\"unknown\":true"))
        assertEquals("0.0.2", manifest.versionName)
        assertEquals(2, manifest.versionCode)
        assertEquals(29, manifest.minSdk)
        assertEquals("arm64-v8a", manifest.abi)
        assertEquals(listOf("arm64-v8a"), manifest.abis)
        assertEquals("https://fullfold.xyz/android/fullfold-android-0.0.2.apk", manifest.apkUrl)
        assertEquals(validSha, manifest.sha256)
        assertEquals(12_000_000L, manifest.sizeBytes)
        assertEquals("2026-12-30T00:00:00Z", manifest.publishedAt)
        assertEquals("修复目录同步问题；优化首屏加载。", manifest.notes)
    }

    @Test
    fun notesOptionalAndTruncatedAt500Chars() {
        val withoutNotes = manifestJson().replace(",\"notes\":\"修复目录同步问题；优化首屏加载。\"", "")
        assertEquals("", parsed(withoutNotes).notes)
        val longNotes = parsed(manifestJson(notes = "a".repeat(600)))
        assertEquals(500, longNotes.notes.length)
    }

    @Test
    fun malformedOrIncompleteJsonIsRejected() {
        assertInvalid("", "empty")
        assertInvalid("{", "json:")
        assertInvalid("not json")
        assertInvalid("[]")
        assertInvalid("[{\"schema\":1}]")
        assertInvalid(manifestJson() + " trailing")
        assertInvalid(manifestJson().replace("\"schema\":1,", ""), "schema")
        assertInvalid(manifestJson().replace("\"schema\":1", "\"schema\":2"), "schema")
        assertInvalid(manifestJson().replace("\"schema\":1", "\"schema\":\"1\""), "schema")
        assertInvalid(manifestJson().replace("\"channel\":\"android\"", "\"channel\":\"ios\""), "channel")
        assertInvalid(manifestJson().replace("\"versionName\":\"0.0.2\",", ""), "versionName")
        assertInvalid(manifestJson(versionName = ""), "versionName")
        assertInvalid(manifestJson(versionName = "x".repeat(33)), "versionName")
        assertInvalid(manifestJson().replace("\"versionCode\":2", "\"versionCode\":0"), "versionCode")
        assertInvalid(manifestJson().replace("\"versionCode\":2", "\"versionCode\":2.5"), "versionCode")
        assertInvalid(manifestJson().replace("\"versionCode\":2", "\"versionCode\":\"2\""), "versionCode")
        assertInvalid(manifestJson(minSdk = 28), "minSdk")
        assertInvalid(manifestJson(abi = "armeabi"), "abi")
        assertInvalid(manifestJson(abi = "arm64-v8a+arm64-v8a"), "abi")
        assertInvalid(manifestJson(abi = "arm64-v8a+mips"), "abi")
        assertInvalid(manifestJson(sizeBytes = 0), "sizeBytes")
        assertInvalid(manifestJson(sizeBytes = UPDATE_APK_MAX_BYTES + 1), "sizeBytes")
        assertInvalid(manifestJson(publishedAt = "2026-12-30 00:00:00"), "publishedAt")
        assertInvalid(manifestJson().replace("\"notes\":\"修复目录同步问题；优化首屏加载。\"", "\"notes\":123"), "notes")
        assertInvalid(manifestJson().replace("\"channel\":\"android\",", "\"channel\":\"android\",\"channel\":\"android\","), "json:")
    }

    @Test
    fun sha256AndApkUrlAreStrictlyValidated() {
        assertInvalid(manifestJson(sha256 = validSha.dropLast(1)), "sha256")
        assertInvalid(manifestJson(sha256 = validSha + "0"), "sha256")
        assertInvalid(manifestJson(sha256 = validSha.uppercase()), "sha256")
        assertInvalid(manifestJson(sha256 = "g".repeat(64)), "sha256")
        assertInvalid(manifestJson(apkUrl = "http://fullfold.xyz/android/fullfold-android-0.0.2.apk"), "apkUrl")
        assertInvalid(manifestJson(apkUrl = "https://"), "apkUrl")
        assertInvalid(manifestJson(apkUrl = "https://fullfold.xyz/" + "a".repeat(520)), "apkUrl")
        assertValidUrl("https://fullfold.xyz/android/fullfold-android-0.0.2.apk")
    }

    private fun assertValidUrl(url: String) {
        assertEquals(url, parsed(manifestJson(apkUrl = url)).apkUrl)
    }

    @Test
    fun dualAbiManifestParsesIntoTwoAbis() {
        val manifest = parsed(manifestJson(abi = "arm64-v8a+x86_64"))
        assertEquals(listOf("arm64-v8a", "x86_64"), manifest.abis)
    }

    @Test
    fun bodyLargerThan64KiBIsRejected() {
        val padding = " ".repeat(UPDATE_MANIFEST_MAX_BYTES + 1)
        assertInvalid(manifestJson() + padding, "too_large")
    }

    @Test
    fun versionComparisonUsesVersionCodeOnly() {
        val manifest = parsed(manifestJson(versionName = "9.9.9", versionCode = 2))
        assertTrue(evaluateUpdate(manifest, 2, 35, listOf("arm64-v8a")) is UpdateDecision.UpToDate)
        assertTrue(evaluateUpdate(manifest, 3, 35, listOf("arm64-v8a")) is UpdateDecision.UpToDate)
        assertTrue(evaluateUpdate(manifest, 1, 35, listOf("arm64-v8a")) is UpdateDecision.Available)
        val lowerCodeHigherName = parsed(manifestJson(versionName = "99.0.0", versionCode = 1))
        assertTrue(evaluateUpdate(lowerCodeHigherName, 1, 35, listOf("arm64-v8a")) is UpdateDecision.UpToDate)
    }

    @Test
    fun minSdkAndAbiCompatibility() {
        val manifest = parsed(manifestJson(versionCode = 2, minSdk = 99))
        assertTrue(evaluateUpdate(manifest, 1, 35, listOf("arm64-v8a")) is UpdateDecision.MinSdkTooHigh)
        assertTrue(evaluateUpdate(manifest, 1, 29, listOf("arm64-v8a")) is UpdateDecision.MinSdkTooHigh)

        val arm64 = parsed(manifestJson(versionCode = 2, minSdk = 29, abi = "arm64-v8a"))
        assertTrue(evaluateUpdate(arm64, 1, 35, listOf("arm64-v8a")) is UpdateDecision.Available)
        assertTrue(evaluateUpdate(arm64, 1, 35, listOf("x86_64")) is UpdateDecision.AbiUnsupported)
        assertTrue(evaluateUpdate(arm64, 1, 35, listOf("x86_64", "arm64-v8a")) is UpdateDecision.Available)

        val dual = parsed(manifestJson(versionCode = 2, minSdk = 29, abi = "arm64-v8a+x86_64"))
        assertTrue(evaluateUpdate(dual, 1, 29, listOf("x86_64")) is UpdateDecision.Available)
        assertTrue(evaluateUpdate(dual, 1, 29, listOf("armeabi-v7a")) is UpdateDecision.AbiUnsupported)
    }

    @Test
    fun androidVersionNamesCoverSupportedApis() {
        assertEquals("10", androidVersionName(29))
        assertEquals("15", androidVersionName(35))
        assertEquals("17", androidVersionName(37))
        assertEquals("API 40", androidVersionName(40))
        assertFalse(androidVersionName(29).isEmpty())
    }
}
