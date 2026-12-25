package com.lzjin.fullfold.data.update

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

/** 系统安装器桥接（Android 实现见 [AndroidApkInstallLauncher]；单测用 fake）。 */
interface ApkInstallLauncher {
    fun canRequestPackageInstalls(): Boolean
    fun openInstallPermissionSettings(): Boolean
    fun launchInstaller(apkFile: File): Boolean
}

sealed interface CheckFailure {
    data object Network : CheckFailure
    data object Timeout : CheckFailure
    data class Http(val statusCode: Int) : CheckFailure
    data object InvalidManifest : CheckFailure
}

sealed interface DownloadFailure {
    data object Network : DownloadFailure
    data object Timeout : DownloadFailure
    data class Http(val statusCode: Int) : DownloadFailure
    data class TooLarge(val limitBytes: Long) : DownloadFailure
    data class SizeMismatch(val expected: Long, val actual: Long) : DownloadFailure
    data object IoError : DownloadFailure
}

enum class InstallFailure { NO_INSTALLER, PERMISSION_SETTINGS_UNAVAILABLE, LAUNCH_FAILED }

sealed interface UpdateDownloadPhase {
    data object Idle : UpdateDownloadPhase
    data class Downloading(val downloadedBytes: Long, val totalBytes: Long) : UpdateDownloadPhase
    data object Verifying : UpdateDownloadPhase
    data class Failed(val error: DownloadFailure) : UpdateDownloadPhase
}

sealed interface UpdateUiState {
    /** 未检查（初始态，不发任何请求）。 */
    data object Idle : UpdateUiState
    data object Checking : UpdateUiState
    data class UpToDate(val currentVersionName: String, val currentVersionCode: Int) : UpdateUiState
    data class Available(
        val manifest: UpdateManifest,
        val phase: UpdateDownloadPhase = UpdateDownloadPhase.Idle,
    ) : UpdateUiState
    data class MinSdkTooHigh(val manifest: UpdateManifest) : UpdateUiState
    data class AbiUnsupported(val manifest: UpdateManifest) : UpdateUiState
    data class CheckFailed(val error: CheckFailure) : UpdateUiState
    /** 下载完成但 SHA-256 与清单不符：文件已删除，绝不触发安装。 */
    data class VerifyFailed(val manifest: UpdateManifest) : UpdateUiState
    data class ReadyToInstall(
        val manifest: UpdateManifest,
        val file: File,
        val installerOpened: Boolean,
    ) : UpdateUiState
    data class InstallPermissionRequired(val manifest: UpdateManifest, val file: File) : UpdateUiState
    data class InstallFailed(
        val manifest: UpdateManifest,
        val file: File?,
        val error: InstallFailure,
    ) : UpdateUiState
}

/**
 * 应用内手动检查更新状态机：仅用户触发单次清单 GET / APK 下载 / 校验 / 系统安装器。
 * - 同一时刻至多一个在途任务；重复点击忽略；
 * - 不自动请求、不落盘缓存清单；离开页面/切后台取消在途任务并丢弃在途结果；
 * - 版本仅按 `versionCode` 比较；APK 写入 `cacheDir/update_apk/` 并在校验通过后才交给系统安装器。
 */
class UpdateManager(
    private val scope: CoroutineScope,
    private val fetcher: UpdateManifestFetcher,
    private val downloader: ApkDownloader,
    private val installer: ApkInstallLauncher,
    private val cacheDir: File,
    private val currentVersionCode: Int,
    private val currentVersionName: String,
    private val deviceSdk: Int,
    private val supportedAbis: List<String>,
    private val manifestUrl: String = UPDATE_MANIFEST_URL,
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
) {
    private val _state = MutableStateFlow<UpdateUiState>(UpdateUiState.Idle)
    val state: StateFlow<UpdateUiState> = _state.asStateFlow()

    private var activeJob: Job? = null
    private var generation: Long = 0L

    private val updateDir: File
        get() = File(cacheDir, UPDATE_CACHE_DIR_NAME)

    /** 点击「检查更新」：单次 GET 清单并评估；检查中或下载/校验中重复点击忽略。 */
    fun checkForUpdates() {
        val snapshot = _state.value
        if (snapshot is UpdateUiState.Checking) return
        if (snapshot is UpdateUiState.Available && snapshot.phase.isInFlight()) return
        val gen = invalidate()
        _state.value = UpdateUiState.Checking
        activeJob = scope.launch {
            try {
                val next = when (val fetched = fetcher.fetch(manifestUrl)) {
                    is ManifestFetchResult.Ok -> evaluateManifestBody(fetched.body)
                    is ManifestFetchResult.HttpError -> UpdateUiState.CheckFailed(CheckFailure.Http(fetched.statusCode))
                    ManifestFetchResult.Timeout -> UpdateUiState.CheckFailed(CheckFailure.Timeout)
                    ManifestFetchResult.TooLarge -> UpdateUiState.CheckFailed(CheckFailure.InvalidManifest)
                    ManifestFetchResult.NetworkError -> UpdateUiState.CheckFailed(CheckFailure.Network)
                }
                if (gen == generation) _state.value = next
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (gen == generation) _state.value = UpdateUiState.CheckFailed(CheckFailure.Network)
            } finally {
                if (gen == generation) activeJob = null
            }
        }
    }

    private fun evaluateManifestBody(body: String): UpdateUiState {
        if (body.toByteArray(Charsets.UTF_8).size > UPDATE_MANIFEST_MAX_BYTES) {
            return UpdateUiState.CheckFailed(CheckFailure.InvalidManifest)
        }
        val manifest = when (val parsed = parseUpdateManifest(body)) {
            is ManifestParseResult.Invalid -> return UpdateUiState.CheckFailed(CheckFailure.InvalidManifest)
            is ManifestParseResult.Valid -> parsed.manifest
        }
        return when (val decision = evaluateUpdate(manifest, currentVersionCode, deviceSdk, supportedAbis)) {
            UpdateDecision.UpToDate -> UpdateUiState.UpToDate(currentVersionName, currentVersionCode)
            is UpdateDecision.Available -> UpdateUiState.Available(decision.manifest)
            is UpdateDecision.MinSdkTooHigh -> UpdateUiState.MinSdkTooHigh(decision.manifest)
            is UpdateDecision.AbiUnsupported -> UpdateUiState.AbiUnsupported(decision.manifest)
        }
    }

    /**
     * 点击「下载并安装」/「重试下载」：流式下载到应用私有缓存子目录 → 校验大小与 SHA-256 →
     * 通过后自动进入系统安装器流程（先检查「安装未知应用」权限）。
     */
    fun downloadUpdate() {
        val (manifest, phase) = when (val snapshot = _state.value) {
            is UpdateUiState.Available -> snapshot.manifest to snapshot.phase
            is UpdateUiState.VerifyFailed -> snapshot.manifest to UpdateDownloadPhase.Idle
            else -> return
        }
        if (phase.isInFlight()) return
        if (manifest.sizeBytes <= 0 || manifest.sizeBytes > UPDATE_APK_MAX_BYTES) {
            _state.value = UpdateUiState.Available(manifest, UpdateDownloadPhase.Failed(DownloadFailure.TooLarge(UPDATE_APK_MAX_BYTES)))
            return
        }
        val gen = invalidate()
        _state.value = UpdateUiState.Available(manifest, UpdateDownloadPhase.Downloading(0L, manifest.sizeBytes))
        activeJob = scope.launch {
            val dir = updateDir
            val part = File(dir, "update-${manifest.versionCode}-$gen.part")
            val target = File(dir, "fullfold-android-${manifest.versionCode}.apk")
            try {
                withContext(ioDispatcher) {
                    dir.mkdirs()
                    // 仅清理本应用更新缓存子目录的旧文件，不触碰 cacheDir 其它内容。
                    dir.listFiles()?.forEach { stale -> runCatching { stale.delete() } }
                }
                val result = downloader.download(
                    url = manifest.apkUrl,
                    destination = part,
                    expectedBytes = manifest.sizeBytes,
                    maxBytes = UPDATE_APK_MAX_BYTES,
                ) { downloaded, total ->
                    if (gen == generation) {
                        val safeDownloaded = downloaded.coerceAtLeast(0L)
                        val totalBytes = if (total > 0) total else manifest.sizeBytes
                        _state.value = UpdateUiState.Available(
                            manifest,
                            UpdateDownloadPhase.Downloading(safeDownloaded, totalBytes),
                        )
                    }
                }
                if (gen != generation) {
                    deleteQuietly(part)
                    return@launch
                }
                val failure = when (result) {
                    is ApkDownloadResult.Success -> null
                    is ApkDownloadResult.HttpError -> DownloadFailure.Http(result.statusCode)
                    ApkDownloadResult.Timeout -> DownloadFailure.Timeout
                    ApkDownloadResult.NetworkError -> DownloadFailure.Network
                    is ApkDownloadResult.TooLarge -> DownloadFailure.TooLarge(result.limitBytes)
                    is ApkDownloadResult.SizeMismatch -> DownloadFailure.SizeMismatch(result.expected, result.actual)
                    ApkDownloadResult.IoError -> DownloadFailure.IoError
                }
                if (failure != null) {
                    deleteQuietly(part)
                    failDownload(gen, manifest, failure)
                    return@launch
                }
                if (gen != generation) {
                    deleteQuietly(part)
                    return@launch
                }
                _state.value = UpdateUiState.Available(manifest, UpdateDownloadPhase.Verifying)
                val actualSize = withContext(ioDispatcher) { if (part.isFile) part.length() else -1L }
                if (actualSize != manifest.sizeBytes) {
                    deleteQuietly(part)
                    failDownload(gen, manifest, DownloadFailure.SizeMismatch(manifest.sizeBytes, actualSize.coerceAtLeast(0L)))
                    return@launch
                }
                val digest = withContext(ioDispatcher) { if (part.isFile) sha256File(part) else "" }
                if (gen != generation) {
                    deleteQuietly(part)
                    return@launch
                }
                if (digest != manifest.sha256) {
                    deleteQuietly(part)
                    deleteQuietly(target)
                    _state.value = UpdateUiState.VerifyFailed(manifest)
                    return@launch
                }
                val installed = withContext(ioDispatcher) {
                    if (target.exists()) target.delete()
                    part.renameTo(target)
                }
                if (!installed || !target.isFile) {
                    deleteQuietly(part)
                    deleteQuietly(target)
                    failDownload(gen, manifest, DownloadFailure.IoError)
                    return@launch
                }
                if (gen != generation) {
                    deleteQuietly(target)
                    return@launch
                }
                _state.value = UpdateUiState.ReadyToInstall(manifest, target, installerOpened = false)
                launchInstaller(gen, manifest, target)
            } catch (e: CancellationException) {
                deleteQuietly(part)
                throw e
            } catch (e: Exception) {
                deleteQuietly(part)
                failDownload(gen, manifest, DownloadFailure.IoError)
            } finally {
                if (gen == generation) activeJob = null
            }
        }
    }

    private fun failDownload(gen: Long, manifest: UpdateManifest, error: DownloadFailure) {
        if (gen == generation) {
            _state.value = UpdateUiState.Available(manifest, UpdateDownloadPhase.Failed(error))
        }
    }

    /** 取消下载/校验或关闭结果：回到「发现新版本」未下载态；在途任务取消并清理临时文件。 */
    fun cancelDownload() {
        when (val snapshot = _state.value) {
            is UpdateUiState.Available -> if (snapshot.phase.isInFlight() || snapshot.phase is UpdateDownloadPhase.Failed) {
                invalidate()
                _state.value = UpdateUiState.Available(snapshot.manifest, UpdateDownloadPhase.Idle)
            }
            is UpdateUiState.VerifyFailed -> {
                invalidate()
                _state.value = UpdateUiState.Available(snapshot.manifest, UpdateDownloadPhase.Idle)
            }
            else -> Unit
        }
    }

    /** 点击「下载并安装」/「重试安装」：校验完成态下检查权限并拉起系统安装器。 */
    fun requestInstall() {
        when (val snapshot = _state.value) {
            is UpdateUiState.ReadyToInstall -> {
                if (snapshot.file.isFile) {
                    launchInstaller(generation, snapshot.manifest, snapshot.file)
                } else {
                    _state.value = UpdateUiState.InstallFailed(snapshot.manifest, snapshot.file, InstallFailure.LAUNCH_FAILED)
                }
            }
            is UpdateUiState.InstallPermissionRequired -> launchInstaller(generation, snapshot.manifest, snapshot.file)
            is UpdateUiState.InstallFailed -> {
                val file = snapshot.file
                if (file != null && file.isFile) {
                    launchInstaller(generation, snapshot.manifest, file)
                } else {
                    _state.value = snapshot.copy(error = InstallFailure.LAUNCH_FAILED)
                }
            }
            else -> Unit
        }
    }

    /** 打开系统「安装未知应用」授权页；打不开则给出可重试错误态。 */
    fun openInstallPermissionSettings() {
        val snapshot = _state.value as? UpdateUiState.InstallPermissionRequired ?: return
        val opened = try {
            installer.openInstallPermissionSettings()
        } catch (e: Exception) {
            false
        }
        if (!opened) {
            _state.value = UpdateUiState.InstallFailed(
                snapshot.manifest,
                snapshot.file,
                InstallFailure.PERMISSION_SETTINGS_UNAVAILABLE,
            )
        }
    }

    /** 回前台（如从授权页返回）：仍待授权且已允许时自动继续拉起系统安装器。 */
    fun onAppResumed() {
        val snapshot = _state.value as? UpdateUiState.InstallPermissionRequired ?: return
        if (installer.canRequestPackageInstalls()) {
            launchInstaller(generation, snapshot.manifest, snapshot.file)
        }
    }

    /** 离开设置页/切后台：取消在途检查或下载并丢弃在途结果；已完成的下载与安装态保留。 */
    fun onPageLeft() {
        when (val snapshot = _state.value) {
            UpdateUiState.Checking -> {
                invalidate()
                _state.value = UpdateUiState.Idle
            }
            is UpdateUiState.Available -> if (snapshot.phase.isInFlight()) {
                invalidate()
                _state.value = UpdateUiState.Available(snapshot.manifest, UpdateDownloadPhase.Idle)
            }
            else -> Unit
        }
    }

    /** ViewModel 销毁时取消一切在途任务（不发新请求）。 */
    fun cancel() {
        invalidate()
        _state.value = UpdateUiState.Idle
    }

    private fun launchInstaller(gen: Long, manifest: UpdateManifest, file: File) {
        if (gen != generation) return
        val permitted = try {
            installer.canRequestPackageInstalls()
        } catch (e: Exception) {
            false
        }
        if (!permitted) {
            _state.value = UpdateUiState.InstallPermissionRequired(manifest, file)
            return
        }
        val launched = try {
            installer.launchInstaller(file)
        } catch (e: Exception) {
            false
        }
        if (gen != generation) return
        _state.value = if (launched) {
            UpdateUiState.ReadyToInstall(manifest, file, installerOpened = true)
        } else {
            UpdateUiState.InstallFailed(manifest, file, InstallFailure.NO_INSTALLER)
        }
    }

    private fun invalidate(): Long {
        generation += 1
        activeJob?.cancel()
        activeJob = null
        return generation
    }

    private fun UpdateDownloadPhase.isInFlight(): Boolean =
        this is UpdateDownloadPhase.Downloading || this is UpdateDownloadPhase.Verifying

    private fun deleteQuietly(file: File) {
        runCatching { if (file.exists()) file.delete() }
    }
}
