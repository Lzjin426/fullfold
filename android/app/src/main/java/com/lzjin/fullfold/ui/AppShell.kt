package com.lzjin.fullfold.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.selectable
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.composables.icons.lucide.BookOpen
import com.composables.icons.lucide.Images
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Search
import com.composables.icons.lucide.Settings
import com.lzjin.fullfold.AppTab
import com.lzjin.fullfold.R
import com.lzjin.fullfold.ui.theme.FullfoldTheme

internal val WideLayoutBreakpoint = 840.dp

/** 一级页面图标：剪藏用 BookOpen，与 v3 的「剪藏」语义和底栏/侧栏一致。 */
fun AppTab.icon(): ImageVector = when (this) {
    AppTab.CLIPS -> Lucide.BookOpen
    AppTab.GALLERY -> Lucide.Images
    AppTab.SEARCH -> Lucide.Search
    AppTab.SETTINGS -> Lucide.Settings
}

@Composable
fun AppTab.label(): String = stringResource(
    when (this) {
        AppTab.CLIPS -> R.string.tab_clips
        AppTab.GALLERY -> R.string.tab_gallery
        AppTab.SEARCH -> R.string.tab_search
        AppTab.SETTINGS -> R.string.tab_settings
    },
)

/** 手机底栏：按「剪藏 → 图库 → 搜索 → 设置」排列，选中项强调色 + 淡蓝胶囊。 */
@Composable
internal fun BottomNavBar(
    selectedTab: AppTab,
    onSelectTab: (AppTab) -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(colors.surface)
            .navigationBarsPadding()
            .imePadding(),
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(1.dp)
                .background(colors.border),
        )
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(62.dp)
                .padding(horizontal = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            AppTab.entries.forEach { tab ->
                val selected = tab == selectedTab
                val pillColor by animateColorAsState(
                    targetValue = if (selected) colors.accentSoft else Color.Transparent,
                    label = "bottomNavPill",
                )
                val contentColor by animateColorAsState(
                    targetValue = if (selected) colors.accentStrong else colors.textSecondary,
                    label = "bottomNavContent",
                )
                Column(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxHeight()
                        .selectable(
                            selected = selected,
                            role = Role.Tab,
                            onClick = { onSelectTab(tab) },
                        ),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.Center,
                ) {
                    Box(
                        modifier = Modifier
                            .width(54.dp)
                            .height(28.dp)
                            .clip(radii.capsuleShape)
                            .background(pillColor),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = tab.icon(),
                            contentDescription = null,
                            tint = if (selected) colors.accent else contentColor,
                            modifier = Modifier.size(19.dp),
                        )
                    }
                    Spacer(Modifier.height(3.dp))
                    Text(
                        text = tab.label(),
                        style = FullfoldTheme.type.micro.copy(
                            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                        ),
                        color = contentColor,
                        maxLines = 1,
                    )
                }
            }
        }
    }
}
