package com.lzjin.fullfold.ui

import com.lzjin.fullfold.data.remote.RemoteRepoState
import com.lzjin.fullfold.data.remote.RemoteRepoStatus
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class LibraryPresentationTest {

    private fun state(
        status: RemoteRepoStatus,
        itemCount: Int = 0,
        loadedFromCache: Boolean = false,
    ) = RemoteRepoState(
        status = status,
        itemCount = itemCount,
        loadedFromCache = loadedFromCache,
    )

    @Test
    fun disconnectedAndErrorWithoutCacheStayDemo() {
        val disconnected = state(RemoteRepoStatus.DISCONNECTED)
        assertEquals(LibraryPresentation.DEMO, libraryPresentationOf(disconnected))
        assertEquals(SettingsPresentation(LibraryPresentation.DEMO, true, true, false), settingsPresentationOf(disconnected))
        assertEquals(SidebarSyncStatus.UNLINKED, sidebarPresentationOf(disconnected).syncStatus)
        assertFalse(sidebarPresentationOf(disconnected).isRemote)

        val error = state(RemoteRepoStatus.ERROR, itemCount = 0)
        assertEquals(LibraryPresentation.DEMO, libraryPresentationOf(error))
        assertTrue(settingsPresentationOf(error).showDemoCard)
        assertTrue(settingsPresentationOf(error).showCloudSync)
        assertEquals(SidebarSyncStatus.UNLINKED, sidebarPresentationOf(error).syncStatus)
    }

    @Test
    fun connectedCatalogAndFallbackUseRemotePresentation() {
        listOf(
            RemoteRepoStatus.CONNECTED_CATALOG,
            RemoteRepoStatus.CONNECTED_TREE_FALLBACK,
        ).forEach { status ->
            val s = state(status, itemCount = 80)
            assertEquals(LibraryPresentation.REMOTE, libraryPresentationOf(s))
            val settings = settingsPresentationOf(s)
            assertTrue(settings.isRemote)
            assertFalse(settings.showDemoCard)
            assertFalse(settings.showCloudSync)
            assertTrue(settings.useRemoteCopy)
            val sidebar = sidebarPresentationOf(s)
            assertTrue(sidebar.isRemote)
            assertEquals(SidebarSyncStatus.REMOTE_CONNECTED, sidebar.syncStatus)
        }
    }

    @Test
    fun offlineCacheUsesRemoteOfflinePresentation() {
        val s = state(RemoteRepoStatus.OFFLINE_CACHE, itemCount = 80, loadedFromCache = true)
        val settings = settingsPresentationOf(s)
        assertTrue(settings.isRemote)
        assertFalse(settings.showDemoCard)
        assertFalse(settings.showCloudSync)
        assertEquals(SidebarSyncStatus.REMOTE_OFFLINE, sidebarPresentationOf(s).syncStatus)
        assertTrue(s.showsRemoteOffline())
    }

    @Test
    fun connectingKeepsConnectedUiWhenCatalogStillPresent() {
        val fresh = state(RemoteRepoStatus.CONNECTING, itemCount = 0)
        assertEquals(LibraryPresentation.DEMO, libraryPresentationOf(fresh))
        assertTrue(settingsPresentationOf(fresh).showCloudSync)

        val retryOnline = state(RemoteRepoStatus.CONNECTING, itemCount = 80, loadedFromCache = false)
        assertEquals(LibraryPresentation.REMOTE, libraryPresentationOf(retryOnline))
        assertFalse(settingsPresentationOf(retryOnline).showDemoCard)
        assertEquals(SidebarSyncStatus.REMOTE_CONNECTED, sidebarPresentationOf(retryOnline).syncStatus)
        assertFalse(retryOnline.showsRemoteOffline())

        val retryOffline = state(RemoteRepoStatus.CONNECTING, itemCount = 80, loadedFromCache = true)
        assertEquals(LibraryPresentation.REMOTE, libraryPresentationOf(retryOffline))
        assertEquals(SidebarSyncStatus.REMOTE_OFFLINE, sidebarPresentationOf(retryOffline).syncStatus)
        assertTrue(retryOffline.showsRemoteOffline())
    }

    @Test
    fun articleCoverOnlyShowsForNonBlankAsset() {
        assertFalse(shouldShowArticleCover(""))
        assertFalse(shouldShowArticleCover("   "))
        assertTrue(shouldShowArticleCover("assets/demo/cover.webp"))
        assertTrue(shouldShowArticleCover("remote-preview://abc123"))
    }

    @Test
    fun readingMinutesChipHiddenWhenZeroOrNegative() {
        assertFalse(shouldShowReadingMinutes(0))
        assertFalse(shouldShowReadingMinutes(-3))
        assertTrue(shouldShowReadingMinutes(1))
        assertTrue(shouldShowReadingMinutes(8))
    }
}
