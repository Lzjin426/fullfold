package com.lzjin.fullfold.data

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class CloudSyncControllerTest {

    private val itemDelay = 100L
    private val deployDelay = 100L

    private fun TestScope.newController() = DemoCloudSyncController(
        scope = backgroundScope,
        itemDelayMs = itemDelay,
        deployStepDelayMs = deployDelay,
    )

    private fun TestScope.finishSync() {
        advanceTimeBy(itemDelay * (TOTAL_SYNC_ITEMS - FIRST_SYNC_START_ITEMS) + 1)
        runCurrent()
    }

    private fun TestScope.finishDeploy() {
        advanceTimeBy(deployDelay * (DeployStep.count + 1) + 1)
        runCurrent()
    }

    @Test
    fun initialStateIsUnconnectedLocalDemo() = runTest {
        val controller = newController()
        val state = controller.state.value
        assertFalse(state.isConnected)
        assertNull(state.connection)
        assertEquals(TOTAL_SYNC_ITEMS, state.totalCount)
        assertEquals(0, state.syncedCount)
        assertEquals(DeployPhase.IDLE, state.deploy.phase)
        assertNull(state.bannerKind)
    }

    @Test
    fun connectRunsFirstSyncFromEightToTwentyNineThenSynced() = runTest {
        val controller = newController()
        controller.connect(CloudProvider.S3)

        val started = controller.state.value
        assertTrue(started.isConnected)
        assertEquals(CloudProvider.S3, started.connection?.provider)
        assertEquals(CloudProvider.S3.maskedAddress, started.connection?.maskedAddress)
        assertEquals(SyncStatus.SYNCING, started.status)
        assertEquals(FIRST_SYNC_START_ITEMS, started.syncedCount)
        assertEquals(SyncBannerKind.SYNCING, started.bannerKind)

        advanceTimeBy(itemDelay * 3 + 1)
        runCurrent()
        assertEquals(FIRST_SYNC_START_ITEMS + 3, controller.state.value.syncedCount)
        assertEquals(SyncStatus.SYNCING, controller.state.value.status)

        finishSync()
        val done = controller.state.value
        assertEquals(SyncStatus.SYNCED, done.status)
        assertEquals(TOTAL_SYNC_ITEMS, done.syncedCount)
        assertTrue(done.isFirstSyncComplete)
        assertNull(done.bannerKind)
    }

    @Test
    fun syncNowAndRecheckDriveStatusTransitions() = runTest {
        val controller = newController()
        controller.connect(CloudProvider.WEBDAV)
        finishSync()

        controller.syncNow()
        assertEquals(SyncStatus.SYNCING, controller.state.value.status)
        assertEquals(FIRST_SYNC_START_ITEMS, controller.state.value.syncedCount)
        finishSync()
        assertEquals(SyncStatus.SYNCED, controller.state.value.status)
        assertEquals(TOTAL_SYNC_ITEMS, controller.state.value.syncedCount)

        listOf(SyncStatus.OFFLINE, SyncStatus.QUOTA_FULL, SyncStatus.CONFLICT).forEach { status ->
            controller.setDemoStatus(status)
            assertEquals(status, controller.state.value.status)
            assertEquals(TOTAL_SYNC_ITEMS, controller.state.value.syncedCount)
            controller.recheck()
            assertEquals(SyncStatus.SYNCED, controller.state.value.status)
            assertNull(controller.state.value.bannerKind)
        }

        controller.setDemoStatus(SyncStatus.OFFLINE)
        assertEquals(SyncBannerKind.OFFLINE, controller.state.value.bannerKind)
    }

    @Test
    fun credentialUpdateReturnsToSyncedAndKeepsProvider() = runTest {
        val controller = newController()
        controller.connect(CloudProvider.CLOUDFLARE)
        finishSync()
        controller.setDemoStatus(SyncStatus.CREDENTIAL_EXPIRED)
        assertEquals(SyncStatus.CREDENTIAL_EXPIRED, controller.state.value.status)

        controller.completeCredentialUpdate(CloudProvider.CLOUDFLARE)
        val state = controller.state.value
        assertEquals(SyncStatus.SYNCED, state.status)
        assertEquals(CloudProvider.CLOUDFLARE, state.connection?.provider)
        assertEquals(TOTAL_SYNC_ITEMS, state.syncedCount)
    }

    @Test
    fun demoStatusSwitchCoversAllSixStatesAndCancelDoesNotResumeOldJob() = runTest {
        val controller = newController()
        controller.connect(CloudProvider.S3)
        assertEquals(SyncStatus.entries.size, 6)
        SyncStatus.entries.forEach { status ->
            controller.setDemoStatus(status)
            assertEquals(status, controller.state.value.status)
        }
        controller.setDemoStatus(SyncStatus.OFFLINE)
        finishSync()
        assertEquals(SyncStatus.OFFLINE, controller.state.value.status)
        assertFalse(controller.state.value.isFirstSyncComplete)
    }

    @Test
    fun disconnectClearsConnectionAndStopsPendingProgress() = runTest {
        val controller = newController()
        controller.connect(CloudProvider.S3)
        advanceTimeBy(itemDelay * 2 + 1)
        runCurrent()
        assertTrue(controller.state.value.syncedCount > FIRST_SYNC_START_ITEMS)

        controller.disconnect()
        val cleared = controller.state.value
        assertFalse(cleared.isConnected)
        assertNull(cleared.connection)
        assertEquals(0, cleared.syncedCount)
        assertEquals(SyncStatus.SYNCED, cleared.status)
        assertEquals(DeployPhase.IDLE, cleared.deploy.phase)

        finishSync()
        assertFalse(controller.state.value.isConnected)
        assertEquals(0, controller.state.value.syncedCount)
    }

    @Test
    fun deployWizardPauseResumeFailRetrySuccess() = runTest {
        val controller = newController()
        controller.startDeploy()
        assertEquals(DeployPhase.RUNNING, controller.state.value.deploy.phase)
        assertEquals(0, controller.state.value.deploy.currentStep)
        assertEquals(0, controller.state.value.deploy.completedSteps)

        // 第 1 步完成后推进到第 2 步。
        advanceTimeBy(deployDelay + 1)
        runCurrent()
        assertEquals(DeployPhase.RUNNING, controller.state.value.deploy.phase)
        assertEquals(1, controller.state.value.deploy.currentStep)
        assertEquals(1, controller.state.value.deploy.completedSteps)

        controller.pauseDeploy()
        assertEquals(DeployPhase.PAUSED, controller.state.value.deploy.phase)
        assertEquals(1, controller.state.value.deploy.currentStep)
        advanceTimeBy(deployDelay * 3)
        runCurrent()
        assertEquals(DeployPhase.PAUSED, controller.state.value.deploy.phase)
        assertEquals(1, controller.state.value.deploy.currentStep)
        assertNull(controller.state.value.deploy.pairCode)

        controller.setDeploySimulateFailure(true)
        controller.resumeDeploy()
        assertEquals(DeployPhase.RUNNING, controller.state.value.deploy.phase)
        advanceTimeBy(deployDelay + 1)
        runCurrent()

        val failed = controller.state.value.deploy
        assertEquals(DeployPhase.FAILED, failed.phase)
        assertEquals(DEPLOY_STEP_FAIL_INDEX, failed.failedStep)
        assertEquals(DEPLOY_STEP_FAIL_INDEX, failed.currentStep)
        assertEquals(1, failed.completedSteps)
        assertFalse(failed.simulateFailure)

        controller.retryDeploy()
        assertEquals(DeployPhase.RUNNING, controller.state.value.deploy.phase)
        assertNull(controller.state.value.deploy.failedStep)
        finishDeploy()

        val done = controller.state.value.deploy
        assertEquals(DeployPhase.SUCCEEDED, done.phase)
        assertEquals(DEMO_PAIR_CODE, done.pairCode)
        assertEquals(DeployStep.count, done.completedSteps)
        assertEquals(4, done.displayStep)
        assertEquals(1f, done.progressFraction)
        // 向导成功不自动写入连接，由「配对并同步」显式触发。
        assertFalse(controller.state.value.isConnected)
    }

    @Test
    fun deploySimulateFailureAfterFailStepStillFailsAndRetries() = runTest {
        val controller = newController()
        controller.startDeploy()
        // 推进到最后一步（4 / 4 步）后暂停，再切到「模拟失败」并继续。
        advanceTimeBy(deployDelay * 3 + 1)
        runCurrent()
        assertEquals(DeployStep.count - 1, controller.state.value.deploy.currentStep)

        controller.pauseDeploy()
        controller.setDeploySimulateFailure(true)
        controller.resumeDeploy()
        advanceTimeBy(deployDelay + 1)
        runCurrent()

        val failed = controller.state.value.deploy
        assertEquals(DeployPhase.FAILED, failed.phase)
        assertEquals(DeployStep.count - 1, failed.failedStep)
        assertEquals(DeployStep.count - 1, failed.currentStep)
        assertEquals(DeployStep.count - 1, failed.completedSteps)
        assertEquals(4, failed.displayStep)

        controller.retryDeploy()
        finishDeploy()
        val done = controller.state.value.deploy
        assertEquals(DeployPhase.SUCCEEDED, done.phase)
        assertEquals(DEMO_PAIR_CODE, done.pairCode)
        assertEquals(DeployStep.count, done.completedSteps)
    }

    @Test
    fun deploySuccessWithoutFailureAndExitResets() = runTest {
        val controller = newController()
        controller.startDeploy()
        finishDeploy()
        assertEquals(DeployPhase.SUCCEEDED, controller.state.value.deploy.phase)
        assertEquals(DEMO_PAIR_CODE, controller.state.value.deploy.pairCode)

        controller.exitDeploy()
        assertEquals(DeployPhase.IDLE, controller.state.value.deploy.phase)
        assertNull(controller.state.value.deploy.pairCode)
        assertEquals(0, controller.state.value.deploy.completedSteps)

        controller.startDeploy()
        advanceTimeBy(deployDelay + 1)
        runCurrent()
        controller.exitDeploy()
        finishDeploy()
        assertEquals(DeployPhase.IDLE, controller.state.value.deploy.phase)
        assertNotNull(controller.state.value)
    }
}
