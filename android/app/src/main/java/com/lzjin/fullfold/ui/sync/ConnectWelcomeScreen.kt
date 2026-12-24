package com.lzjin.fullfold.ui.sync

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.composables.icons.lucide.ArrowLeft
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.ShieldCheck
import com.lzjin.fullfold.R
import com.lzjin.fullfold.ui.components.AssetImage
import com.lzjin.fullfold.ui.components.FfButton
import com.lzjin.fullfold.ui.components.FfButtonStyle
import com.lzjin.fullfold.ui.components.IconActionButton
import com.lzjin.fullfold.ui.theme.FullfoldTheme

private val welcomeProofImages = listOf(
    "demo/images/web_01_cobalt_fold.webp",
    "demo/images/gallery_amber_dune.webp",
    "demo/images/web_07_tatami_morning.webp",
    "demo/images/web_12_wood_spiral.webp",
    "demo/images/cover_architecture.webp",
    "demo/images/web_20_glazed_pots.webp",
)

/** 首次连接欢迎页：演示图拼贴 + 应用图标 + 标题说明 + 主按钮 + 只读承诺。 */
@Composable
fun ConnectWelcomeScreen(
    onBack: () -> Unit,
    onConnect: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    BoxWithConstraints(
        modifier = Modifier
            .fillMaxSize()
            .background(colors.background),
    ) {
        val horizontalPadding = if (maxWidth >= 720.dp) 28.dp else 20.dp
        Column(
            modifier = Modifier
                .fillMaxSize()
                .statusBarsPadding()
                .navigationBarsPadding(),
        ) {
            IconActionButton(
                icon = Lucide.ArrowLeft,
                contentDescription = stringResource(R.string.back),
                onClick = onBack,
                modifier = Modifier.padding(start = horizontalPadding - 8.dp, top = 6.dp),
                background = androidx.compose.ui.graphics.Color.Transparent,
            )
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f)
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = horizontalPadding),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.Center,
            ) {
                Column(
                    modifier = Modifier
                        .widthIn(max = 560.dp)
                        .fillMaxWidth()
                        .padding(top = 8.dp, bottom = 28.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    WelcomeCollage()
                    Spacer(Modifier.height(20.dp))
                    Image(
                        painter = painterResource(R.drawable.ic_launcher_full),
                        contentDescription = null,
                        modifier = Modifier
                            .size(64.dp)
                            .clip(radii.heroShape),
                    )
                    Spacer(Modifier.height(14.dp))
                    Text(
                        text = stringResource(R.string.connect_welcome_title),
                        style = FullfoldTheme.type.pageTitle,
                        color = colors.textPrimary,
                        textAlign = TextAlign.Center,
                    )
                    Spacer(Modifier.height(8.dp))
                    Text(
                        text = stringResource(R.string.connect_welcome_body),
                        style = FullfoldTheme.type.bodyCompact,
                        color = colors.textSecondary,
                        textAlign = TextAlign.Center,
                    )
                    Spacer(Modifier.height(22.dp))
                    FfButton(
                        text = stringResource(R.string.connect_welcome_cta),
                        onClick = onConnect,
                        modifier = Modifier.fillMaxWidth(),
                        style = FfButtonStyle.Primary,
                    )
                    Spacer(Modifier.height(14.dp))
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Icon(
                            imageVector = Lucide.ShieldCheck,
                            contentDescription = null,
                            tint = colors.textTertiary,
                            modifier = Modifier.size(14.dp),
                        )
                        Text(
                            text = stringResource(R.string.connect_welcome_privacy),
                            style = FullfoldTheme.type.caption,
                            color = colors.textTertiary,
                            textAlign = TextAlign.Center,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun WelcomeCollage() {
    val radii = FullfoldTheme.radii
    val rows = welcomeProofImages.chunked(3)
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        rows.forEachIndexed { rowIndex, rowImages ->
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                rowImages.forEachIndexed { index, asset ->
                    AssetImage(
                        assetPath = asset,
                        contentDescription = null,
                        modifier = Modifier
                            .weight(1f)
                            .height(if (rowIndex == 1 && index != 1) 68.dp else 80.dp),
                        cornerRadius = radii.card,
                        maxDecodePx = 240,
                    )
                }
            }
        }
    }
}
