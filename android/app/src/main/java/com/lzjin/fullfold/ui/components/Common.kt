package com.lzjin.fullfold.ui.components

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.selection.selectable
import com.composables.icons.lucide.ArrowLeft
import com.composables.icons.lucide.Lock
import com.composables.icons.lucide.Lucide
import com.lzjin.fullfold.R
import com.lzjin.fullfold.ui.theme.FullfoldTheme
import java.util.Locale

/** 只读演示胶囊：锁定图标 + 淡蓝底，用于页头与信息面板。 */
@Composable
fun ReadOnlyBadge(
    modifier: Modifier = Modifier,
    text: String = stringResource(R.string.read_only_badge),
) {
    val colors = FullfoldTheme.colors
    Row(
        modifier = modifier
            .clip(FullfoldTheme.radii.capsuleShape)
            .background(colors.accentSoft)
            .padding(horizontal = 9.dp, vertical = 5.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Icon(
            imageVector = Lucide.Lock,
            contentDescription = null,
            tint = colors.accentStrong,
            modifier = Modifier.size(11.dp),
        )
        Text(
            text = text,
            style = FullfoldTheme.type.micro,
            color = colors.accentStrong,
            maxLines = 1,
        )
    }
}

/** 页面顶栏：可选返回按钮 + 标题 + 行内数量/副标题 + 右侧操作；状态栏安全内边距内置。 */
@Composable
fun TopBar(
    title: String,
    modifier: Modifier = Modifier,
    countText: String? = null,
    subtitle: String? = null,
    horizontalPadding: Dp = 20.dp,
    onBack: (() -> Unit)? = null,
    actions: @Composable RowScope.() -> Unit = {},
) {
    val colors = FullfoldTheme.colors
    Column(
        modifier = modifier
            .fillMaxWidth()
            .statusBarsPadding(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(
                    start = if (onBack != null) horizontalPadding - 8.dp else horizontalPadding,
                    end = horizontalPadding - 6.dp,
                    top = 6.dp,
                    bottom = 2.dp,
                )
                .heightIn(min = 52.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (onBack != null) {
                IconActionButton(
                    icon = Lucide.ArrowLeft,
                    contentDescription = stringResource(R.string.back),
                    onClick = onBack,
                    size = 40.dp,
                    iconSize = 20.dp,
                    background = Color.Transparent,
                    tint = colors.textPrimary,
                )
                Spacer(Modifier.width(4.dp))
            }
            Column(modifier = Modifier.weight(1f)) {
                Row(
                    verticalAlignment = Alignment.Bottom,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        text = title,
                        style = FullfoldTheme.type.pageTitle,
                        color = colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    if (countText != null) {
                        Text(
                            text = countText,
                            style = FullfoldTheme.type.caption,
                            color = colors.textTertiary,
                            maxLines = 1,
                            modifier = Modifier.padding(bottom = 3.dp),
                        )
                    }
                }
                if (subtitle != null) {
                    Spacer(Modifier.height(1.dp))
                    Text(
                        text = subtitle,
                        style = FullfoldTheme.type.caption,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            actions()
        }
    }
}

/** 统一样式卡片：细线 + 轻阴影（深色无阴影），支持可选点击。 */
@Composable
fun FfCard(
    modifier: Modifier = Modifier,
    onClick: (() -> Unit)? = null,
    shape: Shape = FullfoldTheme.radii.cardShape,
    color: Color = FullfoldTheme.colors.surface,
    borderColor: Color = FullfoldTheme.colors.cardBorder,
    elevation: Dp = if (FullfoldTheme.colors.isDark) 0.dp else 1.5.dp,
    content: @Composable BoxScope.() -> Unit,
) {
    val shadowModifier = Modifier.shadow(
        elevation = elevation,
        shape = shape,
        clip = false,
        ambientColor = Color(0x14101828),
        spotColor = Color(0x14101828),
    )
    val clickModifier = if (onClick != null) {
        Modifier.clickable(role = Role.Button, onClick = onClick)
    } else {
        Modifier
    }
    Box(
        modifier = modifier
            .then(shadowModifier)
            .clip(shape)
            .background(color)
            .border(1.dp, borderColor, shape)
            .then(clickModifier),
        content = content,
    )
}

/** 胶囊筛选/标签 chip，选中使用强调色 + 淡蓝胶囊底。 */
@Composable
fun FfChip(
    text: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    leadingIcon: ImageVector? = null,
    trailingIcon: ImageVector? = null,
    compact: Boolean = false,
    role: Role = Role.Tab,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val shape = radii.capsuleShape
    val background by animateColorAsState(
        targetValue = if (selected) colors.accentSoft else colors.surfaceSecondary,
        label = "chipBackground",
    )
    val foreground by animateColorAsState(
        targetValue = if (selected) colors.accentStrong else colors.textSecondary,
        label = "chipForeground",
    )
    val borderColor by animateColorAsState(
        targetValue = if (selected) colors.accent.copy(alpha = 0.35f) else Color.Transparent,
        label = "chipBorder",
    )
    val iconSize = if (compact) 13.dp else 14.dp
    Row(
        modifier = modifier
            .height(if (compact) 30.dp else 34.dp)
            .clip(shape)
            .background(background)
            .border(1.dp, borderColor, shape)
            .selectable(
                selected = selected,
                role = role,
                onClick = onClick,
            )
            .semantics { this.selected = selected }
            .padding(horizontal = if (compact) 10.dp else 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        if (leadingIcon != null) {
            Icon(
                imageVector = leadingIcon,
                contentDescription = null,
                tint = foreground,
                modifier = Modifier.size(iconSize),
            )
        }
        Text(
            text = text,
            style = if (compact) FullfoldTheme.type.captionMedium else FullfoldTheme.type.label,
            color = foreground,
            maxLines = 1,
        )
        if (trailingIcon != null) {
            Icon(
                imageVector = trailingIcon,
                contentDescription = null,
                tint = foreground,
                modifier = Modifier.size(iconSize),
            )
        }
    }
}

enum class FfButtonStyle { Primary, Secondary }

/** 主按钮（墨色）与次按钮（细线白底），统一 10dp 圆角。 */
@Composable
fun FfButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    style: FfButtonStyle = FfButtonStyle.Primary,
    leadingIcon: ImageVector? = null,
    trailingIcon: ImageVector? = null,
    enabled: Boolean = true,
) {
    val colors = FullfoldTheme.colors
    val shape = FullfoldTheme.radii.controlShape
    val background = when (style) {
        FfButtonStyle.Primary -> colors.ink
        FfButtonStyle.Secondary -> colors.surface
    }
    val foreground = when (style) {
        FfButtonStyle.Primary -> colors.onInk
        FfButtonStyle.Secondary -> colors.textPrimary
    }
    val borderColor = when (style) {
        FfButtonStyle.Primary -> Color.Transparent
        FfButtonStyle.Secondary -> colors.cardBorder
    }
    val alpha = if (enabled) 1f else 0.45f
    Row(
        modifier = modifier
            .height(42.dp)
            .clip(shape)
            .background(background.copy(alpha = alpha))
            .border(1.dp, borderColor.copy(alpha = alpha), shape)
            .clickable(
                enabled = enabled,
                role = Role.Button,
                onClick = onClick,
            )
            .padding(horizontal = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.Center,
    ) {
        if (leadingIcon != null) {
            Icon(
                imageVector = leadingIcon,
                contentDescription = null,
                tint = foreground.copy(alpha = alpha),
                modifier = Modifier.size(16.dp),
            )
            Spacer(Modifier.width(7.dp))
        }
        Text(
            text = text,
            style = FullfoldTheme.type.button,
            color = foreground.copy(alpha = alpha),
            maxLines = 1,
        )
        if (trailingIcon != null) {
            Spacer(Modifier.width(7.dp))
            Icon(
                imageVector = trailingIcon,
                contentDescription = null,
                tint = foreground.copy(alpha = alpha),
                modifier = Modifier.size(16.dp),
            )
        }
    }
}

/** 圆形图标按钮（返回、信息、关闭等）。 */
@Composable
fun IconActionButton(
    icon: ImageVector,
    contentDescription: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    size: Dp = 40.dp,
    iconSize: Dp = 20.dp,
    background: Color = FullfoldTheme.colors.surfaceSecondary,
    tint: Color = FullfoldTheme.colors.textPrimary,
    border: Boolean = false,
) {
    val shape = CircleShape
    Box(
        modifier = modifier
            .size(size)
            .clip(shape)
            .background(background)
            .then(
                if (border) {
                    Modifier.border(1.dp, FullfoldTheme.colors.cardBorder, shape)
                } else {
                    Modifier
                },
            )
            .clickable(role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = contentDescription,
            tint = tint,
            modifier = Modifier.size(iconSize),
        )
    }
}

@Composable
fun FfHorizontalDivider(modifier: Modifier = Modifier) {
    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(1.dp)
            .background(FullfoldTheme.colors.divider),
    )
}

@Composable
fun SectionLabel(
    text: String,
    modifier: Modifier = Modifier,
    color: Color = FullfoldTheme.colors.textTertiary,
) {
    Text(
        text = text,
        style = FullfoldTheme.type.eyebrow,
        color = color,
        modifier = modifier,
        maxLines = 1,
    )
}

/** 空态：柔和图标圆 + 标题 + 说明 + 可选主操作。 */
@Composable
fun EmptyState(
    icon: ImageVector,
    title: String,
    body: String,
    modifier: Modifier = Modifier,
    actionLabel: String? = null,
    onAction: (() -> Unit)? = null,
    contentPadding: PaddingValues = PaddingValues(horizontal = 32.dp, vertical = 28.dp),
) {
    val colors = FullfoldTheme.colors
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(contentPadding),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Box(
            modifier = Modifier
                .size(64.dp)
                .clip(CircleShape)
                .background(colors.accentSoft),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = colors.accent,
                modifier = Modifier.size(27.dp),
            )
        }
        Spacer(Modifier.height(16.dp))
        Text(
            text = title,
            style = FullfoldTheme.type.sectionTitle,
            color = colors.textPrimary,
            textAlign = TextAlign.Center,
        )
        if (body.isNotBlank()) {
            Spacer(Modifier.height(6.dp))
            Text(
                text = body,
                style = FullfoldTheme.type.bodyCompact,
                color = colors.textSecondary,
                textAlign = TextAlign.Center,
            )
        }
        if (actionLabel != null && onAction != null) {
            Spacer(Modifier.height(18.dp))
            FfButton(
                text = actionLabel,
                onClick = onAction,
                style = FfButtonStyle.Primary,
            )
        }
    }
}

@Composable
fun LoadingState(modifier: Modifier = Modifier) {
    Box(
        modifier = modifier.fillMaxWidth(),
        contentAlignment = Alignment.Center,
    ) {
        CircularProgressIndicator(
            color = FullfoldTheme.colors.accent,
            trackColor = FullfoldTheme.colors.progressTrack,
            strokeWidth = 2.5.dp,
            modifier = Modifier.size(28.dp),
        )
    }
}

/**
 * 在搜索结果中高亮命中词（不区分大小写，多关键词取并集）。
 * 仅在大小写折叠不改变长度时按字符上色，避免索引错位。
 */
fun highlightMatches(
    text: String,
    query: String,
    highlightColor: Color,
    background: Color? = null,
): AnnotatedString {
    val tokens = query
        .trim()
        .lowercase(Locale.ROOT)
        .split(Regex("\\s+"))
        .filter { it.isNotEmpty() }
        .distinct()
    if (tokens.isEmpty()) return AnnotatedString(text)
    val lower = text.lowercase(Locale.ROOT)
    if (lower.length != text.length) return AnnotatedString(text)

    val marked = BooleanArray(text.length)
    tokens.forEach { token ->
        var from = 0
        while (from < lower.length) {
            val index = lower.indexOf(token, startIndex = from)
            if (index < 0) break
            for (i in index until (index + token.length)) {
                marked[i] = true
            }
            from = index + token.length
        }
    }
    if (marked.none { it }) return AnnotatedString(text)

    return buildAnnotatedString {
        var cursor = 0
        while (cursor < text.length) {
            val isMarked = marked[cursor]
            var end = cursor + 1
            while (end < text.length && marked[end] == isMarked) end++
            val chunk = text.substring(cursor, end)
            if (isMarked) {
                withStyle(
                    SpanStyle(
                        color = highlightColor,
                        fontWeight = FontWeight.SemiBold,
                        background = background ?: Color.Transparent,
                    ),
                ) {
                    append(chunk)
                }
            } else {
                append(chunk)
            }
            cursor = end
        }
    }
}

/** 通用卡片内边距。 */
val CardContentPadding = PaddingValues(16.dp)

/** 与卡片一致的圆角形状便捷入口。 */
@Composable
fun cardShape(): RoundedCornerShape = FullfoldTheme.radii.cardShape
