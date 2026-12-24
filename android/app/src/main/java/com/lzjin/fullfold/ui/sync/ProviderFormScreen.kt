package com.lzjin.fullfold.ui.sync

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.CloudFieldKey
import com.lzjin.fullfold.data.CloudFormValidator
import com.lzjin.fullfold.data.CloudProvider
import com.lzjin.fullfold.data.CloudTestMode
import com.lzjin.fullfold.data.ConnectionTestResult
import com.lzjin.fullfold.data.messageRes
import com.lzjin.fullfold.ui.components.FfButton
import com.lzjin.fullfold.ui.components.FfButtonStyle
import com.lzjin.fullfold.ui.components.FfCard
import com.lzjin.fullfold.ui.theme.FullfoldTheme

/** 存储表单页：S3 / WebDAV / Cloudflare 三套字段，测试通过后才能保存。 */
@Composable
fun ProviderFormScreen(
    provider: CloudProvider,
    updatingCredentials: Boolean,
    onBack: () -> Unit,
    onOpenDeploy: (() -> Unit)?,
    onSave: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    var values by remember(provider) { mutableStateOf(provider.emptyValues()) }
    var revealedKeys by remember(provider) { mutableStateOf(emptySet<CloudFieldKey>()) }
    var modeIndex by remember(provider) { mutableStateOf(0) }
    var lastResult by remember(provider) { mutableStateOf<ConnectionTestResult?>(null) }

    val exampleValues = provider.fields.associate { field ->
        field.key to stringResource(field.exampleRes)
    }
    val modes: List<Pair<String, CloudTestMode>> = if (provider == CloudProvider.CLOUDFLARE) {
        listOf(
            stringResource(R.string.form_demo_success) to CloudTestMode.SUCCESS,
            stringResource(R.string.form_demo_pair_invalid) to CloudTestMode.BAD_CREDENTIALS,
        )
    } else {
        listOf(
            stringResource(R.string.form_demo_success) to CloudTestMode.SUCCESS,
            stringResource(R.string.form_demo_bad_credentials) to CloudTestMode.BAD_CREDENTIALS,
            stringResource(R.string.form_demo_unreachable) to CloudTestMode.UNREACHABLE,
        )
    }
    val selectedMode = modes[modeIndex.coerceIn(0, modes.lastIndex)].second
    val canSave = lastResult == ConnectionTestResult.Success

    SyncOverlayPage(
        title = stringResource(provider.nameRes),
        onBack = onBack,
    ) {
        Text(
            text = stringResource(provider.introRes),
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
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                provider.fields.forEach { field ->
                    SyncFormField(
                        field = field,
                        value = values[field.key].orEmpty(),
                        onValueChange = { next ->
                            values = values + (field.key to next)
                            lastResult = null
                        },
                        showPassword = field.key in revealedKeys,
                        onTogglePassword = if (field.password) {
                            {
                                revealedKeys = if (field.key in revealedKeys) {
                                    revealedKeys - field.key
                                } else {
                                    revealedKeys + field.key
                                }
                            }
                        } else {
                            null
                        },
                    )
                }
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(18.dp),
        ) {
            FormLink(
                text = stringResource(R.string.form_fill_example),
                onClick = {
                    values = exampleValues
                    lastResult = null
                },
            )
            FormLink(
                text = stringResource(R.string.form_test_connection),
                onClick = {
                    lastResult = CloudFormValidator.test(provider, values, selectedMode)
                },
            )
        }

        val result = lastResult
        if (result != null) {
            val success = result == ConnectionTestResult.Success
            Text(
                text = stringResource(result.messageRes()),
                style = FullfoldTheme.type.label,
                color = if (success) colors.accentStrong else colors.favorite,
                modifier = Modifier.fillMaxWidth(),
            )
        }

        FfCard(
            modifier = Modifier.fillMaxWidth(),
            shape = radii.controlShape,
            color = colors.surface,
        ) {
            SyncDemoSwitcher(
                label = stringResource(R.string.form_demo_label),
                options = modes.map { it.first },
                selectedIndex = modeIndex,
                onSelect = { index ->
                    modeIndex = index
                    lastResult = null
                },
                modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            )
        }

        FfButton(
            text = stringResource(provider.connectLabelRes),
            onClick = onSave,
            modifier = Modifier.fillMaxWidth(),
            style = FfButtonStyle.Primary,
            enabled = canSave,
        )

        if (provider == CloudProvider.CLOUDFLARE && onOpenDeploy != null) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.Center,
            ) {
                FormLink(
                    text = stringResource(R.string.form_deploy_entry),
                    onClick = onOpenDeploy,
                )
            }
        }
        if (updatingCredentials) {
            Spacer(Modifier.height(4.dp))
        }
    }
}

@Composable
private fun FormLink(
    text: String,
    onClick: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    Text(
        text = text,
        style = FullfoldTheme.type.label,
        color = colors.accentStrong,
        modifier = Modifier
            .clickable(role = Role.Button, onClick = onClick)
            .padding(vertical = 4.dp),
    )
}
