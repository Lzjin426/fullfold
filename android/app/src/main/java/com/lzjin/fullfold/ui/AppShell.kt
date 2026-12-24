package com.lzjin.fullfold.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.composables.icons.lucide.Bookmark
import com.composables.icons.lucide.Cloud
import com.composables.icons.lucide.Images
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Search
import com.composables.icons.lucide.Settings
import com.composables.icons.lucide.Star
import com.lzjin.fullfold.AppTab
import com.lzjin.fullfold.BuildConfig
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.GalleryStats
import com.lzjin.fullfold.data.LibraryMeta
import com.lzjin.fullfold.ui.components.FfCard
import com.lzjin.fullfold.ui.components.FfHorizontalDivider
import com.lzjin.fullfold.ui.components.ReadOnlyBadge
import com.lzjin.fullfold.ui.components.SectionLabel
import com.lzjin.fullfold.ui.components.formatBytes
import com.lzjin.fullfold.ui.theme.FullfoldTheme

internal val WideLayoutBreakpoint = 840.dp

fun AppTab.icon(): ImageVector = when (this) {
    AppTab.GALLERY -> Lucide.Images
    AppTab.CLIPS -> Lucide.Bookmark
    AppTab.SEARCH -> Lucide.Search
    AppTab.SETTINGS -> Lucide.Settings
}

@Composable
fun AppTab.label(): String = stringResource(
    when (this) {
        AppTab.GALLERY -> R.string.tab_gallery
        AppTab.CLIPS -> R.string.tab_clips
        AppTab.SEARCH -> R.string.tab_search
        AppTab.SETTINGS -> R.string.tab_settings
    },
)

@Composable
internal fun Sidebar(
    selectedTab: AppTab,
    onSelectTab: (AppTab) -> Unit,
    stats: GalleryStats?,
    meta: LibraryMeta?,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val cacheBytes = meta?.totalDemoContentBytes ?: 0L
    val cacheFraction = if (cacheBytes > 0L) {
        (cacheBytes.toFloat() / 2_000_000_000f).coerceIn(0.012f, 1f)
    } else {
        0f
    }

    Box(
        modifier = Modifier
            .width(240.dp)
            .fillMaxHeight()
            .background(colors.sidebarBackground),
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .statusBarsPadding()
                .navigationBarsPadding()
                .padding(horizontal = 16.dp),
        ) {
            Spacer(Modifier.height(18.dp))
            Row(verticalAlignment = Alignment.CenterVertically) {
                Image(
                    painter = painterResource(R.drawable.ic_launcher_full),
                    contentDescription = null,
                    modifier = Modifier
                        .size(40.dp)
                        .clip(RoundedCornerShape(11.dp)),
                )
                Spacer(Modifier.width(11.dp))
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = stringResource(R.string.app_name),
                        style = FullfoldTheme.type.pageTitle,
                        color = colors.textPrimary,
                        maxLines = 1,
                    )
                    Text(
                        text = stringResource(R.string.sidebar_subtitle),
                        style = FullfoldTheme.type.caption,
                        color = colors.textSecondary,
                        maxLines = 1,
                    )
                }
            }
            Spacer(Modifier.height(24.dp))

            Column(
                modifier = Modifier
                    .weight(1f)
                    .verticalScroll(rememberScrollState()),
            ) {
                SectionLabel(
                    text = stringResource(R.string.nav_section_browse),
                    modifier = Modifier.padding(start = 8.dp, bottom = 8.dp),
                )
                AppTab.entries.forEach { tab ->
                    SidebarNavItem(
                        tab = tab,
                        selected = tab == selectedTab,
                        onClick = { onSelectTab(tab) },
                    )
                    Spacer(Modifier.height(4.dp))
                }

                Spacer(Modifier.height(18.dp))
                SectionLabel(
                    text = stringResource(R.string.sidebar_section_library),
                    modifier = Modifier.padding(start = 8.dp, bottom = 8.dp),
                )
                FfCard(
                    modifier = Modifier.fillMaxWidth(),
                    color = colors.surfaceInset,
                    borderColor = colors.cardBorder,
                    elevation = 0.dp,
                ) {
                    Column(modifier = Modifier.fillMaxWidth()) {
                        SidebarStatRow(
                            icon = Lucide.Images,
                            label = stringResource(R.string.tab_gallery),
                            value = stringResource(R.string.count_items, stats?.totalItems ?: 0),
                        )
                        FfHorizontalDivider(modifier = Modifier.padding(horizontal = 12.dp))
                        SidebarStatRow(
                            icon = Lucide.Bookmark,
                            label = stringResource(R.string.tab_clips),
                            value = stringResource(R.string.count_articles, meta?.clipCount ?: 0),
                        )
                        FfHorizontalDivider(modifier = Modifier.padding(horizontal = 12.dp))
                        SidebarStatRow(
                            icon = Lucide.Star,
                            label = stringResource(R.string.filter_favorites),
                            value = stringResource(R.string.count_items, stats?.favoriteItems ?: 0),
                        )
                    }
                }

                Spacer(Modifier.height(18.dp))
                SectionLabel(
                    text = stringResource(R.string.sidebar_cache_title),
                    modifier = Modifier.padding(start = 8.dp, bottom = 8.dp),
                )
                FfCard(
                    modifier = Modifier.fillMaxWidth(),
                    color = colors.surfaceInset,
                    borderColor = colors.cardBorder,
                    elevation = 0.dp,
                ) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(12.dp),
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = stringResource(R.string.sidebar_cache_resource_label),
                                style = FullfoldTheme.type.caption,
                                color = colors.textSecondary,
                                modifier = Modifier.weight(1f),
                            )
                            Text(
                                text = formatBytes(cacheBytes),
                                style = FullfoldTheme.type.label,
                                color = colors.textPrimary,
                            )
                        }
                        Spacer(Modifier.height(8.dp))
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(5.dp)
                                .clip(radii.capsuleShape)
                                .background(colors.progressTrack),
                        ) {
                            if (cacheFraction > 0f) {
                                Box(
                                    modifier = Modifier
                                        .fillMaxWidth(cacheFraction)
                                        .fillMaxHeight()
                                        .clip(radii.capsuleShape)
                                        .background(colors.accent),
                                )
                            }
                        }
                        Spacer(Modifier.height(8.dp))
                        Text(
                            text = stringResource(R.string.sidebar_cache_hint),
                            style = FullfoldTheme.type.caption,
                            color = colors.textTertiary,
                        )
                    }
                }
                Spacer(Modifier.height(18.dp))
            }

            FfHorizontalDivider()
            Spacer(Modifier.height(12.dp))
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    modifier = Modifier
                        .size(8.dp)
                        .clip(CircleShape)
                        .background(colors.textTertiary),
                )
                Spacer(Modifier.width(9.dp))
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = stringResource(R.string.sidebar_sync_title),
                        style = FullfoldTheme.type.caption,
                        color = colors.textSecondary,
                    )
                    Spacer(Modifier.height(1.dp))
                    Text(
                        text = stringResource(R.string.sidebar_sync_unlinked),
                        style = FullfoldTheme.type.label,
                        color = colors.textPrimary,
                        maxLines = 1,
                    )
                }
                Icon(
                    imageVector = Lucide.Cloud,
                    contentDescription = null,
                    tint = colors.textTertiary,
                    modifier = Modifier.size(16.dp),
                )
            }
            Spacer(Modifier.height(12.dp))
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = stringResource(R.string.sidebar_version, BuildConfig.VERSION_NAME),
                    style = FullfoldTheme.type.caption,
                    color = colors.textTertiary,
                    modifier = Modifier.weight(1f),
                    maxLines = 1,
                )
                ReadOnlyBadge()
            }
            Spacer(Modifier.height(14.dp))
        }
    }
}

@Composable
private fun SidebarNavItem(
    tab: AppTab,
    selected: Boolean,
    onClick: () -> Unit,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val background by animateColorAsState(
        targetValue = if (selected) colors.accentSoft else Color.Transparent,
        label = "sidebarNavBackground",
    )
    val foreground by animateColorAsState(
        targetValue = if (selected) colors.accentStrong else colors.textSecondary,
        label = "sidebarNavForeground",
    )
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(42.dp)
            .clip(radii.controlShape)
            .background(background)
            .selectable(
                selected = selected,
                role = Role.Tab,
                onClick = onClick,
            )
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            imageVector = tab.icon(),
            contentDescription = null,
            tint = if (selected) colors.accent else foreground,
            modifier = Modifier.size(19.dp),
        )
        Spacer(Modifier.width(10.dp))
        Text(
            text = tab.label(),
            style = FullfoldTheme.type.label.copy(
                fontSize = 14.sp,
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
            ),
            color = foreground,
            maxLines = 1,
        )
    }
}

@Composable
private fun SidebarStatRow(
    icon: ImageVector,
    label: String,
    value: String,
) {
    val colors = FullfoldTheme.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = colors.textTertiary,
            modifier = Modifier.size(15.dp),
        )
        Spacer(Modifier.width(8.dp))
        Text(
            text = label,
            style = FullfoldTheme.type.label,
            color = colors.textSecondary,
            modifier = Modifier.weight(1f),
        )
        Text(
            text = value,
            style = FullfoldTheme.type.label,
            color = colors.textPrimary,
        )
    }
}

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
                    verticalArrangement = androidx.compose.foundation.layout.Arrangement.Center,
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
