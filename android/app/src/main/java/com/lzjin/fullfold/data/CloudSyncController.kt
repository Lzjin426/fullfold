package com.lzjin.fullfold.data

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * 云同步控制器契约：只暴露演示/只读同步所需的状态与动作，
 * 不涉及网络与协议细节，后续可替换为 M3 真实实现。
 */
interface CloudSyncController {
    val state: StateFlow<CloudSyncState>

    /** 连接新存储并开始首次同步（进度从 8 走到 29）。 */
    fun connect(provider: CloudProvider)

    /** 更新凭据成功后恢复已同步。 */
    fun completeCredentialUpdate(provider: CloudProvider)

    /** 「立即同步」：切到同步中并走完进度回已同步。 */
    fun syncNow()

    /** 「重新检查」：离线/空间已满/冲突回到已同步。 */
    fun recheck()

    /** 设置页「演示状态」切换。 */
    fun setDemoStatus(status: SyncStatus)

    /** 断开并清除连接信息。 */
    fun disconnect()

    fun startDeploy()
    fun pauseDeploy()
    fun resumeDeploy()
    fun retryDeploy()
    fun setDeploySimulateFailure(fail: Boolean)

    /** 离开向导页时取消协程并清空向导状态。 */
    fun exitDeploy()
}

/**
 * 纯本地演示实现：不发起任何网络请求、不保存真实密钥，
 * 进度与向导推进由协程延时模拟，可暂停/继续/重试。
 */
class DemoCloudSyncController(
    private val scope: CoroutineScope,
    private val itemDelayMs: Long = 350L,
    private val deployStepDelayMs: Long = 800L,
) : CloudSyncController {

    private val _state = MutableStateFlow(CloudSyncState())
    override val state: StateFlow<CloudSyncState> = _state.asStateFlow()

    private var syncJob: Job? = null
    private var deployJob: Job? = null

    override fun connect(provider: CloudProvider) {
        syncJob?.cancel()
        _state.update {
            it.copy(
                connection = ConnectionInfo(provider),
                status = SyncStatus.SYNCING,
                syncedCount = FIRST_SYNC_START_ITEMS,
                totalCount = TOTAL_SYNC_ITEMS,
            )
        }
        launchSync()
    }

    override fun completeCredentialUpdate(provider: CloudProvider) {
        syncJob?.cancel()
        _state.update {
            it.copy(
                connection = ConnectionInfo(provider),
                status = SyncStatus.SYNCED,
                syncedCount = TOTAL_SYNC_ITEMS,
            )
        }
    }

    override fun syncNow() {
        if (!_state.value.isConnected) return
        syncJob?.cancel()
        _state.update {
            it.copy(status = SyncStatus.SYNCING, syncedCount = FIRST_SYNC_START_ITEMS)
        }
        launchSync()
    }

    override fun recheck() {
        if (!_state.value.isConnected) return
        syncJob?.cancel()
        _state.update { it.copy(status = SyncStatus.SYNCED, syncedCount = TOTAL_SYNC_ITEMS) }
    }

    override fun setDemoStatus(status: SyncStatus) {
        if (!_state.value.isConnected) return
        if (status == SyncStatus.SYNCING) {
            syncNow()
            return
        }
        syncJob?.cancel()
        _state.update {
            it.copy(
                status = status,
                syncedCount = TOTAL_SYNC_ITEMS,
            )
        }
    }

    override fun disconnect() {
        syncJob?.cancel()
        deployJob?.cancel()
        _state.value = CloudSyncState()
    }

    private fun launchSync() {
        syncJob?.cancel()
        syncJob = scope.launch {
            var count = _state.value.syncedCount.coerceAtLeast(FIRST_SYNC_START_ITEMS)
            while (count < TOTAL_SYNC_ITEMS) {
                delay(itemDelayMs)
                count += 1
                if (count >= TOTAL_SYNC_ITEMS) {
                    _state.update {
                        it.copy(syncedCount = TOTAL_SYNC_ITEMS, status = SyncStatus.SYNCED)
                    }
                } else {
                    _state.update { it.copy(syncedCount = count) }
                }
            }
        }
    }

    override fun startDeploy() {
        deployJob?.cancel()
        _state.update {
            it.copy(deploy = DeployState(phase = DeployPhase.RUNNING, currentStep = 0))
        }
        launchDeploy()
    }

    override fun pauseDeploy() {
        if (_state.value.deploy.phase != DeployPhase.RUNNING) return
        deployJob?.cancel()
        _state.update { it.copy(deploy = it.deploy.copy(phase = DeployPhase.PAUSED)) }
    }

    override fun resumeDeploy() {
        if (_state.value.deploy.phase != DeployPhase.PAUSED) return
        _state.update { it.copy(deploy = it.deploy.copy(phase = DeployPhase.RUNNING)) }
        launchDeploy()
    }

    override fun retryDeploy() {
        if (_state.value.deploy.phase != DeployPhase.FAILED) return
        _state.update {
            it.copy(deploy = it.deploy.copy(phase = DeployPhase.RUNNING, failedStep = null))
        }
        launchDeploy()
    }

    override fun setDeploySimulateFailure(fail: Boolean) {
        _state.update {
            if (it.deploy.phase == DeployPhase.SUCCEEDED) it
            else it.copy(deploy = it.deploy.copy(simulateFailure = fail))
        }
    }

    override fun exitDeploy() {
        deployJob?.cancel()
        _state.update { it.copy(deploy = DeployState()) }
    }

    private fun launchDeploy() {
        deployJob?.cancel()
        deployJob = scope.launch {
            while (true) {
                val deploy = _state.value.deploy
                if (deploy.phase != DeployPhase.RUNNING) break
                val step = deploy.currentStep
                delay(deployStepDelayMs)
                val latest = _state.value.deploy
                if (latest.phase != DeployPhase.RUNNING) break
                // 暂停在失败步之后继续时，在当前步模拟失败，保证「模拟失败」始终可达。
                val failNow = latest.simulateFailure && step >= DEPLOY_STEP_FAIL_INDEX
                if (failNow) {
                    _state.update {
                        it.copy(
                            deploy = it.deploy.copy(
                                phase = DeployPhase.FAILED,
                                failedStep = step,
                                simulateFailure = false,
                            ),
                        )
                    }
                    break
                }
                if (step >= DeployStep.count - 1) {
                    _state.update {
                        it.copy(
                            deploy = it.deploy.copy(
                                phase = DeployPhase.SUCCEEDED,
                                currentStep = DeployStep.count - 1,
                                failedStep = null,
                                pairCode = DEMO_PAIR_CODE,
                            ),
                        )
                    }
                    break
                }
                _state.update {
                    it.copy(deploy = it.deploy.copy(currentStep = step + 1))
                }
            }
        }
    }
}
