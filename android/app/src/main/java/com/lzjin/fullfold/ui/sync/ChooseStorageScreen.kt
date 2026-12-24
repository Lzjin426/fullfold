package com.lzjin.fullfold.ui.sync

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import com.composables.icons.lucide.ChevronRight
import com.composables.icons.lucide.Lucide
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.CloudProvider
import com.lzjin.fullfold.ui.components.FfCard
import com.lzjin.fullfold.ui.components.FfHorizontalDivider
import com.lzjin.fullfold.ui.theme.FullfoldTheme

/** 选择存储：未连接时用于首次接入，已连接时用于更换存储。 */
@Composable
fun ChooseStorageScreen(
    connected: Boolean,
    onBack: () -> Unit,
    onSelectProvider: (CloudProvider) -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    SyncOverlayPage(
        title = stringResource(
            if (connected) R.string.storage_title_change else R.string.storage_title_connect,
        ),
        onBack = onBack,
    ) {
        FfCard(
            modifier = Modifier.fillMaxWidth(),
            shape = radii.heroShape,
        ) {
            Column(modifier = Modifier.fillMaxWidth()) {
                Column(
                    modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 10.dp),
                ) {
                    Text(
                        text = stringResource(R.string.storage_card_title),
                        style = FullfoldTheme.type.sectionTitle,
                        color = colors.textPrimary,
                    )
                    Spacer(Modifier.height(4.dp))
                    Text(
                        text = stringResource(
                            if (connected) {
                                R.string.storage_card_subtitle_change
                            } else {
                                R.string.storage_card_subtitle_connect
                            },
                        ),
                        style = FullfoldTheme.type.caption,
                        color = colors.textSecondary,
                    )
                }
                CloudProvider.entries.forEachIndexed { index, provider ->
                    if (index > 0) {
                        FfHorizontalDivider(
                            modifier = Modifier.padding(horizontal = 16.dp),
                        )
                    }
                    ProviderRow(
                        provider = provider,
                        onClick = { onSelectProvider(provider) },
                    )
                }
            }
        }
    }
}

@Composable
private fun ProviderRow(
    provider: CloudProvider,
    onClick: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 16.dp, vertical = 13.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .size(38.dp)
                .clip(radii.smallShape)
                .background(colors.accentSoft),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = providerIcon(provider),
                contentDescription = null,
                tint = colors.accentStrong,
                modifier = Modifier.size(18.dp),
            )
        }
        Spacer(Modifier.width(12.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = stringResource(provider.nameRes),
                style = FullfoldTheme.type.itemTitle,
                color = colors.textPrimary,
            )
            Spacer(Modifier.height(2.dp))
            Text(
                text = stringResource(provider.descriptionRes),
                style = FullfoldTheme.type.caption,
                color = colors.textSecondary,
            )
        }
        Spacer(Modifier.width(8.dp))
        Icon(
            imageVector = Lucide.ChevronRight,
            contentDescription = null,
            tint = colors.textTertiary,
            modifier = Modifier.size(17.dp),
        )
    }
}
