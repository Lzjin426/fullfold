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
}
