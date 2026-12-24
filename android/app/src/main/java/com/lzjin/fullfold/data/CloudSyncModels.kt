package com.lzjin.fullfold.data

import com.lzjin.fullfold.R

/**
 * 云同步演示模型与纯函数契约（不联网、不接真实云端）。
 * 文案全部映射到 strings.xml；后续可替换为 M3 真实只读同步实现。
 */
const val TOTAL_SYNC_ITEMS: Int = 29
const val FIRST_SYNC_START_ITEMS: Int = 8
const val DEMO_PAIR_CODE: String = "qp_demo123"
const val DEPLOY_STEP_FAIL_INDEX: Int = 1

enum class CloudFieldKey {
    ENDPOINT,
    BUCKET,
    REGION,
    PREFIX,
    ACCESS_KEY,
    SECRET_KEY,
    WEBDAV_URL,
    SYNC_DIR,
    ACCOUNT,
    APP_PASSWORD,
    PAIR_CODE,
}

data class CloudField(
    val key: CloudFieldKey,
    val labelRes: Int,
    val exampleRes: Int,
    val password: Boolean = false,
    val optional: Boolean = false,
)

enum class CloudProvider(
    val nameRes: Int,
    val descriptionRes: Int,
    val introRes: Int,
    val connectLabelRes: Int,
    val maskedAddress: String,
    val fields: List<CloudField>,
    val addressKey: CloudFieldKey?,
) {
    S3(
        nameRes = R.string.provider_s3_name,
        descriptionRes = R.string.provider_s3_desc,
        introRes = R.string.form_intro_s3,
        connectLabelRes = R.string.form_save_and_sync,
        maskedAddress = "s3.••••.com / full•••• / clips",
        fields = listOf(
            CloudField(CloudFieldKey.ENDPOINT, R.string.field_endpoint, R.string.example_endpoint),
            CloudField(CloudFieldKey.BUCKET, R.string.field_bucket, R.string.example_bucket),
            CloudField(CloudFieldKey.REGION, R.string.field_region, R.string.example_region, optional = true),
            CloudField(CloudFieldKey.PREFIX, R.string.field_prefix, R.string.example_prefix, optional = true),
            CloudField(CloudFieldKey.ACCESS_KEY, R.string.field_access_key, R.string.example_access_key),
            CloudField(
                CloudFieldKey.SECRET_KEY,
                R.string.field_secret_key,
                R.string.example_secret_key,
                password = true,
            ),
        ),
        addressKey = CloudFieldKey.ENDPOINT,
    ),
    WEBDAV(
        nameRes = R.string.provider_webdav_name,
        descriptionRes = R.string.provider_webdav_desc,
        introRes = R.string.form_intro_webdav,
        connectLabelRes = R.string.form_save_and_sync,
        maskedAddress = "dav.••••.com / Full••••",
        fields = listOf(
            CloudField(CloudFieldKey.WEBDAV_URL, R.string.field_webdav_url, R.string.example_webdav_url),
            CloudField(CloudFieldKey.SYNC_DIR, R.string.field_sync_dir, R.string.example_sync_dir),
            CloudField(CloudFieldKey.ACCOUNT, R.string.field_account, R.string.example_account),
            CloudField(
                CloudFieldKey.APP_PASSWORD,
                R.string.field_app_password,
                R.string.example_app_password,
                password = true,
            ),
        ),
        addressKey = CloudFieldKey.WEBDAV_URL,
    ),
    CLOUDFLARE(
        nameRes = R.string.provider_cloudflare_name,
        descriptionRes = R.string.provider_cloudflare_desc,
        introRes = R.string.form_intro_cloudflare,
        connectLabelRes = R.string.form_pair_and_sync,
        maskedAddress = "sync.••••.com",
        fields = listOf(
            CloudField(
                CloudFieldKey.PAIR_CODE,
                R.string.field_pair_code,
                R.string.example_pair_code,
                password = true,
            ),
        ),
        addressKey = null,
    );

    fun emptyValues(): Map<CloudFieldKey, String> = fields.associate { it.key to "" }
}

/** 表单内「演示」结果切换（仅用于演示与验收）。 */
enum class CloudTestMode {
    SUCCESS,
    BAD_CREDENTIALS,
    UNREACHABLE,
}

sealed interface ConnectionTestResult {
    data class MissingFields(val keys: List<CloudFieldKey>) : ConnectionTestResult
    data object AddressUnreachable : ConnectionTestResult
    data class AuthFailed(val provider: CloudProvider) : ConnectionTestResult
    data object PairCodeExpired : ConnectionTestResult
    data object Success : ConnectionTestResult
}

/** 表单测试/保存校验纯函数。 */
object CloudFormValidator {
    fun test(
        provider: CloudProvider,
        values: Map<CloudFieldKey, String>,
        mode: CloudTestMode = CloudTestMode.SUCCESS,
    ): ConnectionTestResult {
        val missing = provider.fields.filter { field ->
            !field.optional && values[field.key].orEmpty().isBlank()
        }
        if (missing.isNotEmpty()) return ConnectionTestResult.MissingFields(missing.map { it.key })

        val addressKey = provider.addressKey
        if (addressKey != null) {
            val address = values[addressKey].orEmpty().trim()
            if (!address.startsWith("http://") && !address.startsWith("https://")) {
                return ConnectionTestResult.AddressUnreachable
            }
            if (mode == CloudTestMode.UNREACHABLE) return ConnectionTestResult.AddressUnreachable
        }
        if (mode == CloudTestMode.BAD_CREDENTIALS) {
            return if (provider == CloudProvider.CLOUDFLARE) {
                ConnectionTestResult.PairCodeExpired
            } else {
                ConnectionTestResult.AuthFailed(provider)
            }
        }
        return ConnectionTestResult.Success
    }
}

fun ConnectionTestResult.messageRes(): Int = when (this) {
    is ConnectionTestResult.MissingFields -> R.string.test_result_missing
    is ConnectionTestResult.AddressUnreachable -> R.string.test_result_unreachable
    is ConnectionTestResult.AuthFailed -> when (provider) {
        CloudProvider.S3 -> R.string.test_result_s3_auth
        CloudProvider.WEBDAV -> R.string.test_result_webdav_auth
        CloudProvider.CLOUDFLARE -> R.string.test_result_cf_expired
    }
    is ConnectionTestResult.PairCodeExpired -> R.string.test_result_cf_expired
    is ConnectionTestResult.Success -> R.string.test_result_success
}

/** 同步卡 6 态。 */
enum class SyncStatus(
    val titleRes: Int,
    val descRes: Int,
) {
    SYNCED(R.string.sync_status_synced, R.string.sync_desc_synced),
    SYNCING(R.string.sync_status_syncing, R.string.sync_desc_syncing),
    OFFLINE(R.string.sync_status_offline, R.string.sync_desc_offline),
    QUOTA_FULL(R.string.sync_status_quota_full, R.string.sync_desc_quota_full),
    CREDENTIAL_EXPIRED(R.string.sync_status_credential_expired, R.string.sync_desc_credential_expired),
    CONFLICT(R.string.sync_status_conflict, R.string.sync_desc_conflict);

    val actionRes: Int?
        get() = when (this) {
            SYNCED -> R.string.sync_action_sync_now
            SYNCING -> null
            OFFLINE, QUOTA_FULL, CONFLICT -> R.string.sync_action_recheck
            CREDENTIAL_EXPIRED -> R.string.sync_action_update_credentials
        }

    val isWarning: Boolean
        get() = this == QUOTA_FULL || this == CREDENTIAL_EXPIRED || this == CONFLICT
}

data class ConnectionInfo(
    val provider: CloudProvider,
    val maskedAddress: String = provider.maskedAddress,
)

/** Cloudflare 一键自部署向导步骤与状态机。 */
enum class DeployStep(val titleRes: Int) {
    BUCKET(R.string.deploy_step_1),
    WORKER(R.string.deploy_step_2),
    CREDENTIALS(R.string.deploy_step_3),
    PAIR_CODE(R.string.deploy_step_4);

    companion object {
        val all: List<DeployStep> = entries
        val count: Int = entries.size
    }
}

enum class DeployPhase { IDLE, RUNNING, PAUSED, FAILED, SUCCEEDED }

data class DeployState(
    val phase: DeployPhase = DeployPhase.IDLE,
    val currentStep: Int = 0,
    val failedStep: Int? = null,
    val pairCode: String? = null,
    val simulateFailure: Boolean = false,
) {
    /** 已打勾完成的步骤数。 */
    val completedSteps: Int
        get() = when (phase) {
            DeployPhase.SUCCEEDED -> DeployStep.count
            DeployPhase.FAILED -> failedStep ?: 0
            DeployPhase.RUNNING, DeployPhase.PAUSED -> currentStep
            DeployPhase.IDLE -> 0
        }

    /** 当前进行/失败的步骤（0..3）；成功时指向最后一步。 */
    val activeStep: Int
        get() = when (phase) {
            DeployPhase.IDLE -> -1
            DeployPhase.SUCCEEDED -> DeployStep.count - 1
            else -> currentStep.coerceIn(0, DeployStep.count - 1)
        }

    /** 进度文案使用的步骤序号（1..4）。 */
    val displayStep: Int
        get() = when (phase) {
            DeployPhase.IDLE -> 0
            DeployPhase.SUCCEEDED -> DeployStep.count
            DeployPhase.FAILED -> (failedStep ?: 0) + 1
            DeployPhase.RUNNING, DeployPhase.PAUSED -> currentStep + 1
        }

    val progressFraction: Float
        get() = when (phase) {
            DeployPhase.SUCCEEDED -> 1f
            DeployPhase.FAILED -> completedSteps.toFloat() / DeployStep.count
            else -> completedSteps.toFloat() / DeployStep.count
        }
}

data class CloudSyncState(
    val connection: ConnectionInfo? = null,
    val status: SyncStatus = SyncStatus.SYNCED,
    val syncedCount: Int = 0,
    val totalCount: Int = TOTAL_SYNC_ITEMS,
    val deploy: DeployState = DeployState(),
) {
    val isConnected: Boolean get() = connection != null

    val isFirstSyncComplete: Boolean
        get() = status == SyncStatus.SYNCED && syncedCount >= totalCount

    /** 首页横幅：仅已连接且同步中/离线时显示。 */
    val bannerKind: SyncBannerKind?
        get() = when {
            !isConnected -> null
            status == SyncStatus.SYNCING -> SyncBannerKind.SYNCING
            status == SyncStatus.OFFLINE -> SyncBannerKind.OFFLINE
            else -> null
        }
}

enum class SyncBannerKind { SYNCING, OFFLINE }
