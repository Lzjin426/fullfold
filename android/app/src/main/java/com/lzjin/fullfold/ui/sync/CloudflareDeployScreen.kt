package com.lzjin.fullfold.ui.sync

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.composables.icons.lucide.Check
import com.composables.icons.lucide.Circle
import com.composables.icons.lucide.LoaderCircle
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Pause
import com.composables.icons.lucide.RotateCcw
import com.composables.icons.lucide.TriangleAlert
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.CloudSyncState
import com.lzjin.fullfold.data.DeployPhase
import com.lzjin.fullfold.data.DeployState
import com.lzjin.fullfold.data.DeployStep
import com.lzjin.fullfold.ui.components.FfButton
import com.lzjin.fullfold.ui.components.FfButtonStyle
import com.lzjin.fullfold.ui.components.FfCard
import com.lzjin.fullfold.ui.components.FfHorizontalDivider
import com.lzjin.fullfold.ui.theme.FullfoldTheme

/** Cloudflare 一键自部署向导：4 步确定性模拟，支持暂停/继续/失败/重试/成功配对。 */
@Composable
fun CloudflareDeployScreen(
    syncState: CloudSyncState,
    onBack: () -> Unit,
    onStart: () -> Unit,
    onPause: () -> Unit,
    onResume: () -> Unit,
    onRetry: () -> Unit,
    onSetSimulateFailure: (Boolean) -> Unit,
    onExit: () -> Unit,
    onPairAndSync: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val deploy = syncState.deploy

    LaunchedEffect(Unit) {
        if (deploy.phase == DeployPhase.IDLE) onStart()
    }
    DisposableEffect(Unit) {
        onDispose { onExit() }
    }

    SyncOverlayPage(
        title = stringResource(R.string.deploy_title),
        onBack = onBack,
    ) {
        Text(
            text = stringResource(R.string.deploy_subtitle),
            style = FullfoldTheme.type.bodyCompact,
            color = colors.textSecondary,
        )

        FfCard(
            modifier = Modifier.fillMaxWidth(),
            shape = radii.heroShape,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = stringResource(
                            R.string.deploy_progress,
                            deploy.displayStep,
                            DeployStep.count,
                        ),
                        style = FullfoldTheme.type.label,
                        color = colors.textPrimary,
                        modifier = Modifier.weight(1f),
                    )
                    if (deploy.phase == DeployPhase.RUNNING) {
                        Text(
                            text = stringResource(R.string.deploy_running),
                            style = FullfoldTheme.type.caption,
                            color = colors.textSecondary,
                        )
                    }
                }
                SyncProgressBar(fraction = deploy.progressFraction)
                Spacer(Modifier.height(2.dp))
                DeployStep.all.forEachIndexed { index, step ->
                    if (index > 0) FfHorizontalDivider()
                    DeployStepRow(step = step, index = index, deploy = deploy)
                }
            }
        }

        when (deploy.phase) {
            DeployPhase.PAUSED -> {
                Text(
                    text = stringResource(R.string.deploy_paused),
                    style = FullfoldTheme.type.label,
                    color = colors.textPrimary,
                    modifier = Modifier.fillMaxWidth(),
                )
                FfButton(
                    text = stringResource(R.string.deploy_resume),
                    onClick = onResume,
                    modifier = Modifier.fillMaxWidth(),
                    style = FfButtonStyle.Primary,
                )
            }

            DeployPhase.FAILED -> {
                Text(
                    text = stringResource(R.string.deploy_failed),
                    style = FullfoldTheme.type.label,
                    color = colors.favorite,
                    modifier = Modifier.fillMaxWidth(),
                )
                FfButton(
                    text = stringResource(R.string.deploy_retry),
                    onClick = onRetry,
                    modifier = Modifier.fillMaxWidth(),
                    style = FfButtonStyle.Primary,
                    leadingIcon = Lucide.RotateCcw,
                )
            }

            DeployPhase.SUCCEEDED -> {
                val pairCode = deploy.pairCode.orEmpty()
                FfCard(
                    modifier = Modifier.fillMaxWidth(),
                    shape = radii.heroShape,
                ) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(16.dp),
                    ) {
                        Text(
                            text = stringResource(R.string.deploy_pair_card_title),
                            style = FullfoldTheme.type.captionMedium,
                            color = colors.textSecondary,
                        )
                        Spacer(Modifier.height(6.dp))
                        Text(
                            text = pairCode,
                            style = FullfoldTheme.type.pageTitle,
                            color = colors.textPrimary,
                        )
                        Spacer(Modifier.height(4.dp))
                        Text(
                            text = stringResource(R.string.deploy_pair_card_note),
                            style = FullfoldTheme.type.caption,
                            color = colors.textTertiary,
                        )
                    }
                }
                FfButton(
                    text = stringResource(R.string.form_pair_and_sync),
                    onClick = onPairAndSync,
                    modifier = Modifier.fillMaxWidth(),
                    style = FfButtonStyle.Primary,
                )
            }

            DeployPhase.RUNNING -> {
                FfButton(
                    text = stringResource(R.string.deploy_pause),
                    onClick = onPause,
                    modifier = Modifier.fillMaxWidth(),
                    style = FfButtonStyle.Secondary,
                    leadingIcon = Lucide.Pause,
                )
            }

            DeployPhase.IDLE -> Unit
        }

        if (deploy.phase != DeployPhase.SUCCEEDED) {
            FfCard(
                modifier = Modifier.fillMaxWidth(),
                shape = radii.controlShape,
            ) {
                val options = listOf(
                    stringResource(R.string.deploy_demo_success),
                    stringResource(R.string.deploy_demo_fail),
                )
                SyncDemoSwitcher(
                    label = stringResource(R.string.deploy_demo_label),
                    options = options,
                    selectedIndex = if (deploy.simulateFailure) 1 else 0,
                    onSelect = { index -> onSetSimulateFailure(index == 1) },
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                )
            }
        }
    }
}

@Composable
private fun DeployStepRow(
    step: DeployStep,
    index: Int,
    deploy: DeployState,
) {
    val colors = FullfoldTheme.colors
    val isDone = deploy.phase == DeployPhase.SUCCEEDED || index < deploy.completedSteps
    val isFailed = deploy.phase == DeployPhase.FAILED && deploy.failedStep == index
    val isActive = !isDone && !isFailed && deploy.phase == DeployPhase.RUNNING && deploy.currentStep == index

    val (icon: ImageVector, tint) = when {
        isFailed -> Lucide.TriangleAlert to colors.favorite
        isDone -> Lucide.Check to colors.accentStrong
        isActive -> Lucide.LoaderCircle to colors.accent
        else -> Lucide.Circle to colors.textTertiary
    }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = 7.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (isDone || isFailed) {
            Box(
                modifier = Modifier
                    .size(24.dp)
                    .clip(CircleShape)
                    .background(
                        if (isFailed) colors.favorite.copy(alpha = 0.16f) else colors.accentSoft,
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = tint,
                    modifier = Modifier.size(14.dp),
                )
            }
        } else {
            Box(
                modifier = Modifier.size(24.dp),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = tint,
                    modifier = Modifier.size(17.dp),
                )
            }
        }
        Spacer(Modifier.width(10.dp))
        Text(
            text = stringResource(step.titleRes),
            style = FullfoldTheme.type.label,
            color = if (isDone || isFailed || isActive) colors.textPrimary else colors.textSecondary,
            modifier = Modifier.weight(1f),
        )
    }
}
