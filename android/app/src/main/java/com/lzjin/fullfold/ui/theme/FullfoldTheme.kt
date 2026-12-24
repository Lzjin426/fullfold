package com.lzjin.fullfold.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** Fullfold 浅色/深色视觉 token。核心三点：浅色白底 + 次级面 + 2F7CF6；深色 141416/1C1C1E + 409CFF。 */
@Immutable
data class FullfoldColors(
    val isDark: Boolean,
    val background: Color,
    val surface: Color,
    val surfaceSecondary: Color,
    val surfaceInset: Color,
    val surfaceRaised: Color,
    val sidebarBackground: Color,
    val textPrimary: Color,
    val textSecondary: Color,
    val textTertiary: Color,
    val accent: Color,
    val accentStrong: Color,
    val accentSoft: Color,
    val onAccent: Color,
    val ink: Color,
    val onInk: Color,
    val favorite: Color,
    val highlightYellow: Color,
    val highlightYellowText: Color,
    val highlightBlue: Color,
    val highlightBlueText: Color,
    val annotationYellow: Color,
    val annotationBlue: Color,
    val border: Color,
    val cardBorder: Color,
    val divider: Color,
    val placeholder: Color,
    val progressTrack: Color,
    val scrim: Color,
)

val LightFullfoldColors = FullfoldColors(
    isDark = false,
    background = Color(0xFFFFFFFF),
    surface = Color(0xFFFFFFFF),
    surfaceSecondary = Color(0xFFF4F4F6),
    surfaceInset = Color(0xFFFFFFFF),
    surfaceRaised = Color(0xFFFFFFFF),
    sidebarBackground = Color(0xFFF4F4F6),
    textPrimary = Color(0xFF17181C),
    textSecondary = Color(0xFF5F6672),
    textTertiary = Color(0xFF8A909B),
    accent = Color(0xFF2F7CF6),
    accentStrong = Color(0xFF1F63D6),
    accentSoft = Color(0xFFE9F2FF),
    onAccent = Color(0xFFFFFFFF),
    ink = Color(0xFF17181C),
    onInk = Color(0xFFFFFFFF),
    favorite = Color(0xFFE99A2B),
    highlightYellow = Color(0xFFFFF0B5),
    highlightYellowText = Color(0xFF2A2415),
    highlightBlue = Color(0xFFDCEAFF),
    highlightBlueText = Color(0xFF122640),
    annotationYellow = Color(0xFFE8B53C),
    annotationBlue = Color(0xFF2F7CF6),
    border = Color(0xFFE7E9EE),
    cardBorder = Color(0xFFE8EAF0),
    divider = Color(0xFFEEF0F4),
    placeholder = Color(0xFFEEF0F4),
    progressTrack = Color(0xFFE8EBF1),
    scrim = Color(0xFF000000),
)

val DarkFullfoldColors = FullfoldColors(
    isDark = true,
    background = Color(0xFF141416),
    surface = Color(0xFF1C1C1E),
    surfaceSecondary = Color(0xFF1C1C1E),
    surfaceInset = Color(0xFF252529),
    surfaceRaised = Color(0xFF2A2A2F),
    sidebarBackground = Color(0xFF1C1C1E),
    textPrimary = Color(0xFFF3F4F6),
    textSecondary = Color(0xFFA7ADB9),
    textTertiary = Color(0xFF777E8B),
    accent = Color(0xFF409CFF),
    accentStrong = Color(0xFF7DBBFF),
    accentSoft = Color(0xFF182C44),
    onAccent = Color(0xFF07131F),
    ink = Color(0xFFF2F3F5),
    onInk = Color(0xFF141416),
    favorite = Color(0xFFFFB54C),
    highlightYellow = Color(0xFF4A3D16),
    highlightYellowText = Color(0xFFFFF0C2),
    highlightBlue = Color(0xFF18344F),
    highlightBlueText = Color(0xFFD7E9FF),
    annotationYellow = Color(0xFFE2B84B),
    annotationBlue = Color(0xFF409CFF),
    border = Color(0xFF2D2E34),
    cardBorder = Color(0xFF2D2E34),
    divider = Color(0xFF26272C),
    placeholder = Color(0xFF26272C),
    progressTrack = Color(0xFF2B2C31),
    scrim = Color(0xFF000000),
)

/** 圆角成套 token：20 / 12 / 10 / 9 / 8 dp，另提供胶囊与底部抽屉形状。 */
@Immutable
data class FullfoldRadii(
    val hero: Dp = 20.dp,
    val card: Dp = 12.dp,
    val control: Dp = 10.dp,
    val small: Dp = 9.dp,
    val tiny: Dp = 8.dp,
) {
    val heroShape: RoundedCornerShape get() = RoundedCornerShape(hero)
    val cardShape: RoundedCornerShape get() = RoundedCornerShape(card)
    val controlShape: RoundedCornerShape get() = RoundedCornerShape(control)
    val smallShape: RoundedCornerShape get() = RoundedCornerShape(small)
    val tinyShape: RoundedCornerShape get() = RoundedCornerShape(tiny)
    val capsuleShape: RoundedCornerShape get() = RoundedCornerShape(percent = 50)
    val sheetShape: RoundedCornerShape get() = RoundedCornerShape(topStart = hero, topEnd = hero)
}

/** 系统 sans 字族；标题 17-20sp/600、正文 15sp/1.75 行高、辅助 12-13sp。 */
@Immutable
data class FullfoldType(
    val pageTitle: TextStyle = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 20.sp,
        lineHeight = 28.sp,
        letterSpacing = (-0.2).sp,
    ),
    val sectionTitle: TextStyle = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 17.sp,
        lineHeight = 24.sp,
        letterSpacing = (-0.1).sp,
    ),
    val itemTitle: TextStyle = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 15.sp,
        lineHeight = 21.sp,
    ),
    val tileTitle: TextStyle = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Medium,
        fontSize = 12.5.sp,
        lineHeight = 17.sp,
    ),
    val body: TextStyle = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Normal,
        fontSize = 15.sp,
        lineHeight = 26.25.sp,
    ),
    val bodyCompact: TextStyle = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Normal,
        fontSize = 14.sp,
        lineHeight = 22.sp,
    ),
    val smallBody: TextStyle = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Normal,
        fontSize = 13.sp,
        lineHeight = 19.5.sp,
    ),
    val label: TextStyle = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Medium,
        fontSize = 13.sp,
        lineHeight = 18.sp,
    ),
    val button: TextStyle = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 14.sp,
        lineHeight = 20.sp,
    ),
    val caption: TextStyle = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Normal,
        fontSize = 12.sp,
        lineHeight = 17.sp,
    ),
    val captionMedium: TextStyle = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Medium,
        fontSize = 12.sp,
        lineHeight = 17.sp,
    ),
    val micro: TextStyle = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Medium,
        fontSize = 11.sp,
        lineHeight = 15.sp,
        letterSpacing = 0.1.sp,
    ),
    val eyebrow: TextStyle = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 11.sp,
        lineHeight = 14.sp,
        letterSpacing = 0.6.sp,
    ),
)

private val LocalFullfoldColors = staticCompositionLocalOf { LightFullfoldColors }
private val LocalFullfoldType = staticCompositionLocalOf { FullfoldType() }
private val LocalFullfoldRadii = staticCompositionLocalOf { FullfoldRadii() }

object FullfoldTheme {
    val colors: FullfoldColors
        @Composable @ReadOnlyComposable get() = LocalFullfoldColors.current

    val type: FullfoldType
        @Composable @ReadOnlyComposable get() = LocalFullfoldType.current

    val radii: FullfoldRadii
        @Composable @ReadOnlyComposable get() = LocalFullfoldRadii.current
}

@Composable
fun FullfoldTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    content: @Composable () -> Unit,
) {
    val colors = if (darkTheme) DarkFullfoldColors else LightFullfoldColors
    val materialColors = remember(darkTheme) {
        if (darkTheme) {
            darkColorScheme(
                primary = DarkFullfoldColors.accent,
                onPrimary = DarkFullfoldColors.onAccent,
                secondary = DarkFullfoldColors.accent,
                onSecondary = DarkFullfoldColors.onAccent,
                tertiary = DarkFullfoldColors.accent,
                background = DarkFullfoldColors.background,
                onBackground = DarkFullfoldColors.textPrimary,
                surface = DarkFullfoldColors.surface,
                onSurface = DarkFullfoldColors.textPrimary,
                surfaceVariant = DarkFullfoldColors.surfaceSecondary,
                onSurfaceVariant = DarkFullfoldColors.textSecondary,
                outline = DarkFullfoldColors.border,
                outlineVariant = DarkFullfoldColors.divider,
                scrim = DarkFullfoldColors.scrim,
                error = Color(0xFFF2B8B5),
                onError = Color(0xFF601410),
            )
        } else {
            lightColorScheme(
                primary = LightFullfoldColors.accent,
                onPrimary = LightFullfoldColors.onAccent,
                secondary = LightFullfoldColors.accent,
                onSecondary = LightFullfoldColors.onAccent,
                tertiary = LightFullfoldColors.accent,
                background = LightFullfoldColors.background,
                onBackground = LightFullfoldColors.textPrimary,
                surface = LightFullfoldColors.surface,
                onSurface = LightFullfoldColors.textPrimary,
                surfaceVariant = LightFullfoldColors.surfaceSecondary,
                onSurfaceVariant = LightFullfoldColors.textSecondary,
                outline = LightFullfoldColors.border,
                outlineVariant = LightFullfoldColors.divider,
                scrim = LightFullfoldColors.scrim,
                error = Color(0xFFB3261E),
                onError = Color(0xFFFFFFFF),
            )
        }
    }
    CompositionLocalProvider(
        LocalFullfoldColors provides colors,
        LocalFullfoldType provides FullfoldType(),
        LocalFullfoldRadii provides FullfoldRadii(),
    ) {
        MaterialTheme(
            colorScheme = materialColors,
            content = content,
        )
    }
}
