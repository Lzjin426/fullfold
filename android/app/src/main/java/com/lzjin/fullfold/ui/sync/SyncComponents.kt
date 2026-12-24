package com.lzjin.fullfold.ui.sync

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicSecureTextField
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextObfuscationMode
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.composables.icons.lucide.CircleCheck
import com.composables.icons.lucide.CloudDownload
import com.composables.icons.lucide.CloudOff
import com.composables.icons.lucide.Eye
import com.composables.icons.lucide.EyeOff
import com.composables.icons.lucide.HardDrive
import com.composables.icons.lucide.Link
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Server
import com.composables.icons.lucide.TriangleAlert
import com.composables.icons.lucide.WifiOff
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.CloudField
import com.lzjin.fullfold.data.CloudProvider
import com.lzjin.fullfold.data.CloudSyncState
import com.lzjin.fullfold.data.SyncBannerKind
import com.lzjin.fullfold.data.SyncStatus
import com.lzjin.fullfold.ui.components.FfChip
import com.lzjin.fullfold.ui.components.TopBar
import com.lzjin.fullfold.ui.theme.FullfoldTheme

/** 状态图标：已同步/同步中/离线/警示三态。 */
@Composable
fun syncStatusIcon(status: SyncStatus): ImageVector = when (status) {
    SyncStatus.SYNCED -> Lucide.CircleCheck
    SyncStatus.SYNCING -> Lucide.CloudDownload
    SyncStatus.OFFLINE -> Lucide.CloudOff
    SyncStatus.QUOTA_FULL, SyncStatus.CREDENTIAL_EXPIRED, SyncStatus.CONFLICT -> Lucide.TriangleAlert
}

fun providerIcon(provider: CloudProvider): ImageVector = when (provider) {
    CloudProvider.S3 -> Lucide.HardDrive
    CloudProvider.WEBDAV -> Lucide.Server
    CloudProvider.CLOUDFLARE -> Lucide.Link
}

/** 状态图标徽章：按状态取 token 色。 */
@Composable
fun SyncStatusBadge(
    status: SyncStatus,
    modifier: Modifier = Modifier,
    size: Int = 36,
) {
    val colors = FullfoldTheme.colors
    val background: Color = when {
        status.isWarning -> colors.favorite.copy(alpha = 0.16f)
        status == SyncStatus.OFFLINE -> colors.surfaceSecondary
        else -> colors.accentSoft
    }
    val tint: Color = when {
        status.isWarning -> colors.favorite
        status == SyncStatus.OFFLINE -> colors.textSecondary
        else -> colors.accentStrong
    }
    Box(
        modifier = modifier
            .size(size.dp)
            .clip(FullfoldTheme.radii.smallShape)
            .background(background),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = syncStatusIcon(status),
            contentDescription = null,
            tint = tint,
            modifier = Modifier.size((size * 0.48f).dp),
        )
    }
}

/** 进度条（圆角轨道 + 强调色填充）。 */
@Composable
fun SyncProgressBar(
    fraction: Float,
    modifier: Modifier = Modifier,
    height: Int = 6,
) {
    val colors = FullfoldTheme.colors
    val clamped = fraction.coerceIn(0f, 1f)
    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(height.dp)
            .clip(FullfoldTheme.radii.capsuleShape)
            .background(colors.progressTrack),
    ) {
        if (clamped > 0f) {
            Box(
                modifier = Modifier
                    .fillMaxWidth(clamped)
                    .fillMaxHeight()
                    .clip(FullfoldTheme.radii.capsuleShape)
                    .background(colors.accent),
            )
        }
    }
}

/** 一级主页（剪藏/图库/搜索）顶部同步横幅；设置页不渲染。 */
@Composable
fun HomeSyncBanner(
    state: CloudSyncState,
    modifier: Modifier = Modifier,
) {
    val colors = FullfoldTheme.colors
    val kind = state.bannerKind ?: return
    val offline = kind == SyncBannerKind.OFFLINE
    val background = if (offline) colors.favorite.copy(alpha = 0.14f) else colors.accentSoft
    val foreground = if (offline) colors.favorite else colors.accentStrong
    Row(
        modifier = modifier
            .fillMaxWidth()
            .clip(FullfoldTheme.radii.controlShape)
            .background(background)
            .padding(horizontal = 12.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(
            imageVector = if (offline) Lucide.WifiOff else Lucide.CloudDownload,
            contentDescription = null,
            tint = foreground,
            modifier = Modifier.size(15.dp),
        )
        Text(
            text = if (offline) {
                stringResource(R.string.sync_banner_offline)
            } else {
                stringResource(R.string.sync_banner_syncing, state.syncedCount, state.totalCount)
            },
            style = FullfoldTheme.type.captionMedium,
            color = foreground,
            modifier = Modifier.weight(1f),
        )
    }
}

/** 全屏流程页骨架：顶栏（可选返回）+ 居中限宽可滚动内容。 */
@Composable
fun SyncOverlayPage(
    title: String?,
    onBack: (() -> Unit)?,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val colors = FullfoldTheme.colors
    BoxWithConstraints(
        modifier = modifier
            .fillMaxSize()
            .background(colors.background),
    ) {
        val horizontalPadding = if (maxWidth >= 720.dp) 28.dp else 20.dp
        val contentMaxWidth = if (maxWidth >= 720.dp) 600.dp else 560.dp
        Column(modifier = Modifier.fillMaxSize()) {
            if (title != null) {
                TopBar(
                    title = title,
                    subtitle = subtitle,
                    horizontalPadding = horizontalPadding,
                    onBack = onBack,
                )
            }
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f)
                    .verticalScroll(rememberScrollState())
                    .navigationBarsPadding()
                    .padding(horizontal = horizontalPadding),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Column(
                    modifier = Modifier
                        .widthIn(max = contentMaxWidth)
                        .fillMaxWidth()
                        .padding(top = if (title == null) 12.dp else 8.dp, bottom = 40.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                    content = content,
                )
            }
        }
    }
}

/** 表单输入框：标签 + 可选显隐的眼睛按钮 + 统一 token 样式。 */
@Composable
fun SyncFormField(
    field: CloudField,
    value: String,
    onValueChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    showPassword: Boolean = false,
    onTogglePassword: (() -> Unit)? = null,
) {
    SyncTextField(
        label = stringResource(field.labelRes),
        value = value,
        onValueChange = onValueChange,
        placeholder = stringResource(field.exampleRes),
        modifier = modifier,
        password = field.password,
        showPassword = showPassword,
        onTogglePassword = onTogglePassword,
    )
}

/**
 * 通用表单输入框（单一实现）：标签 + 占位文案 + 统一 token 样式；`password=true` 时使用
 * 安全输入并按需显示眼睛按钮。供云存储表单与远程只读连接卡共用，避免另起私有输入样式。
 */
@Composable
fun SyncTextField(
    label: String,
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String,
    modifier: Modifier = Modifier,
    password: Boolean = false,
    showPassword: Boolean = false,
    onTogglePassword: (() -> Unit)? = null,
) {
    val colors = FullfoldTheme.colors
    val shape = FullfoldTheme.radii.controlShape
    val textStyle = FullfoldTheme.type.bodyCompact.copy(
        fontSize = 15.sp,
        lineHeight = 21.sp,
        color = colors.textPrimary,
    )
    val textState = rememberTextFieldState(initialText = value)
    LaunchedEffect(value) {
        if (textState.text.toString() != value) {
            textState.setTextAndPlaceCursorAtEnd(value)
        }
    }
    LaunchedEffect(textState) {
        snapshotFlow { textState.text.toString() }.collect { current ->
            onValueChange(current)
        }
    }
    Column(modifier = modifier.fillMaxWidth()) {
        Text(
            text = label,
            style = FullfoldTheme.type.label,
            color = colors.textSecondary,
        )
        Spacer(Modifier.height(6.dp))
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clip(shape)
                .background(colors.surfaceSecondary)
                .border(1.dp, colors.border, shape)
                .padding(start = 13.dp, end = if (password) 4.dp else 13.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .weight(1f)
                    .padding(vertical = 12.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (value.isEmpty()) {
                    Text(
                        text = placeholder,
                        style = textStyle,
                        color = colors.textTertiary,
                        maxLines = 1,
                    )
                }
                if (password) {
                    BasicSecureTextField(
                        state = textState,
                        modifier = Modifier.fillMaxWidth(),
                        textStyle = textStyle,
                        cursorBrush = SolidColor(colors.accent),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        textObfuscationMode = if (showPassword) {
                            TextObfuscationMode.Visible
                        } else {
                            TextObfuscationMode.Hidden
                        },
                    )
                } else {
                    BasicTextField(
                        state = textState,
                        modifier = Modifier.fillMaxWidth(),
                        textStyle = textStyle,
                        cursorBrush = SolidColor(colors.accent),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
                        lineLimits = TextFieldLineLimits.SingleLine,
                    )
                }
            }
            if (password && onTogglePassword != null) {
                Box(
                    modifier = Modifier
                        .size(36.dp)
                        .clip(CircleShape)
                        .clickable(role = Role.Button, onClick = onTogglePassword),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = if (showPassword) Lucide.EyeOff else Lucide.Eye,
                        contentDescription = stringResource(
                            if (showPassword) R.string.cd_hide_secret else R.string.cd_show_secret,
                        ),
                        tint = colors.textSecondary,
                        modifier = Modifier.size(16.dp),
                    )
                }
            }
        }
    }
}

/** 表单内紧凑「演示」切换：仅用于演示与验收，不输入真实密钥。 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SyncDemoSwitcher(
    label: String,
    options: List<String>,
    selectedIndex: Int,
    onSelect: (Int) -> Unit,
    modifier: Modifier = Modifier,
    note: String? = null,
) {
    val colors = FullfoldTheme.colors
    Column(modifier = modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                text = label,
                style = FullfoldTheme.type.captionMedium,
                color = colors.textTertiary,
                maxLines = 1,
            )
            FlowRow(
                modifier = Modifier.weight(1f),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                options.forEachIndexed { index, option ->
                    FfChip(
                        text = option,
                        selected = index == selectedIndex,
                        onClick = { onSelect(index) },
                        compact = true,
                        role = Role.RadioButton,
                    )
                }
            }
        }
        if (note != null) {
            Spacer(Modifier.height(4.dp))
            Text(
                text = note,
                style = FullfoldTheme.type.caption,
                color = colors.textTertiary,
            )
        }
    }
}
