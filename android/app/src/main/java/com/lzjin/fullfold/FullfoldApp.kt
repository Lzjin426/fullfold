package com.lzjin.fullfold

import android.app.Activity
import android.os.Build
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Scaffold
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import androidx.lifecycle.viewmodel.compose.viewModel
import com.lzjin.fullfold.ui.BottomNavBar
import com.lzjin.fullfold.ui.ClipsScreen
import com.lzjin.fullfold.ui.GalleryScreen
import com.lzjin.fullfold.ui.ImageViewerScreen
import com.lzjin.fullfold.ui.ReaderScreen
import com.lzjin.fullfold.ui.SearchScreen
import com.lzjin.fullfold.ui.SettingsScreen
import com.lzjin.fullfold.ui.Sidebar
import com.lzjin.fullfold.ui.WideLayoutBreakpoint
import com.lzjin.fullfold.ui.theme.FullfoldTheme

@OptIn(ExperimentalComposeUiApi::class)
@Composable
fun FullfoldApp(viewModel: MainViewModel = viewModel()) {
    val darkTheme = isSystemInDarkTheme()
    FullfoldTheme(darkTheme = darkTheme) {
        val colors = FullfoldTheme.colors
        val selectedTab by viewModel.selectedTab.collectAsState()
        val overlay by viewModel.overlay.collectAsState()
        val galleryFilter by viewModel.galleryFilter.collectAsState()
        val galleryItems by viewModel.galleryItems.collectAsState()
        val galleryStats by viewModel.galleryStats.collectAsState()
        val meta by viewModel.meta.collectAsState()
        val clips by viewModel.clips.collectAsState()
        val searchState by viewModel.searchState.collectAsState()
        val cacheCleared by viewModel.cacheCleared.collectAsState()

        val keyboardController = LocalSoftwareKeyboardController.current
        val focusManager = LocalFocusManager.current
        val stateHolder = rememberSaveableStateHolder()

        // 沉浸看图始终为深色底，系统栏图标保持浅色；其余页面跟随系统深浅色。
        SystemBarsEffect(lightIcons = darkTheme || overlay is OverlayRoute.Viewer)

        LaunchedEffect(overlay) {
            if (overlay != null) {
                keyboardController?.hide()
                focusManager.clearFocus()
            }
        }

        BackHandler(enabled = overlay != null || selectedTab != AppTab.GALLERY) {
            viewModel.handleBack()
        }

        BoxWithConstraints(
            modifier = Modifier
                .fillMaxSize()
                .background(colors.background),
        ) {
            val wideLayout = maxWidth >= WideLayoutBreakpoint

            val currentOverlay = overlay
            if (currentOverlay != null) {
                when (currentOverlay) {
                    is OverlayRoute.Viewer -> ImageViewerScreen(
                        route = currentOverlay,
                        viewModel = viewModel,
                        onBack = viewModel::closeOverlay,
                    )

                    is OverlayRoute.Reader -> ReaderScreen(
                        clipId = currentOverlay.clipId,
                        viewModel = viewModel,
                        onBack = viewModel::closeOverlay,
                    )
                }
            } else if (wideLayout) {
                Row(modifier = Modifier.fillMaxSize()) {
                    Sidebar(
                        selectedTab = selectedTab,
                        onSelectTab = viewModel::selectTab,
                        stats = galleryStats,
                        meta = meta,
                    )
                    Box(
                        modifier = Modifier
                            .width(1.dp)
                            .fillMaxHeight()
                            .background(colors.border),
                    )
                    Box(
                        modifier = Modifier
                            .weight(1f)
                            .fillMaxHeight()
                            .navigationBarsPadding(),
                    ) {
                        TabContent(
                            stateHolder = stateHolder,
                            tab = selectedTab,
                            viewModel = viewModel,
                            darkTheme = darkTheme,
                            galleryFilter = galleryFilter,
                            galleryItems = galleryItems,
                            galleryStats = galleryStats,
                            meta = meta,
                            clips = clips,
                            searchState = searchState,
                            cacheCleared = cacheCleared,
                        )
                    }
                }
            } else {
                Scaffold(
                    modifier = Modifier.fillMaxSize(),
                    containerColor = colors.background,
                    contentColor = colors.textPrimary,
                    contentWindowInsets = WindowInsets(0, 0, 0, 0),
                    bottomBar = {
                        BottomNavBar(
                            selectedTab = selectedTab,
                            onSelectTab = viewModel::selectTab,
                        )
                    },
                ) { innerPadding ->
                    Box(
                        modifier = Modifier
                            .fillMaxSize()
                            .padding(innerPadding),
                    ) {
                        TabContent(
                            stateHolder = stateHolder,
                            tab = selectedTab,
                            viewModel = viewModel,
                            darkTheme = darkTheme,
                            galleryFilter = galleryFilter,
                            galleryItems = galleryItems,
                            galleryStats = galleryStats,
                            meta = meta,
                            clips = clips,
                            searchState = searchState,
                            cacheCleared = cacheCleared,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun TabContent(
    stateHolder: androidx.compose.runtime.saveable.SaveableStateHolder,
    tab: AppTab,
    viewModel: MainViewModel,
    darkTheme: Boolean,
    galleryFilter: com.lzjin.fullfold.data.GalleryFilter,
    galleryItems: List<com.lzjin.fullfold.data.GalleryItem>?,
    galleryStats: com.lzjin.fullfold.data.GalleryStats?,
    meta: com.lzjin.fullfold.data.LibraryMeta?,
    clips: List<com.lzjin.fullfold.data.ClipSummary>?,
    searchState: SearchUiState,
    cacheCleared: Boolean,
) {
    stateHolder.SaveableStateProvider(tab.name) {
        when (tab) {
            AppTab.GALLERY -> GalleryScreen(
                items = galleryItems,
                stats = galleryStats,
                meta = meta,
                filter = galleryFilter,
                onSelectAll = viewModel::selectAllGallery,
                onToggleFavorites = viewModel::toggleFavoritesFilter,
                onToggleFolder = viewModel::toggleGalleryFolder,
                onToggleTag = viewModel::toggleGalleryTag,
                onClearTags = viewModel::clearGalleryTags,
                onClearFilter = viewModel::clearGalleryFilter,
                onOpenItem = viewModel::openViewer,
            )

            AppTab.CLIPS -> ClipsScreen(
                clips = clips,
                onOpenClip = viewModel::openReader,
            )

            AppTab.SEARCH -> SearchScreen(
                state = searchState,
                onQueryChange = viewModel::updateSearchQuery,
                onScopeChange = viewModel::updateSearchScope,
                onClearSearch = viewModel::clearSearch,
                onOpenGalleryResults = viewModel::openViewer,
                onOpenClip = viewModel::openReader,
            )

            AppTab.SETTINGS -> SettingsScreen(
                darkTheme = darkTheme,
                meta = meta,
                cacheCleared = cacheCleared,
                onClearCache = viewModel::clearDemoCache,
            )
        }
    }
}

@Composable
private fun SystemBarsEffect(lightIcons: Boolean) {
    val view = LocalView.current
    if (!view.isInEditMode) {
        SideEffect {
            val window = (view.context as? Activity)?.window ?: return@SideEffect
            WindowCompat.getInsetsController(window, view).apply {
                isAppearanceLightStatusBars = !lightIcons
                isAppearanceLightNavigationBars = !lightIcons
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                window.isNavigationBarContrastEnforced = false
            }
        }
    }
}
