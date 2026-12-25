package com.lzjin.fullfold.data.update

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

@OptIn(ExperimentalCoroutinesApi::class)
class UpdateManagerTest {

    @get:Rule
    val tempFolder = TemporaryFolder()

    private val apkBytes = ByteArray(2048) { (it % 251).toByte() }
    private val apkSha: String by lazy { sha256FileBytes(apkBytes) }

    private fun sha256FileBytes(bytes: ByteArray): String {
        val file = tempFolder.newFile("sha-${System.nanoTime()}.bin")
        file.writeBytes(bytes)
        return sha256File(file)
    }

    private fun manifestJson(
        versionName: String = "0.0.2",
        versionCode: Int = 2,
        minSdk: Int = 29,
        abi: String = "arm64-v8a",
        apkUrl: String = "https://fullfold.xyz/android/fullfold-android-0.0.2.apk",
        sha256: String = apkSha,
        sizeBytes: Long = apkBytes.size.toLong(),
        notes: String = "更新说明",
    ): String = "{" +
        "\"schema\":1,\"channel\":\"android\",\"versionName\":\"$versionName\",\"versionCode\":$versionCode," +
        "\"minSdk\":$minSdk,\"abi\":\"$abi\",\"apkUrl\":\"$apkUrl\",\"sha256\":\"$sha256\"," +
        "\"sizeBytes\":$sizeBytes,\"publishedAt\":\"2026-12-30T00:00:00Z\",\"notes\":\"$notes\"}"

    private class FakeFetcher : UpdateManifestFetcher {
        var calls = 0
        var handler: suspend (String) -> ManifestFetchResult = { ManifestFetchResult.NetworkError }
        override suspend fun fetch(url: String): ManifestFetchResult {
            calls++
            return handler(url)
        }
    }

    private class FakeDownloader : ApkDownloader {
        var calls = 0
        var handler: suspend (File, (Long, Long) -> Unit) -> ApkDownloadResult = { _, _ -> ApkDownloadResult.NetworkError }
        override suspend fun download(
            url: String,
            destination: File,
            expectedBytes: Long,
            maxBytes: Long,
            onProgress: (Long, Long) -> Unit,
        ): ApkDownloadResult {
            calls++
            return handler(destination, onProgress)
        }
    }

    private class FakeInstaller : ApkInstallLauncher {
        var canInstall = true
        var openSettingsResult = true
        var launchResult = true
        var settingsCalls = 0
        var launchCalls = 0
        var lastLaunched: File? = null
        override fun canRequestPackageInstalls(): Boolean = canInstall
        override fun openInstallPermissionSettings(): Boolean {
            settingsCalls++
            return openSettingsResult
        }
        override fun launchInstaller(apkFile: File): Boolean {
            launchCalls++
            lastLaunched = apkFile
            return launchResult
        }
    }

    private class Harness(
        val manager: UpdateManager,
        val fetcher: FakeFetcher,
        val downloader: FakeDownloader,
        val installer: FakeInstaller,
        val cacheDir: File,
    ) {
        val updateDir: File get() = File(cacheDir, UPDATE_CACHE_DIR_NAME)
        fun updateFiles(): List<String> =
            updateDir.listFiles()?.map { it.name }?.sorted().orEmpty()
    }

    private fun TestScope.newHarness(installer: FakeInstaller = FakeInstaller()): Harness {
        val cacheDir = tempFolder.newFolder("cache-${System.nanoTime()}")
        val fetcher = FakeFetcher()
        val downloader = FakeDownloader()
        val manager = UpdateManager(
            scope = this,
            fetcher = fetcher,
            downloader = downloader,
            installer = installer,
            cacheDir = cacheDir,
            currentVersionCode = 1,
            currentVersionName = "0.0.1",
            deviceSdk = 35,
            supportedAbis = listOf("arm64-v8a"),
            ioDispatcher = StandardTestDispatcher(testScheduler),
        )
        return Harness(manager, fetcher, downloader, installer, cacheDir)
    }

    private fun FakeDownloader.succeedWith(bytes: ByteArray = apkBytes) {
        handler = { dest, onProgress ->
            dest.writeBytes(bytes)
            onProgress(bytes.size.toLong(), bytes.size.toLong())
            ApkDownloadResult.Success(bytes.size.toLong())
        }
    }

    // ---------- 检查更新 ----------

    @Test
    fun initialStateIsIdleAndMakesNoRequests() = runTest {
        val h = newHarness()
        runCurrent()
        assertEquals(UpdateUiState.Idle, h.manager.state.value)
        assertEquals(0, h.fetcher.calls)
        assertEquals(0, h.downloader.calls)
        assertEquals(0, h.installer.launchCalls)
    }

    @Test
    fun sameOrLowerVersionCodeIsUpToDate() = runTest {
        val h = newHarness()
        h.fetcher.handler = { ManifestFetchResult.Ok(manifestJson(versionCode = 1, versionName = "9.9.9")) }
        h.manager.checkForUpdates()
        advanceUntilIdle()
        assertEquals(UpdateUiState.UpToDate("0.0.1", 1), h.manager.state.value)
        assertEquals(1, h.fetcher.calls)
    }

    @Test
    fun higherVersionCodeYieldsAvailable() = runTest {
        val h = newHarness()
        h.fetcher.handler = { ManifestFetchResult.Ok(manifestJson()) }
        h.manager.checkForUpdates()
        assertEquals(UpdateUiState.Checking, h.manager.state.value)
        advanceUntilIdle()
        val state = h.manager.state.value as UpdateUiState.Available
        assertEquals(2, state.manifest.versionCode)
        assertEquals("0.0.2", state.manifest.versionName)
        assertEquals(UpdateDownloadPhase.Idle, state.phase)
        assertEquals(1, h.fetcher.calls)
    }

    @Test
    fun invalidManifestAndHttpErrorsMapToErrorStates() = runTest {
        val h = newHarness()
        h.fetcher.handler = { ManifestFetchResult.Ok(manifestJson(apkUrl = "http://fullfold.xyz/a.apk")) }
        h.manager.checkForUpdates()
        advanceUntilIdle()
        assertEquals(UpdateUiState.CheckFailed(CheckFailure.InvalidManifest), h.manager.state.value)

        h.fetcher.handler = { ManifestFetchResult.Ok("{broken") }
        h.manager.checkForUpdates()
        advanceUntilIdle()
        assertEquals(UpdateUiState.CheckFailed(CheckFailure.InvalidManifest), h.manager.state.value)

        h.fetcher.handler = { ManifestFetchResult.Timeout }
        h.manager.checkForUpdates()
        advanceUntilIdle()
        assertEquals(UpdateUiState.CheckFailed(CheckFailure.Timeout), h.manager.state.value)

        h.fetcher.handler = { ManifestFetchResult.HttpError(503) }
        h.manager.checkForUpdates()
        advanceUntilIdle()
        assertEquals(UpdateUiState.CheckFailed(CheckFailure.Http(503)), h.manager.state.value)

        h.fetcher.handler = { ManifestFetchResult.NetworkError }
        h.manager.checkForUpdates()
        advanceUntilIdle()
        assertEquals(UpdateUiState.CheckFailed(CheckFailure.Network), h.manager.state.value)
    }

    @Test
    fun minSdkTooHighAndAbiUnsupportedStates() = runTest {
        val h = newHarness()
        h.fetcher.handler = { ManifestFetchResult.Ok(manifestJson(minSdk = 99)) }
        h.manager.checkForUpdates()
        advanceUntilIdle()
        assertTrue(h.manager.state.value is UpdateUiState.MinSdkTooHigh)

        h.fetcher.handler = { ManifestFetchResult.Ok(manifestJson(abi = "x86_64")) }
        h.manager.checkForUpdates()
        advanceUntilIdle()
        assertTrue(h.manager.state.value is UpdateUiState.AbiUnsupported)
    }

    @Test
    fun repeatedCheckClicksAreIgnoredWhileChecking() = runTest {
        val h = newHarness()
        val gate = CompletableDeferred<ManifestFetchResult>()
        h.fetcher.handler = { gate.await() }
        h.manager.checkForUpdates()
        runCurrent()
        assertEquals(UpdateUiState.Checking, h.manager.state.value)
        h.manager.checkForUpdates()
        h.manager.checkForUpdates()
        runCurrent()
        assertEquals(1, h.fetcher.calls)
        gate.complete(ManifestFetchResult.Ok(manifestJson()))
        advanceUntilIdle()
        assertTrue(h.manager.state.value is UpdateUiState.Available)
    }

    @Test
    fun leavingPageCancelsInFlightCheckAndDropsResult() = runTest {
        val h = newHarness()
        val gate = CompletableDeferred<ManifestFetchResult>()
        h.fetcher.handler = { gate.await() }
        h.manager.checkForUpdates()
        runCurrent()
        assertEquals(UpdateUiState.Checking, h.manager.state.value)
        h.manager.onPageLeft()
        assertEquals(UpdateUiState.Idle, h.manager.state.value)
        gate.complete(ManifestFetchResult.Ok(manifestJson()))
        advanceUntilIdle()
        assertEquals(UpdateUiState.Idle, h.manager.state.value)
    }

    // ---------- 下载、校验与安装 ----------

    private fun TestScope.availableHarness(json: String = manifestJson()): Harness {
        val h = newHarness()
        h.fetcher.handler = { ManifestFetchResult.Ok(json) }
        h.manager.checkForUpdates()
        advanceUntilIdle()
        assertTrue(h.manager.state.value is UpdateUiState.Available)
        return h
    }

    @Test
    fun downloadVerifiesShaAndLaunchesInstallerThroughCacheSubdir() = runTest {
        val h = availableHarness()
        val keep = File(h.cacheDir, "keep-other-cache.txt").apply { writeText("keep") }
        h.downloader.succeedWith()
        h.manager.downloadUpdate()
        advanceUntilIdle()
        val state = h.manager.state.value as UpdateUiState.ReadyToInstall
        assertTrue(state.installerOpened)
        assertEquals(listOf("fullfold-android-2.apk"), h.updateFiles())
        assertEquals(apkBytes.size.toLong(), state.file.length())
        assertEquals(apkSha, sha256File(state.file))
        assertEquals(1, h.installer.launchCalls)
        assertEquals(state.file, h.installer.lastLaunched)
        assertEquals("keep", keep.readText())
    }

    @Test
    fun shaMismatchDeletesFileAndNeverInstalls() = runTest {
        val wrongBytes = apkBytes.copyOf().also { it[0] = (it[0] + 1).toByte() }
        val h = availableHarness()
        h.downloader.succeedWith(wrongBytes)
        h.manager.downloadUpdate()
        advanceUntilIdle()
        assertTrue(h.manager.state.value is UpdateUiState.VerifyFailed)
        assertTrue(h.updateFiles().isEmpty())
        assertEquals(0, h.installer.launchCalls)
    }

    @Test
    fun downloadFailureStatesAndRetry() = runTest {
        val h = availableHarness()

        h.downloader.handler = { _, _ -> ApkDownloadResult.NetworkError }
        h.manager.downloadUpdate()
        advanceUntilIdle()
        val failed = h.manager.state.value as UpdateUiState.Available
        assertEquals(UpdateDownloadPhase.Failed(DownloadFailure.Network), failed.phase)
        assertTrue(h.updateFiles().isEmpty())

        h.downloader.handler = { dest, _ ->
            dest.writeBytes(apkBytes.copyOf(10))
            ApkDownloadResult.NetworkError
        }
        h.manager.downloadUpdate()
        advanceUntilIdle()
        val interrupted = h.manager.state.value as UpdateUiState.Available
        assertEquals(UpdateDownloadPhase.Failed(DownloadFailure.Network), interrupted.phase)
        assertTrue("partial file must be deleted", h.updateFiles().isEmpty())

        h.downloader.handler = { _, _ -> ApkDownloadResult.Timeout }
        h.manager.downloadUpdate()
        advanceUntilIdle()
        assertEquals(
            UpdateDownloadPhase.Failed(DownloadFailure.Timeout),
            (h.manager.state.value as UpdateUiState.Available).phase,
        )

        h.downloader.handler = { _, _ -> ApkDownloadResult.HttpError(404) }
        h.manager.downloadUpdate()
        advanceUntilIdle()
        assertEquals(
            UpdateDownloadPhase.Failed(DownloadFailure.Http(404)),
            (h.manager.state.value as UpdateUiState.Available).phase,
        )

        h.downloader.handler = { _, _ -> ApkDownloadResult.TooLarge(UPDATE_APK_MAX_BYTES) }
        h.manager.downloadUpdate()
        advanceUntilIdle()
        assertTrue(
            (h.manager.state.value as UpdateUiState.Available).phase
                is UpdateDownloadPhase.Failed,
        )

        h.downloader.handler = { dest, _ ->
            dest.writeBytes(apkBytes.copyOf(apkBytes.size - 5))
            ApkDownloadResult.SizeMismatch(apkBytes.size.toLong(), apkBytes.size - 5L)
        }
        h.manager.downloadUpdate()
        advanceUntilIdle()
        assertEquals(
            UpdateDownloadPhase.Failed(DownloadFailure.SizeMismatch(apkBytes.size.toLong(), apkBytes.size - 5L)),
            (h.manager.state.value as UpdateUiState.Available).phase,
        )

        // 失败后可重试成功。
        h.downloader.succeedWith()
        h.manager.downloadUpdate()
        advanceUntilIdle()
        assertTrue(h.manager.state.value is UpdateUiState.ReadyToInstall)
        assertEquals(1, h.fetcher.calls) // 下载重试不再请求清单
    }

    @Test
    fun progressIsReportedAndCancelRemovesPartialFile() = runTest {
        val h = availableHarness()
        val gate = CompletableDeferred<Unit>()
        h.downloader.handler = { dest, onProgress ->
            dest.writeBytes(apkBytes.copyOfRange(0, 512))
            onProgress(512L, apkBytes.size.toLong())
            gate.await()
            ApkDownloadResult.NetworkError
        }
        h.manager.downloadUpdate()
        runCurrent()
        val downloading = (h.manager.state.value as UpdateUiState.Available).phase as UpdateDownloadPhase.Downloading
        assertEquals(512L, downloading.downloadedBytes)
        assertEquals(apkBytes.size.toLong(), downloading.totalBytes)

        // 重复点击下载/检查在下载中被忽略。
        h.manager.downloadUpdate()
        h.manager.checkForUpdates()
        assertEquals(1, h.downloader.calls)
        assertEquals(1, h.fetcher.calls)

        h.manager.cancelDownload()
        assertEquals(UpdateUiState.Available(parseUpdateManifest(manifestJson()).validManifest(), UpdateDownloadPhase.Idle), h.manager.state.value)
        advanceUntilIdle()
        assertTrue(h.updateFiles().isEmpty())
        assertEquals(0, h.installer.launchCalls)
    }

    @Test
    fun leavingPageDuringDownloadCancelsAndKeepsOtherCache() = runTest {
        val h = availableHarness()
        val keep = File(h.cacheDir, "other-cache.bin").apply { writeText("keep") }
        val gate = CompletableDeferred<Unit>()
        h.downloader.handler = { dest, onProgress ->
            dest.writeBytes(apkBytes.copyOfRange(0, 256))
            onProgress(256L, apkBytes.size.toLong())
            gate.await()
            ApkDownloadResult.NetworkError
        }
        h.manager.downloadUpdate()
        runCurrent()
        h.manager.onPageLeft()
        advanceUntilIdle()
        val state = h.manager.state.value as UpdateUiState.Available
        assertEquals(UpdateDownloadPhase.Idle, state.phase)
        assertTrue(h.updateFiles().isEmpty())
        assertEquals("keep", keep.readText())
    }

    @Test
    fun missingInstallPermissionOpensSettingsAndAutoContinuesOnResume() = runTest {
        val installer = FakeInstaller().apply { canInstall = false }
        val h = newHarness(installer)
        h.fetcher.handler = { ManifestFetchResult.Ok(manifestJson()) }
        h.manager.checkForUpdates()
        advanceUntilIdle()
        h.downloader.succeedWith()
        h.manager.downloadUpdate()
        advanceUntilIdle()
        assertTrue(h.manager.state.value is UpdateUiState.InstallPermissionRequired)
        assertEquals(0, installer.launchCalls)

        h.manager.openInstallPermissionSettings()
        assertEquals(1, installer.settingsCalls)
        assertTrue(h.manager.state.value is UpdateUiState.InstallPermissionRequired)

        // 未授权返回：保持等待态，不重复拉起安装器。
        h.manager.onAppResumed()
        assertEquals(0, installer.launchCalls)
        assertTrue(h.manager.state.value is UpdateUiState.InstallPermissionRequired)

        // 授权后返回：自动继续拉起安装器。
        installer.canInstall = true
        h.manager.onAppResumed()
        val ready = h.manager.state.value as UpdateUiState.ReadyToInstall
        assertTrue(ready.installerOpened)
        assertEquals(1, installer.launchCalls)
    }

    @Test
    fun permissionSettingsUnavailableIsReported() = runTest {
        val installer = FakeInstaller().apply {
            canInstall = false
            openSettingsResult = false
        }
        val h = newHarness(installer)
        h.fetcher.handler = { ManifestFetchResult.Ok(manifestJson()) }
        h.manager.checkForUpdates()
        advanceUntilIdle()
        h.downloader.succeedWith()
        h.manager.downloadUpdate()
        advanceUntilIdle()
        h.manager.openInstallPermissionSettings()
        val failed = h.manager.state.value as UpdateUiState.InstallFailed
        assertEquals(InstallFailure.PERMISSION_SETTINGS_UNAVAILABLE, failed.error)
        assertNotNull(failed.file)
    }

    @Test
    fun noInstallerFailureCanBeRetriedAndUserCancelKeepsInstalledReady() = runTest {
        val installer = FakeInstaller().apply { launchResult = false }
        val h = newHarness(installer)
        h.fetcher.handler = { ManifestFetchResult.Ok(manifestJson()) }
        h.manager.checkForUpdates()
        advanceUntilIdle()
        h.downloader.succeedWith()
        h.manager.downloadUpdate()
        advanceUntilIdle()
        val failed = h.manager.state.value as UpdateUiState.InstallFailed
        assertEquals(InstallFailure.NO_INSTALLER, failed.error)
        assertEquals(1, installer.launchCalls)

        installer.launchResult = true
        h.manager.requestInstall()
        val ready = h.manager.state.value as UpdateUiState.ReadyToInstall
        assertTrue(ready.installerOpened)
        assertEquals(2, installer.launchCalls)

        // 用户在系统安装器中取消：可再次请求安装，不崩溃、不丢失已校验文件。
        h.manager.requestInstall()
        assertEquals(3, installer.launchCalls)
        assertTrue(ready.file.isFile)
    }

    private fun ManifestParseResult.validManifest(): UpdateManifest =
        (this as ManifestParseResult.Valid).manifest
}
