package com.lzjin.fullfold.ui.sync

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.lzjin.fullfold.R
import com.lzjin.fullfold.ui.components.FfButton
import com.lzjin.fullfold.ui.components.FfButtonStyle
import com.lzjin.fullfold.ui.components.FfCard
import com.lzjin.fullfold.ui.theme.FullfoldTheme

/** 断开确认页：确认后清除连接信息回未连接；取消返回设置。 */
@Composable
fun DisconnectConfirmScreen(
    onBack: () -> Unit,
    onCancel: () -> Unit,
    onConfirm: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    SyncOverlayPage(
        title = stringResource(R.string.disconnect_title),
        onBack = onBack,
    ) {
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
                    text = stringResource(R.string.disconnect_heading),
                    style = FullfoldTheme.type.sectionTitle,
                    color = colors.textPrimary,
                )
                Spacer(Modifier.height(8.dp))
                Text(
                    text = stringResource(R.string.disconnect_body),
                    style = FullfoldTheme.type.bodyCompact,
                    color = colors.textSecondary,
                )
            }
        }
        FfButton(
            text = stringResource(R.string.disconnect_confirm),
            onClick = onConfirm,
            modifier = Modifier.fillMaxWidth(),
            style = FfButtonStyle.Primary,
        )
        FfButton(
            text = stringResource(R.string.disconnect_cancel),
            onClick = onCancel,
            modifier = Modifier.fillMaxWidth(),
            style = FfButtonStyle.Secondary,
        )
    }
}
