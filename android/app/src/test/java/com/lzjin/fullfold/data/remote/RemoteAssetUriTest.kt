package com.lzjin.fullfold.data.remote

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class RemoteAssetUriTest {

    private val sha = "a".repeat(64)

    @Test
    fun recognizesPreviewAndItemUrisOnly() {
        assertTrue(RemoteAssetUri.isRemote("remote-preview://$sha"))
        assertTrue(RemoteAssetUri.isRemote("remote-item://cap_m3mock_000001"))
        assertFalse(RemoteAssetUri.isRemote(""))
        assertFalse(RemoteAssetUri.isRemote("demo/images/01.webp"))
        assertFalse(RemoteAssetUri.isRemote("https://example.invalid/remote-preview://x"))
        assertFalse(RemoteAssetUri.isRemote("remote-preview:/$sha"))
    }

    @Test
    fun parsesPreviewShaAndItemId() {
        assertEquals(sha, RemoteAssetUri.previewSha("remote-preview://$sha"))
        assertEquals(sha, RemoteAssetUri.previewSha("  remote-preview://$sha  "))
        assertEquals(sha, RemoteAssetUri.previewSha("remote-preview:// $sha "))
        assertNull(RemoteAssetUri.previewSha("remote-preview://"))
        assertNull(RemoteAssetUri.previewSha("remote-preview://   "))
        assertNull(RemoteAssetUri.previewSha("remote-item://cap_1"))

        assertEquals("cap_m3mock_000001", RemoteAssetUri.itemId("remote-item://cap_m3mock_000001"))
        assertEquals("cap_m3mock_000001", RemoteAssetUri.itemId("remote-item:// cap_m3mock_000001 "))
        assertNull(RemoteAssetUri.itemId("remote-item://"))
        assertNull(RemoteAssetUri.itemId("remote-item://   "))
        assertNull(RemoteAssetUri.itemId("remote-preview://$sha"))
    }

    @Test
    fun recognizesItemFileUriAndRoundTripsSafePaths() {
        assertTrue(RemoteAssetUri.isRemote("remote-item-file://cap_m3mock_000007/files/inline/hero.png"))
        assertFalse(RemoteAssetUri.isRemote("remote-item-file:/cap_1/files/a.png"))
        assertFalse(RemoteAssetUri.isRemote("https://example.invalid/remote-item-file://x"))

        val uri = RemoteAssetUri.itemFileUri("cap_m3mock_000007", "files/inline/hero.png")
        assertEquals("remote-item-file://cap_m3mock_000007/files/inline/hero.png", uri)
        assertEquals("cap_m3mock_000007" to "files/inline/hero.png", RemoteAssetUri.itemFile(uri))

        // 空格/中文/百分号路径逐段编码并可无损解析。
        val unicode = RemoteAssetUri.itemFileUri("cap_条目_1", "files/inline/图 1%20.png")
        assertEquals("cap_条目_1" to "files/inline/图 1%20.png", RemoteAssetUri.itemFile(unicode))
        assertTrue(unicode.contains("%20"))
        assertTrue(unicode.contains("%25"))
    }

    @Test
    fun rejectsUnsafeItemFileUris() {
        listOf(
            "remote-item-file://",
            "remote-item-file://cap_1",
            "remote-item-file://cap_1/",
            "remote-item-file:///files/a.png",
            "remote-item-file://../files/a.png",
            "remote-item-file://cap_1/files/../secret.png",
            "remote-item-file://cap_1/files/./a.png",
            "remote-item-file://cap_1/files//a.png",
            "remote-item-file://cap_1/files\\a.png",
            "remote-item-file://cap_1/files/a:b.png",
            "remote-item-file://cap_1/other/a.png",
            "remote-item-file://cap_1/files/a%ZZ.png",
            "remote-preview://${"a".repeat(64)}",
        ).forEach { bad ->
            assertNull("expected null for $bad", RemoteAssetUri.itemFile(bad))
        }
        assertFalse(RemoteAssetUri.isSafeItemId(""))
        assertFalse(RemoteAssetUri.isSafeItemId(".."))
        assertFalse(RemoteAssetUri.isSafeItemId("a/b"))
        assertFalse(RemoteAssetUri.isSafeItemId("a b"))
        assertFalse(RemoteAssetUri.isSafeItemId("a".repeat(257)))
        assertFalse(RemoteAssetUri.isSafeItemRelativePath("files/"))
        assertFalse(RemoteAssetUri.isSafeItemRelativePath("/files/a.png"))
        assertTrue(RemoteAssetUri.isSafeItemRelativePath("files/inline/hero.png"))
    }
}
