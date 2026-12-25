//! Main-window coordination.
use crate::*;

impl AppView { pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let bg = crate::app::reader_popout_ops::start_bg_for_pending_popout();
        let settings = settings::load();
        crate::motion::set_ui_motion_enabled(settings.ui_motion);
        crate::keymap::sync_global_overrides(&settings.shortcut_overrides);
        // 首帧前锁定界面语言：devtools 的 `lang=` 仅调试覆盖，其余按用户持久化偏好解析。
        let lang_pref = {
            #[cfg(feature = "devtools")]
            {
                devtools::startup_value("lang").unwrap_or_else(|| settings.language.clone())
            }
            #[cfg(not(feature = "devtools"))]
            {
                let _ = &settings;
                settings.language.clone()
            }
        };
        crate::i18n::apply_pref(&lang_pref);
        crate::platform::app_menu::refresh(cx); // 语言就绪后刷新 macOS 顶部应用菜单
        // 启动提示要在桥启动前就能判定：先读上次会话按浏览器记录（只含版本与时间）。
        let extension_reports = extension_version::load_reports();
        // 「透明玻璃效果」用户开关：在主题/首帧之前生效，palette 的玻璃函数统一读取它。
        crate::palette::set_translucent_glass(settings.translucent_glass);
        let fake = std::env::var("FULLFOLD_FAKE").ok().as_deref() == Some("1");
        let demo_lib = std::env::var("FULLFOLD_DEMO_LIB")
            .ok()
            .filter(|v| !v.trim().is_empty());
        let showcase_scene = std::env::var("FULLFOLD_SHOWCASE_SCENE")
            .ok()
            .filter(|v| !v.trim().is_empty());
        let is_demo = fake || demo_lib.is_some();
        #[cfg(feature = "devtools")]
        let dev_theme = devtools::startup_theme();
        #[cfg(not(feature = "devtools"))]
        let dev_theme: Option<ThemePref> = None;
        let theme_pref = dev_theme
            .or_else(|| {
                std::env::var("FULLFOLD_THEME")
                    .ok()
                    .map(|t| ThemePref::from_str(&t))
            })
            .unwrap_or_else(|| ThemePref::from_str(&settings.theme));
        apply_theme(theme_pref, cx);
        let palette = resolve_palette(theme_pref, cx);
        #[cfg(feature = "devtools")]
        let dev_space = devtools::startup_space();
        #[cfg(not(feature = "devtools"))]
        let dev_space: Option<AppSpace> = None;
        let space = dev_space.unwrap_or_else(|| match showcase_scene.as_deref() {
            Some("gallery") => AppSpace::Gallery,
            Some("clips" | "settings") => AppSpace::Clips,
            _ => AppSpace::from_str(&settings.space),
        });
        let mut inspector_state = inspector_pref::InspectorState::for_space(
            settings.gallery_inspector_open,
            settings.clips_inspector_open,
            space,
        );
        inspector_state.set_width(settings.inspector_width as f32);
        let view_mode = ViewMode::from_str(&settings.view_mode);
        let tile_scale = if showcase_scene.is_some() {
            230.0
        } else {
            (settings.tile_scale as f32).clamp(140.0, 360.0)
        };
        let sidebar_w = if showcase_scene.is_some() {
            SIDEBAR_W
        } else {
            (settings.sidebar_width as f32).clamp(SIDEBAR_MIN_W, SIDEBAR_MAX_W)
        };
        let clip_feed_w = if showcase_scene.is_some() {
            326.0
        } else {
            (settings.clip_feed_width as f32).clamp(CLIP_FEED_MIN_W, CLIP_FEED_MAX_W)
        };
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("搜索标题、备注、标签、文件名…")));
        let (apple_zoom_slider, apple_zoom_sub) = super::apple_zoom::init(cx, tile_scale);
        let mut subs = vec![apple_zoom_sub];
        subs.push(cx.subscribe_in(&search, window, {
            let search = search.clone();
            move |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let next = search.read(cx).value().to_string();
                    if next != this.navigation.search_text {
                        this.navigation.search_text = next;
                        this.navigation.search_dirty_at = Some(Instant::now());
                        // 去抖后再查询：连续击键只发最后一拍，芯片点击等显式动作不等去抖。
                        this.navigation.search_debounce_at = Some(Instant::now());
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } => {
                    // IME 组字候选确认：根捕获层已标记，绝不提交查询或收起搜索条。
                    if crate::app::key_scope::ime_press_enter_blocked(&this.window_controls.ime_key_consumed) { return; }
                    if this.navigation.search_debounce_at.take().is_some() {
                        this.request_query(true);
                    }
                    if this.navigation.search_dirty_at.take().is_some() {
                        this.hist_push();
                    }
                    this.dismiss_search_bar(window, cx);
                }
                InputEvent::Focus => this.navigation.search_focused = true,
                InputEvent::Blur => this.navigation.search_focused = false,
            }
        }));

        let clip_search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(crate::i18n::t("按文章、作者、网站查找剪藏配图…"))
        });
        subs.push(cx.observe(&clip_search, |this, input, cx| {
            let next = input.read(cx).value().to_string();
            if next != this.clip_images.query {
                this.clip_images.query = next;
                let removed = this.prune_hidden_clip_selection();
                if removed > 0 {
                    this.show_notice(crate::i18n::tf(
                        "已清除 {count} 张不在当前筛选内的选择",
                        &[("count", format!("{removed}"))],
                    ));
                }
                cx.notify();
            }
        }));

        let shortcut_search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::t("搜索操作或按键…"))
        });
        // 速查卡搜索用「观察输入实体」而不是 Change 事件：部分输入路径（逐键、IME、
        // 程序化 set_value）不会派发 Change，但每次文本变化都会通知实体本身。
        subs.push(cx.observe(&shortcut_search, |this, input, cx| {
            let next = input.read(cx).value().to_string();
            if next != this.window_controls.shortcut_query {
                this.window_controls.shortcut_query = next;
                cx.notify();
            }
        }));

        #[cfg(feature = "devtools")]
        let demo_update = demo_update_state();
        #[cfg(not(feature = "devtools"))]
        let demo_update: Option<update::State> = None;
        let demo_update_active = demo_update.is_some();
        // 设置弹窗与阅读器排版分段滑块的初始相位与当前偏好一致（不播动画）。
        let (seg_theme, seg_space, seg_lh, seg_rw) = ui::settings_modal::settings_seg_phases(
            theme_pref,
            space,
            settings.reader_line_height,
            &settings.reader_width,
        );
        let seg_font = ui::settings_modal::reader_font_phase(&settings.reader_font);
        let seg_proxy = ui::settings_modal::proxy_mode_phase(
            fullfold_core::net::ProxyMode::from_setting(&settings.proxy_mode),
        );
        // 网页演示若在官网首屏加载时已滚出视口，首帧即按离屏休眠处理。
        #[cfg(target_family = "wasm")]
        let web_demo_visible = crate::web::demo_visible();
        #[cfg(not(target_family = "wasm"))]
        let web_demo_visible = true;
        #[cfg(not(target_family = "wasm"))]
        let initial_pending_crash = crash_report::take_pending();
        #[cfg(target_family = "wasm")]
        let initial_pending_crash = None;
        let mut app = Self {
            palette,
            theme_pref,
            bg,
            is_fake: is_demo,
            fake_backend: fake,
            #[cfg(all(fullfold_dev_edition, not(target_family = "wasm")))]
            controls_gallery: ui::controls_gallery::Gallery::start(fake, window, cx),
            web_demo_visible,
            showcase_scene: showcase_scene.clone(),
            lib: None,
            welcome: None, onboarding_switch: Default::default(),
            library: state::library::LibraryState {
            thumbs: ThumbCache::default(),
            image_cache: cx.new(|_| image_cache::BudgetedImageCache::new(image_cache::IMAGE_BUDGET_BYTES)),
            reader_image_cache: cx.new(|_| image_cache::BudgetedImageCache::with_limits(image_cache::READER_IMAGE_BUDGET_BYTES, image_cache::READER_IMAGE_ENTRY_CAP)),
            pending_image_releases: Vec::new(), deferred_image_releases: Vec::new(),
            pending_backdrop_releases: Vec::new(),
            orig_cache: HashMap::new(),
            orig_pending: HashSet::new(),
            orig_failed: HashMap::new(),
            cold_shrink: state::library::ColdShrinkState::new(), library_generation: 1,
            image_surface: Default::default(), gallery_protected_paths: Default::default(), gallery_frame_paths: Vec::new(),
            gallery_protection_dirty: false,
            },
            space,
            clip_focus_mode: false,
            clip_reader: None,
            annotation_drafts: ui::reader_pane::annotations::drafts::AnnotationDraftStore::default(),
            translation: state::translation::TranslationState::new(),
            #[cfg(not(target_family = "wasm"))]
            cloud_sync: state::cloud_sync::CloudSyncState::new(),
            image_adopt_flow: crate::image_adopt::AdoptFlowState::default(),
            rating_flow: crate::app::rating::RatingFlowState::default(),
            clip_images: state::clip_images::ClipImagesState {
                search: Some(clip_search.clone()),
                ..Default::default()
            },
            snapshot_webview: snapshot_webview::SnapshotHost::new(),
            quiet_integration: state::quiet_integration::QuietIntegrationState::new(),
            migration: state::migration::MigrationState::new(),
            navigation: state::nav_filter::NavFilterState {
            nav: NavSel::All, sort: settings.sort_value(), view_mode, tile_scale,
            popup: None,
            popup_anchor_left: false,
            popup_anchor: None,
            popup_anim: Tween::new(0.0),
            context_menu: None, context_menu_parent: None, context_menu_focus_restore: false,
            inline_folder: None, inspector_popover: None, icon_picker: None,
            typo_anchor_x: None,
            reader_typo_right_inset: 0.0,
            reader_more_right_inset: 0.0,
            tile_rects: Default::default(),
            tag_batch_seq: 0, pending_tag_batch: Vec::new(), failed_tag_batches: Vec::new(), failed_external_tag_batches: Vec::new(), pending_folder_undo: None,
            filter_picker: state::nav_filter::FilterPickerState::default(),
            search,
            search_focused: false,
            search_text: String::new(),
            search_open: false,
            search_dirty_at: None,
            search_debounce_at: None,
            last_query_text: String::new(),
            conds: Conditions::default(),
            hist: Vec::new(),
            hist_ix: 0,
            landing_pending: false,
            tags_expanded: false,
            collapsed_folders: HashSet::new(),
            search_panel: None,
            pending_panel_open: None, pending_panel_find: None, pending_panel_highlight: None,
            panel_recents: Vec::new(), panel_recent_opened: Vec::new(), panel_move_pending: None, last_search_return: None,
            quick_jump: None, quick_jump_recents: state::quick_jump::load_persisted(),
            quick_jump_destinations: state::quick_jump::QuickJumpDestinationState::default(),
            },
            external_search: state::external_search::ExternalSearchState::default(),
            collection: state::collection::CollectionState {
            items: Rc::new(Vec::new()), base_items: Rc::new(Vec::new()), base_total: 0,
            rows: Rc::new(Vec::new()), total: 0, counts: Counts::default(),
            tags: Vec::new(), base_tags: Vec::new(),
            external_tag_counts: HashMap::new(), tag_counts_generation: 0,
            folders: Vec::new(), selection: Vec::new(),
            anchor_ix: None, sel_item: None, sel_items: Vec::new(),
            hovered_gallery_item: None, space_hold_opened_at: None,
            list_handle: VirtualListScrollHandle::new(),
            marquee: None, marquee_anchor: None,
            layout_sig: (255, 0, 0, 0, false),
            mason: Rc::new(Vec::new()), mason_bands: Rc::new(Vec::new()), mason_h: 0.0,
            cols: 4, tile_w: 210.0, avail_w: 900.0, content_w: 932.0,
            reset_scroll_pending: false, scroll_memory: HashMap::new(),
            pending_scroll_restore: None, layout_items: Rc::new(Vec::new()),
            space_lists: HashMap::new(), query_key: String::new(), applied_query_key: String::new(),
            applied_query_gen: 0, scroll_restore_query_gen: None,
            },
            chrome: state::chrome::ChromeState {
            sidebar_w,
            clip_feed_w,
            pane_drag: None,
            sidebar_spring: Spring::new(if settings.sidebar_collapsed { 0.0 } else { sidebar_w }),
            inspector_spring: Spring::new(inspector_state.target_width()),
            sidebar_collapsed: settings.sidebar_collapsed,
            inspector_state,
            },
            #[cfg(feature = "devtools")]
            devtools_hub: devtools::DevHub::default(),
            #[cfg(feature = "devtools")]
            dev_scale: 1.0,
            #[cfg(feature = "devtools")]
            dev_dirty: false,
            #[cfg(feature = "devtools")]
            dev_toc_scroll_start: None,
            presentation: state::presentation::PresentationState {
            last_frame: Instant::now(),
            hover: HashMap::new(),
            thumb_fade: HashMap::new(),
            thumb_faded: HashSet::new(),
            thumb_displayed_path: HashMap::new(), quiet_card_fade: Default::default(),
            restored_thumb_fade_ptr: None,
            roll_total: RollingNumber::new(0),
            view_fade: Tween::new(1.0),
            space_slide: Tween::new(if space == AppSpace::Clips { 0.0 } else { 1.0 }),
            quiet_hover_tweens: HashMap::new(),
            quiet_enter: None,
            quiet_motion_hold: crate::motion::QuietMotionHold::default(),
            reader_seg_slide: Tween::new(0.0),
            export_target_slide: SegSlide::new(0.0),
            filter_sort_slide: SegSlide::new(0.0),
            snapshot_scroll_frac: 0.0,
            settings_theme_slide: SegSlide::new(seg_theme),
            settings_space_slide: SegSlide::new(seg_space),
            settings_lh_slide: SegSlide::new(seg_lh),
            settings_rw_slide: SegSlide::new(seg_rw),
            settings_font_slide: SegSlide::new(seg_font),
            settings_proxy_slide: SegSlide::new(seg_proxy),
            loading: DelayedLoading::new(),
            card_exit: CardExitTracker::new(),
            deferred_query: None,
            view_gen: 0,
            load_error: None,
            },
            modal: state::modal::ModalState::default(),
            media_notes: state::media_notes::MediaNotesState::new(),
            exit: crate::app::exit_guard::ExitController::new(),
            update_restart: crate::app::update_restart::UpdateRestartFlow::new(),
            quiet: state::quiet::QuietState {
                phase: ui::quiet_gallery_view::QuietGalleryPhase::Hidden,
                root: None,
                pending: false,
                repos: {
                let mut repos = Vec::with_capacity(settings.quiet_repos.len());
                for repo in &settings.quiet_repos {
                    let id = ui::quiet_gallery_view::quiet_repo_id(&repo.path);
                    if repos.iter().any(|r: &ui::quiet_gallery_view::QuietRepo| r.id == id) {
                        continue;
                    }
                    repos.push(ui::quiet_gallery_view::QuietRepo {
                        available: ui::quiet_gallery_view::external_repo_available(
                            repo.kind,
                            &repo.path,
                        ),
                        id,
                        name: crate::ui::quiet_gallery_view::external_repo_display_name(repo.kind, &repo.name),
                        path: repo.path.clone(),
                        color: repo.color.clone(),
                        kind: repo.kind,
                    });
                }
                repos
            },
                repo_counts: state::quiet::persisted_repo_counts(&settings.quiet_repos),
                count_scans_inflight: HashMap::new(),
                loaded_repo: None,
                scan_generation: 0,
                flat: Rc::new(Vec::new()),
                flat_revision: 0,
                repo_picker: None,
                obsidian_picker: None,
                scan_ms: 0,
                cache_used: false,
                scan_cancel: None,
                cancel_auto: false,
                scan_progress: None,
                owners: Rc::new(HashMap::new()),
                memory: HashMap::new(),
                pending_scroll_y: None,
                epoch: 0,
                layout_key: (0, 0, 0, 0),
                masonry: Rc::new(Vec::new()),
                bands: Rc::new(Vec::new()),
                rows: Rc::new(Vec::new()),
                sizes: Rc::new(Vec::new()),
                scroll: VirtualListScrollHandle::new(),
                thumbs: ui::quiet_gallery_view::QuietThumbCache::new(),
                selection: Vec::new(),
                anchor_rel: None,
                hovered: None,
                marquee: None,
                marquee_anchor: None,
                apple: state::quiet::ApplePhotosState::default(),
                external_tags: Default::default(),
                folder_filter: Default::default(),
                pending_reveal: None,
                eagle_folders: None,
            },
            snapshot_preview_focus_pending: false,
            quicklook_backdrop: None,
            reader: None,
            bridge: None,
            bridge_error: None,
            apple_zoom_slider,
            window_controls: state::window_controls::WindowControlsState {
            agent: state::window_controls::AgentUiState::default(), settings_tab: None, settings_language_open: false, #[cfg(not(target_family = "wasm"))] cloud_sync_ui: state::cloud_sync::CloudSyncUiState::new(), #[cfg(not(target_family = "wasm"))] cloud_sync_inputs: None,
            shortcut_query: String::new(), shortcut_search,
            settings_ime_esc_consumed: std::rc::Rc::new(std::cell::Cell::new(false)),
            ime_key_consumed: std::rc::Rc::new(std::cell::Cell::new(false)),
            shortcut_reset_undo: None, shortcut_recording: None, shortcut_conflict: None, shortcut_recording_error: None,
            settings_ext_manage: false, settings_ext_disconnect: None, disconnect_trigger: None, reveal_disconnect: false, settings_conn_manage: None,
            bounds_saved: saved_window_bounds(window, cx), bounds_pending: None, bounds_debounce_active: false,
            },
            pair_connected: false,
            pair_conn_at: None,
            bridge_status: std::sync::Arc::new(std::sync::Mutex::new(
                fullfold_bridge::BridgeStatus::default(),
            )),
            extension_reports,
            article_meta: HashMap::new(),
            article_meta_pending: HashSet::new(),
            video: state::video::VideoState::default(),
            undo_stack: Vec::new(),
            hover_intent: hover_intent::HoverIntent::new(),
            notices: ui::notifications::NoticeCenter::new(),
            pair_prompt: None, pair_prompt_timer: Default::default(), clipboard_prompt: state::clipboard_prompt::ClipboardPromptState::default(),
            interaction: state::interaction::InteractionState {
            tag_picker_open: false,
            folder_picker_open: false,
            editing: None,
            import: None,
            import_hint: None,
            exif_open: false, meta_more_open: false,
            clipboard_hint: None,
            drag_count: 0,
            capture_import_pending: false,
            copy_image_drag: false,
            copy_drag_original: None,
            compare_drag_preview: Default::default(),
            compare_release: None,
            drag_out: None,
            preview_drag_out: None,
            },
            compare_windows: ui::compare_window::CompareWindowRegistry::default(),
            reader_popout: None, popout_windows: Default::default(),
            query_gen: 0,
            query_clear_on_apply: true,
            pending_deleted_folder: None,
            pending_created_tag: None,
            pending_created_tag_scope: ScopeFilter::Clips,
            pending_deleted_tag: None,
            tag_cleanup: Default::default(),
            grid_focus: cx.focus_handle(),
            toolbar_search_focus: cx.focus_handle(),
            collection_focus: cx.focus_handle(),
            sidebar_focus: cx.focus_handle(),
            sidebar_focus_index: 0,
            sidebar_focus_scroll: ScrollHandle::new(),
            reader_find_focus: cx.focus_handle(),
            inspector_focus: cx.focus_handle(),
            inspector_focus_scroll: ScrollHandle::new(),
            dialog_focus: cx.focus_handle(), danger_focus: cx.focus_handle(),
            manage_videos_focus: cx.focus_handle(), video_manager_focus: cx.focus_handle(), video_manager_primary_focus: cx.focus_handle(), video_manager_cancel_focus: cx.focus_handle(), video_manager_danger_focus: cx.focus_handle(), exit_draft_return_focus: cx.focus_handle(), exit_draft_discard_focus: cx.focus_handle(), cloud_history_focus_close: cx.focus_handle(), cloud_history_focus_restore: cx.focus_handle(), cloud_history_focus_list: cx.focus_handle(), cloud_history_reader_focus: cx.focus_handle(), cloud_history_settings_focus: cx.focus_handle(),
            focused_once: false,
            perf_on: std::env::var("FULLFOLD_PERF").is_ok(),
            frame_dts: VecDeque::with_capacity(240),
            frames_since_report: 0,
            updates: state::update::UpdateState::new(demo_update.unwrap_or(update::State::Idle)), feedback: state::feedback::FeedbackState::default(),
            storage_usage: None, storage_pending: false,
            storage: state::storage::StorageUiState::default(),
            crash: state::crash::CrashNoticeState::new(initial_pending_crash),
            quiet_bin_cache: None,
            cli_bin_cache: None,
            proxy_host_input: None, proxy_port_input: None, proxy_input_error: None,
            subscriptions: Vec::new(),
            settings,
            viewport_w: 1280.0,
            viewport_h: 820.0,
            native_glass: native_glass::NativeSidebarGlass::default(),
            quicklook_glass: quicklook_glass::NativeQuicklookBlur::default(),
            apple_live_view: platform::apple_photos::AppleLivePhotoView::new(),
            boot: Instant::now(),
            ready_logged: false,
            #[cfg(any(all(fullfold_dev_edition, not(target_family = "wasm")), feature = "devtools"))]
            dev_samples_state: "",
        }; if let Some(clip_id) = crate::app::reader_popout_ops::take_pending_popout_clip() { app.setup_reader_popout(window, cx, clip_id, subs); return app; }
        #[cfg(not(target_family = "wasm"))]
        crash_report::mark_running(&logging::log_dir());
        // 窗口移动/缩放：只记最新矩形，2s 防抖落盘；拖完静止也能写回最终坐标。
        subs.push(cx.observe_window_bounds(window, |this, window, cx| {
            this.note_window_bounds(window, cx);
        }));
        // 系统外观变化不会自动重新计算 Fullfold 自己的 Palette。
        // 只有选择「跟随系统」时响应，手动浅色 / 深色保持固定。
        subs.push(Self::observe_system_appearance(window, cx));
        // 窗口激活事件：切回前台立即核对当前关联文章。
        // 帧回路（tick_animations）在静止窗口会停转，不能只靠它轮询焦点。
        // 双向同步关闭时窗口激活不再触发任何 Quiet 核对。
        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            // 桌面端：切后台 / 最小化满 30 秒后温和收缩冷图片缓存；回前台立即取消定时。
            this.handle_window_activation_change(window, cx);
            // 窗口失活时鼠标抬起事件可能丢失：兜底结束调色板拖拽，避免卡在拖动态。
            if this.navigation.filter_picker.drag.is_some() {
                this.filter_picker_end_drag(window, cx);
            }
            // 图片查看器：拖拽/手势状态随失活全量清理，回来绝不粘手。
            if !window.is_window_active() {
                // 窗口失活时收不到鼠标 leave：立刻清空唯一悬停气泡，避免残留。
                this.hover_intent.reset();
                this.cancel_viewer_interactions();
                this.cancel_compare_drag(window, cx);
                this.cancel_apple_live_on_blur(cx);
            }
            if window.is_window_active() {
                // 窗口变成 key 可能早于 AppKit 完成整个前台切换。
                cx.spawn(async move |this, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.recheck_apple_photos_on_activation(cx);
                        this.start_external_repo_count_refresh(true);
                    });
                })
                .detach();
            } else {
                cx.notify();
            }
            if crate::state::quiet_integration::QUIET_TWO_WAY_SYNC_ENABLED {
                this.check_quiet_on_focus(window, cx);
            }
        }));
        // `on_app_quit` 在 GPUI shutdown 中执行且已不可取消（仅 200ms 预算），只做即时清理；
        // 媒体标注排空与取消/重试统一在进入这里之前由退出协调器与平台终止钩子完成。
        subs.push(cx.on_app_quit(|this, cx| {
            this.prepare_app_quit(cx);
            this.flush_pending_window_bounds();
            #[cfg(not(target_family = "wasm"))]
            crash_report::end_session(&logging::log_dir());
            async {}
        }));
        app.subscriptions = subs;
        // 关闭窗口前把最终位置/尺寸落盘（最大化/全屏时保留上一次窗口态）。
        // 必须捕获弱引用：gpui-pre-macos 在 close_window 后不会立即清空 should_close_callback，
        // 若捕获强引用 Entity<AppView>，关窗后旧 AppView 无法释放，BridgeHandle 会长期占着 47800 端口。
        {
            let entity = cx.weak_entity();
            window.on_window_should_close(cx, move |window, cx| {
                entity.update(cx, |this, cx| this.prepare_window_close(window, cx)).unwrap_or(true)
            });
        }
        #[cfg(not(target_family = "wasm"))]
        {
            // 上次自动更新落下的结果：安装器拉起的新实例在启动时消费，成功静默、失败带回圆徽与失败轻卡。
            // 开发版永远不参与更新，存在历史标记也不消费，避免误报。
            if !demo_update_active && !edition::current().is_dev() {
                if let Some(outcome) = update_install::consume_pending() {
                    match outcome {
                        update_install::PendingOutcome::Installed { version } => {
                            update_install::clear_install_state();
                            app.updates.status = update::State::Current;
                            app.show_notice(crate::i18n::tf("已更新到 v{version}", &[("version", format!("{}", version))]));
                        }
                        update_install::PendingOutcome::Failed {
                            version,
                            installer,
                            message,
                        } => {
                            // 失败落盘：跨会话保留原因与「重试安装」，并阻止同版本自动重试。
                            update_install::record_install_failure(&version, &installer, &message);
                            app.updates.on_failure(update::State::InstallFailed {
                                version,
                                path: installer,
                                message,
                            });
                            // 记下本次检查时间，避免失败后立刻再次自动下载；手动重试仍可。
                            app.settings.update_checked_at = Some(update::now_secs());
                            app.save_preferences();
                        }
                    }
                } else {
                    // 没有本次安装结果时恢复上次会话落盘的失败 / 待手动安装状态。
                    let persisted = update_install::load_install_state();
                    if let Some(failed) = persisted.failed {
                        app.updates.status = update::State::InstallFailed {
                            version: failed.version,
                            path: failed.installer,
                            message: failed.reason,
                        };
                    } else if let Some(ready) = persisted.ready {
                        // 与运行期检查共用同一恢复判定：已校验的 Windows 安装版 /
                        // macOS `.app` 必须恢复为待确认安装，不再退化为手动 Ready。
                        let can_auto = update_install::plan_is_auto_install(
                            &update_install::plan_for_current_exe(&ready.installer),
                        );
                        if let Some(state) = update_install::state_from_persisted_ready(
                            &ready,
                            ready.installer.is_file(),
                            can_auto,
                        ) {
                            app.updates.status = state;
                        } else {
                            // 安装包已被系统清理：不再展示死入口。
                            update_install::clear_install_state();
                        }
                    }
                }
            }
        }
        // 启动时自动检查更新：10 分钟防抖、离线静默、性能基准模式跳过。
        app.schedule_auto_update_check(cx);
        // 匿名每日使用统计：硬拦截开发版/测试/CI/devtools 等隔离环境，全链路静默。
        crate::telemetry::start_on_launch(app.settings.telemetry_enabled);
        // 浏览器插件版本：任一浏览器落后就安静提示一次（同一批版本只提示一次）。
        app.maybe_show_extension_update_hint();

        // 实况照片原生宿主事件（PhotoKit 加载结果 / 原生播完）：常驻等待，主线程落地状态机。
        app.spawn_apple_live_view_events(window, cx);

        // 内嵌快照里的外链：常驻等待，收到即交给系统浏览器。
        // 不能依赖 tick_animations 轮询——画面静止时 GPUI 不出帧，点击会没有反应。
        let snapshot_links = app.snapshot_webview.external_links();
        cx.spawn(async move |this, cx| {
            while let Ok(url) = snapshot_links.recv().await {
                crate::snapshot_webview::trace(format!("open external {url}"));
                let sent = this.update(cx, |this, _cx| this.bg.send(Job::OpenUrl(url)));
                if sent.is_err() {
                    break;
                }
            }
        })
        .detach();

        // 内嵌快照里的正文图片点击：同样常驻等待，收到即尝试打开单图灯箱。
        // 解析/越权/动图闸门全部在 UI 线程完成，IPC 线程只负责转发原始消息。
        let snapshot_previews = app.snapshot_webview.image_previews();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(message) = snapshot_previews.recv().await {
                // 快照页滚动百分比：记下来供切回纯净阅读时接力位置。
                if let Some(f) = crate::snapshot_webview::parse_scroll_message(&message) {
                    let _ = this.update(cx, |this, _cx| {
                        this.presentation.snapshot_scroll_frac = f;
                    });
                    continue;
                }
                // 快照页内查找命中回报（总数 / 激活下标）：回填查找条计数。
                if let Some(ev) = crate::snapshot_webview::parse_snapshot_find_message(&message) {
                    let alive = this.update(cx, |this, cx| this.apply_snapshot_find_report(ev.query, ev.total, ev.active, cx));
                    if alive.is_err() { break; }
                    continue;
                }
                // 视频播放页全部 IPC（进度 / 实测尺寸 / 音量倍速记忆 / 灯箱 / 右键菜单）。
                if crate::snapshot_webview::parse_video_ipc_message(&message).is_some() {
                    let alive = this.update_in(cx, |this, window, cx| {
                        this.handle_pumped_video_ipc_message(&message, window, cx);
                    });
                    if alive.is_err() { break; }
                    continue;
                }
                // 快照页标注双向同步：DOM 就绪、新建、改样式/颜色/批注、删除、聚焦。
                if let Some(ev) = crate::snapshot_webview::parse_annotation_message(&message) {
                    use crate::snapshot_webview::SnapshotAnnotationMessage as AnnoMsg;
                    let alive = this.update(cx, |this, cx| match ev {
                        AnnoMsg::Ready => {
                            this.snapshot_webview.invalidate_annotations_sync();
                            this.snapshot_webview.invalidate_adopt_sync();
                            cx.notify();
                        }
                        AnnoMsg::Create {
                            quote,
                            prefix,
                            suffix,
                            rel_pos,
                            color,
                            style,
                            note,
                        } => {
                            this.create_highlight_from_snapshot(
                                quote, prefix, suffix, rel_pos, color, style, note, cx,
                            );
                        }
                        AnnoMsg::Update {
                            id,
                            color,
                            style,
                            note,
                        } => {
                            this.apply_snapshot_highlight_update(
                                &id, color, style, note, cx,
                            );
                        }
                        AnnoMsg::Delete { id } => {
                            this.delete_highlight(&id, cx);
                        }
                        AnnoMsg::Undo { item_id } => {
                            this.apply_snapshot_annotation_history(&item_id, false, cx);
                        }
                        AnnoMsg::Redo { item_id } => {
                            this.apply_snapshot_annotation_history(&item_id, true, cx);
                        }
                        AnnoMsg::Focus { id } => {
                            this.focus_annotation_from_snapshot(&id, cx);
                        }
                        AnnoMsg::Open => this.set_reader_annotations_visible(true, cx),
                        AnnoMsg::Close => this.set_reader_annotations_visible(false, cx),
                    });
                    if alive.is_err() { break; }
                    continue;
                }
                // 快照页链接 / 平台按钮：宿主再次校验协议白名单后交系统默认浏览器。
                if let Some(open) =
                    crate::snapshot_webview::parse_open_external_message(&message)
                {
                    crate::snapshot_webview::trace(format!("open external {}", open.url));
                    let alive = this.update(cx, |this, cx| {
                        this.bg.send(Job::OpenUrl(open.url.clone()));
                        if open.fallback {
                            this.show_notice(crate::i18n::t("已在浏览器打开原网页").into());
                        }
                        cx.notify();
                    });
                    if alive.is_err() { break; }
                    continue;
                }
                // 快照页内一次性配图菜单开合状态：只更新诊断态，不触碰遮挡矩阵。
                if let Some(menu_state) =
                    crate::snapshot_webview::parse_snapshot_menu_state_message(&message)
                {
                    let alive = this.update(cx, |this, cx| {
                        this.apply_snapshot_menu_state(menu_state, cx);
                    });
                    if alive.is_err() { break; }
                    continue;
                }
                // 快照页内一次性配图菜单点击：只认本条目真实已存本地配图并走统一入库流程。
                if let Some(adopt) =
                    crate::snapshot_webview::parse_adopt_image_message(&message)
                {
                    let alive = this.update(cx, |this, cx| {
                        this.handle_snapshot_adopt_message(adopt, cx);
                    });
                    if alive.is_err() { break; }
                    continue;
                }
                let Some(src) =
                    crate::snapshot_webview::parse_image_preview_message(&message)
                else {
                    continue;
                };
                crate::snapshot_webview::trace(format!("image preview {src}"));
                let alive = this.update(cx, |this, cx| {
                    if this.open_image_preview(&src) {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        // 后台消息唤醒：列表缩略图/阅读正文等 Job 常在「最后一帧 layout」里发出，
        // 若等下一次鼠标移动才 pump_bg，封面会一直空白、阅读区停在载入态。
        // 常驻监听后台的轻量唤醒信号，收到即重绘并消费消息；空闲时零轮询。
        {
            let wake = app.bg.wake_rx.clone();
            cx.spawn(async move |this: gpui_kit::WeakEntity<AppView>, cx: &mut gpui_kit::AsyncApp| {
                while wake.recv().await.is_ok() {
                    let alive = this
                        .update(cx, |this, cx| {
                            // 官网 iframe 离屏休眠时不重绘：消息留在通道里，
                            // 回屏由可见性消息统一补一帧消费，避免后台空转。
                            if this.web_demo_visible {
                                cx.notify();
                            }
                        })
                        .is_ok();
                    if !alive {
                        break;
                    }
                }
            })
            .detach();
        }

        // 官网首屏 iframe 离屏休眠：IntersectionObserver → postMessage → wasm 导出函数。
        // 只有可见性变化才入队；离屏不销毁任何状态，回屏立即补一帧（零黑屏）。
        #[cfg(target_family = "wasm")]
        {
            let visible_rx = crate::web::take_visibility_rx();
            cx.spawn(
                async move |this: gpui_kit::WeakEntity<AppView>,
                            cx: &mut gpui_kit::AsyncApp| {
                    while let Ok(visible) = visible_rx.recv().await {
                        let alive = this
                            .update(cx, |this, cx| {
                                this.web_demo_visible = visible;
                                if visible {
                                    // 休眠期间 dt 可能跨越数秒：唤醒时重置帧时钟。
                                    this.presentation.last_frame = Instant::now();
                                }
                                cx.notify();
                            })
                            .is_ok();
                        if !alive {
                            break;
                        }
                    }
                },
            )
            .detach();
        }

        if fake {
            app.bg.send(Job::SetFake);
        } else if let Some(path) = demo_lib {
            app.bg.send(Job::Open {
                path: PathBuf::from(path),
            });
        } else if let Some(last) = app.settings.last.clone() {
            app.bg.send(Job::Open {
                path: PathBuf::from(last),
            });
        } else {
            app.open_welcome(false);
        }
        app.maybe_show_crash_notice(cx);
        app
    }
}
