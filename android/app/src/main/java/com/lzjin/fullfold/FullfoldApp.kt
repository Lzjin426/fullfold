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
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.SaveableStateHolder
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import androidx.lifecycle.viewmodel.compose.viewModel
import com.lzjin.fullfold.data.ClipFilter
import com.lzjin.fullfold.data.ClipSummary
import com.lzjin.fullfold.data.CloudProvider
import com.lzjin.fullfold.data.CloudSyncState
import com.lzjin.fullfold.data.GalleryFilter
import com.lzjin.fullfold.data.GalleryItem
import com.lzjin.fullfold.data.LibraryMeta
import com.lzjin.fullfold.data.cache.CacheStats
import com.lzjin.fullfold.data.remote.RemoteRepoState
import com.lzjin.fullfold.data.update.UpdateUiState
import com.lzjin.fullfold.ui.BottomNavBar
import com.lzjin.fullfold.ui.ClipsScreen
import com.lzjin.fullfold.ui.GalleryScreen
import com.lzjin.fullfold.ui.ImageViewerScreen
import com.lzjin.fullfold.ui.ReaderPane
import com.lzjin.fullfold.ui.ReaderScreen
import com.lzjin.fullfold.ui.SearchScreen
import com.lzjin.fullfold.ui.SettingsScreen
import com.lzjin.fullfold.ui.Sidebar
import com.lzjin.fullfold.ui.WideLayoutBreakpoint
import com.lzjin.fullfold.ui.components.LocalRemotePreviewProvider
import com.lzjin.fullfold.ui.ffi.FfiReadOnlyScreen
import com.lzjin.fullfold.ui.sync.ChooseStorageScreen
import com.lzjin.fullfold.ui.sync.CloudflareDeployScreen
import com.lzjin.fullfold.ui.sync.ConnectWelcomeScreen
import com.lzjin.fullfold.ui.sync.DisconnectConfirmScreen
import com.lzjin.fullfold.ui.sync.FirstSyncScreen
import com.lzjin.fullfold.ui.sync.ProviderFormScreen
import com.lzjin.fullfold.ui.theme.FullfoldTheme

@OptIn(ExperimentalComposeUiApi::class)
@Composable
fun FullfoldApp(viewModel: MainViewModel = viewModel()) {
    val darkTheme = isSystemInDarkTheme()
    FullfoldTheme(darkTheme = darkTheme) {
        val colors = FullfoldTheme.colors
        val selectedTab by viewModel.selectedTab.collectAsState()
        val overlay by viewModel.overlay.collectAsState()
        val meta by viewModel.meta.collectAsState()
        val galleryFilter by viewModel.galleryFilter.collectAsState()
        val galleryState by viewModel.gallery.collectAsState()
        val clipsFilter by viewModel.clipsFilter.collectAsState()
        val clipsState by viewModel.clips.collectAsState()
        val selectedClipId by viewModel.selectedClipId.collectAsState()
        val searchState by viewModel.searchState.collectAsState()
        val cacheCleared by viewModel.cacheCleared.collectAsState()
        val cacheStats by viewModel.cacheStats.collectAsState()
        val demoEmptyPreview by viewModel.demoEmptyPreview.collectAsState()
        val syncState by viewModel.cloudSyncState.collectAsState()
        val ffiState by viewModel.ffiReadOnlyState.collectAsState()
        val remoteState by viewModel.remoteState.collectAsState()
        val updateState by viewModel.updateState.collectAsState()
        val remotePreviewProvider: suspend (String) -> ByteArray? = remember(viewModel) {
            { uri -> viewModel.loadRemotePreview(uri) }
        }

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

        // 默认落地页为剪藏；从其他一级页返回剪藏，在剪藏根页交还系统。
        BackHandler(enabled = overlay != null || selectedTab != AppTab.CLIPS) {
            viewModel.handleBack()
        }

        BoxWithConstraints(
            modifier = Modifier
                .fillMaxSize()
                .background(colors.background),
        ) {
            val wideLayout = maxWidth >= WideLayoutBreakpoint

            CompositionLocalProvider(LocalRemotePreviewProvider provides remotePreviewProvider) {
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

                    is OverlayRoute.ConnectWelcome -> ConnectWelcomeScreen(
                        onBack = viewModel::closeOverlay,
                        onConnect = viewModel::openChooseStorage,
                    )

                    is OverlayRoute.ChooseStorage -> ChooseStorageScreen(
                        connected = syncState.isConnected,
                        onBack = viewModel::handleBack,
                        onSelectProvider = viewModel::openProviderForm,
                    )

                    is OverlayRoute.ProviderForm -> ProviderFormScreen(
                        provider = currentOverlay.provider,
                        updatingCredentials = currentOverlay.updatingCredentials,
                        onBack = viewModel::handleBack,
                        onOpenDeploy = if (currentOverlay.provider == CloudProvider.CLOUDFLARE) {
                            viewModel::openCloudflareDeploy
                        } else {
                            null
                        },
                        onSave = {
                            if (currentOverlay.updatingCredentials) {
                                viewModel.completeCredentialUpdate(currentOverlay.provider)
                            } else {
                                viewModel.connectProvider(currentOverlay.provider)
                            }
                        },
                    )

                    is OverlayRoute.CloudflareDeploy -> CloudflareDeployScreen(
                        syncState = syncState,
                        onBack = viewModel::handleBack,
                        onStart = viewModel::startDeploy,
                        onPause = viewModel::pauseDeploy,
                        onResume = viewModel::resumeDeploy,
                        onRetry = viewModel::retryDeploy,
                        onSetSimulateFailure = viewModel::setDeploySimulateFailure,
                        onExit = viewModel::exitDeploy,
                        onPairAndSync = viewModel::pairCloudflareAndSync,
                    )

                    is OverlayRoute.FirstSync -> FirstSyncScreen(
                        syncState = syncState,
                        onBack = { viewModel.leaveFirstSync(openGallery = false) },
                        onLeave = viewModel::leaveFirstSync,
                    )

                    is OverlayRoute.DisconnectConfirm -> DisconnectConfirmScreen(
                        onBack = viewModel::closeOverlay,
                        onCancel = viewModel::closeOverlay,
                        onConfirm = viewModel::confirmDisconnect,
                    )

                    is OverlayRoute.FfiReadOnly -> FfiReadOnlyScreen(
                        state = ffiState,
                        onBack = viewModel::closeFfiReadOnly,
                        onReadCatalog = viewModel::ffiReadCatalog,
                        onLoadNext = viewModel::ffiLoadNextPage,
                        onSelectItem = viewModel::ffiSelectItem,
                        onOpenMedia = viewModel::ffiOpenMedia,
                        onTimeoutTest = viewModel::ffiTimeoutTest,
                        onCancelTest = viewModel::ffiCancelTest,
                        onErrorTest = viewModel::ffiErrorTest,
                        onClearLog = viewModel::ffiClearLog,
                    )
                }
            } else if (wideLayout) {
                Row(modifier = Modifier.fillMaxSize()) {
                    Sidebar(
                        selectedTab = selectedTab,
                        onSelectTab = viewModel::selectTab,
                        meta = meta,
                        galleryFilter = galleryFilter,
                        clipsFilter = clipsFilter,
                        onGallerySelect = viewModel::selectGalleryFilter,
                        onClipSelect = viewModel::selectClipFilter,
                        searchState = searchState,
                        onSearchScopeChange = viewModel::updateSearchScope,
                        onSearchSuggestion = viewModel::searchFromSuggestion,
                        remoteState = remoteState,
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
                            wideLayout = true,
                            tab = selectedTab,
                            viewModel = viewModel,
                            darkTheme = darkTheme,
                            meta = meta,
                            galleryFilter = galleryFilter,
                            galleryState = galleryState,
                            clipsFilter = clipsFilter,
                            clipsState = clipsState,
                            selectedClipId = selectedClipId,
                            searchState = searchState,
                            cacheCleared = cacheCleared,
                            cacheStats = cacheStats,
                            demoEmptyPreview = demoEmptyPreview,
                            syncState = syncState,
                            remoteState = remoteState,
                            updateState = updateState,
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
                            wideLayout = false,
                            tab = selectedTab,
                            viewModel = viewModel,
                            darkTheme = darkTheme,
                            meta = meta,
                            galleryFilter = galleryFilter,
                            galleryState = galleryState,
                            clipsFilter = clipsFilter,
                            clipsState = clipsState,
                            selectedClipId = selectedClipId,
                            searchState = searchState,
                            cacheCleared = cacheCleared,
                            cacheStats = cacheStats,
                            demoEmptyPreview = demoEmptyPreview,
                            syncState = syncState,
                            remoteState = remoteState,
                            updateState = updateState,
                        )
                    }
                }
            }
            }
        }
    }
}

@Composable
private fun TabContent(
    stateHolder: SaveableStateHolder,
    wideLayout: Boolean,
    tab: AppTab,
    viewModel: MainViewModel,
    darkTheme: Boolean,
    meta: LibraryMeta?,
    galleryFilter: GalleryFilter,
    galleryState: PagedListState<GalleryItem>,
    clipsFilter: ClipFilter,
    clipsState: PagedListState<ClipSummary>,
    selectedClipId: String?,
    searchState: SearchUiState,
    cacheCleared: Boolean,
    cacheStats: CacheStats?,
    demoEmptyPreview: DemoEmptyPreview,
    syncState: CloudSyncState,
    remoteState: RemoteRepoState,
    updateState: UpdateUiState,
) {
    stateHolder.SaveableStateProvider(tab.name) {
        when (tab) {
            AppTab.CLIPS -> ClipsScreen(
                wideLayout = wideLayout,
                syncState = syncState,
                remoteState = remoteState,
                state = clipsState,
                meta = meta,
                filter = clipsFilter,
                selectedClipId = selectedClipId,
                onSelectFilter = viewModel::selectClipFilter,
                onLoadMore = viewModel::loadMoreClips,
                onOpenClip = viewModel::openReader,
                onSelectClip = viewModel::selectClip,
                onOpenSearch = { viewModel.selectTab(AppTab.SEARCH) },
                reader = { clipId ->
                    ReaderPane(
                        clipId = clipId,
                        viewModel = viewModel,
                        onBack = null,
                    )
                },
            )

            AppTab.GALLERY -> GalleryScreen(
                wideLayout = wideLayout,
                syncState = syncState,
                remoteState = remoteState,
                state = galleryState,
                meta = meta,
                filter = galleryFilter,
                onSelectFilter = viewModel::selectGalleryFilter,
                onLoadMore = viewModel::loadMoreGallery,
                onOpenItem = viewModel::openViewer,
                onOpenSearch = { viewModel.selectTab(AppTab.SEARCH) },
            )

            AppTab.SEARCH -> SearchScreen(
                wideLayout = wideLayout,
                syncState = syncState,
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
                cacheStats = cacheStats,
                syncState = syncState,
                remoteState = remoteState,
                updateState = updateState,
                demoEmptyPreview = demoEmptyPreview,
                onClearCache = viewModel::clearDemoCache,
                onSetDemoEmptyPreview = viewModel::setDemoEmptyPreview,
                onConnectCloud = viewModel::openConnectWelcome,
                onChangeStorage = viewModel::openChangeStorage,
                onDisconnect = viewModel::openDisconnectConfirm,
                onSyncNow = viewModel::syncNow,
                onRecheck = viewModel::recheckSync,
                onUpdateCredentials = viewModel::openCredentialUpdate,
                onSetDemoStatus = viewModel::setDemoSyncStatus,
                onOpenFfiReadOnly = viewModel::openFfiReadOnly,
                onRemoteConnect = viewModel::remoteConnect,
                onRemoteDisconnect = viewModel::remoteDisconnect,
                onRemoteRefresh = viewModel::remoteRefresh,
                onRemoteCancel = viewModel::remoteCancel,
                onUpdateCheck = viewModel::updateCheck,
                onUpdateDownload = viewModel::updateDownload,
                onUpdateCancelDownload = viewModel::updateCancelDownload,
                onUpdateInstall = viewModel::updateInstall,
                onUpdateOpenPermissionSettings = viewModel::updateOpenPermissionSettings,
                onUpdateResumed = viewModel::updateOnResumed,
                onUpdatePageLeft = viewModel::updateOnPageLeft,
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
