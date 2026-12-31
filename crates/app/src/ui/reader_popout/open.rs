//! 独立阅读窗的打开、去重唤前、生命周期清理与跨窗口广播（桌面端；wasm 走空桩）。

#[cfg(not(target_family = "wasm"))]
mod native {
    use super::super::logic::*;
    use crate::api::ItemKind;
    use crate::ui::compare_window::{
        CompareOpenDecision, CompareScreen, place_compare_window,
    };
    use crate::AppView;
    use crate::AppSpace;
    use gpui_kit::*;

    impl AppView {
        fn reader_popout_display_screens(cx: &App) -> Vec<(CompareScreen, DisplayId)> {
            cx.displays()
                .iter()
                .map(|display| {
                    let bounds = display.visible_bounds();
                    let id = display.id();
                    let (offset, _) = crate::platform::compare_window::screen_coordinates(id);
                    (
                        CompareScreen {
                            id: u64::from(id),
                            x: bounds.origin.x.as_f32() + offset.0,
                            y: bounds.origin.y.as_f32() + offset.1,
                            w: bounds.size.width.as_f32(),
                            h: bounds.size.height.as_f32(),
                        },
                        id,
                    )
                })
                .collect()
        }

        /// 清理已被用户关闭/销毁的独立阅读窗登记，并释放去重键。
        pub(crate) fn prune_reader_popouts(&mut self, cx: &App) {
            let alive: Vec<_> = cx
                .windows()
                .into_iter()
                .map(|handle| handle.window_id())
                .collect();
            let mut removed = Vec::new();
            self.popout_windows.entries.retain(|entry| {
                let ok = entry.view.upgrade().is_some()
                    && alive.contains(&entry.handle.window_id());
                if !ok {
                    removed.push(entry.key.clone());
                }
                ok
            });
            for key in removed {
                self.popout_windows.tracker.release(&key);
                #[cfg(feature = "devtools")]
                crate::devtools::popout_probe::forget(&key);
                let _ = &key;
            }
        }

        /// 同篇去重唤前：同 clip 已在屏幕则激活置前，正在异步创建则忽略。
        pub(crate) fn focus_existing_reader_popout(
            &mut self,
            key: &str,
            cx: &mut Context<Self>,
        ) -> bool {
            self.prune_reader_popouts(cx);
            match self.popout_windows.tracker.decision(key) {
                CompareOpenDecision::OpenNew => false,
                CompareOpenDecision::AlreadyOpening => true,
                CompareOpenDecision::FocusExisting => {
                    if let Some(entry) = self
                        .popout_windows
                        .entries
                        .iter()
                        .find(|entry| entry.key == key)
                    {
                        #[cfg(feature = "devtools")]
                        crate::devtools::popout_probe::note_focus_request(key);
                        let _ = entry
                            .handle
                            .update(cx, |_, window, _| window.activate_window());
                    } else {
                        self.popout_windows.tracker.release(key);
                        return false;
                    }
                    true
                }
            }
        }

        /// 双入口统一开窗：拖出主窗口边界松手 / 右键菜单 / 阅读器顶栏「…」菜单。
        ///
        /// 独立窗是一扇完整 GPUI 窗口，承载同一 `AppView` 阅读器（含同一套排版、划词高亮、
        /// Quiet 无框批注、翻译、目录与导出），仅渲染纯净正文舞台 + 精简顶栏。
        pub(crate) fn open_reader_popout(
            &mut self,
            id: &str,
            anchor: Option<(f32, f32)>,
            cx: &mut Context<Self>,
        ) {
            if self.reader_popout.is_some() {
                // 独立窗内再触发打开：交给主窗去重唤前（同篇唤前、不同篇由主窗登记），
                // 绝不用独立窗自己的空 tracker 重复开窗。
                if let Some(main) = crate::app::run::main_window(cx) {
                    let id = id.to_string();
                    let _ = main.handle.update(cx, |_, window, cx| {
                        let _ = main
                            .view
                            .update(cx, |main, cx| main.open_reader_popout(&id, anchor, cx));
                        window.activate_window();
                    });
                }
                return;
            }
            let Some((kind, title)) = self.reader_popout_item_meta(id) else {
                return;
            };
            if kind == ItemKind::Image {
                return;
            }
            let key = reader_popout_key(id);
            if self.focus_existing_reader_popout(&key, cx) {
                return;
            }
            let Some(backend) = self.reader_popout_backend() else {
                self.show_notice(crate::i18n::t("当前演示库暂不支持独立阅读窗").into());
                cx.notify();
                return;
            };
            if cx.displays().is_empty() {
                return;
            }
            match self.popout_windows.tracker.begin(&key) {
                CompareOpenDecision::FocusExisting => {
                    self.focus_existing_reader_popout(&key, cx);
                    return;
                }
                CompareOpenDecision::AlreadyOpening => return,
                CompareOpenDecision::OpenNew => {}
            }
            let generation = self.popout_windows.tracker.generation();
            let display_list = Self::reader_popout_display_screens(cx);
            let screens: Vec<CompareScreen> =
                display_list.iter().map(|(screen, _)| *screen).collect();
            let anchor = anchor.unwrap_or_else(|| {
                screens
                    .first()
                    .map(|s| (s.x + s.w * 0.5, s.y + s.h * 0.5))
                    .unwrap_or((320.0, 260.0))
            });
            let target_screen = screens
                .iter()
                .find(|screen| screen.contains(anchor))
                .or_else(|| screens.first())
                .copied();
            let remembered = self
                .settings
                .reader_popout_w
                .zip(self.settings.reader_popout_h);
            let win_size = reader_popout_size(
                remembered,
                target_screen.map(|screen| (screen.w, screen.h)),
            );
            let (x, y, screen_id) = place_compare_window(anchor, win_size, &screens);
            let display_id = screen_id.and_then(|id| {
                display_list
                    .iter()
                    .find(|(screen, _)| screen.id == id)
                    .map(|(_, display)| *display)
            });
            let origin = display_id
                .map(|id| crate::platform::compare_window::screen_coordinates(id).1)
                .unwrap_or_default();
            let window_title = format!("{} · {}", title, crate::i18n::t("独立阅读窗"));
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(x - origin.0), px(y - origin.1)),
                    size: size(px(win_size.0), px(win_size.1)),
                })),
                display_id,
                window_min_size: Some(size(
                    px(READER_POPOUT_MIN_W.min(win_size.0)),
                    px(READER_POPOUT_MIN_H.min(win_size.1)),
                )),
                titlebar: Some(TitlebarOptions {
                    title: Some(window_title.into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(14.), px(13.))),
                }),
                window_background: WindowBackgroundAppearance::Opaque,
                is_resizable: true,
                is_movable: true,
                is_minimizable: true,
                focus: true,
                show: true,
                ..Default::default()
            };
            let clip_id = id.to_string();
            let clip_for_build = id.to_string();
            let opened = gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| {
                    AppView::new_popout(window, cx, clip_for_build.clone(), backend.clone())
                })
            });
            let _ = clip_id;
            cx.spawn(async move |this, cx| match opened.await {
                Ok((handle, view)) => {
                    let weak = view.downgrade();
                    let _ = this.update(cx, |app, cx| {
                        app.finish_reader_popout_open(handle, weak, key, generation, cx);
                    });
                }
                Err(err) => {
                    crate::logging::line("ERROR", &format!("打开独立阅读窗失败：{err}"));
                    let _ = this.update(cx, |app, _| {
                        app.popout_windows.tracker.release(&key);
                    });
                }
            })
            .detach();
        }

        fn reader_popout_item_meta(&self, id: &str) -> Option<(ItemKind, String)> {
            if let Some(summary) = self.collection.items.iter().find(|item| item.id == id) {
                return Some((summary.kind, summary.title.clone()));
            }
            if let Some((_, item, _)) = self
                .collection
                .sel_item
                .as_ref()
                .filter(|(cur, _, _)| cur == id)
            {
                return Some((item.kind, item.title.clone()));
            }
            self.clip_reader
                .as_ref()
                .and_then(|clip| clip.item.as_ref())
                .filter(|item| item.id == id)
                .map(|item| (item.kind, item.title.clone()))
        }

        fn finish_reader_popout_open(
            &mut self,
            handle: AnyWindowHandle,
            view: WeakEntity<AppView>,
            key: String,
            generation: u64,
            cx: &mut Context<Self>,
        ) {
            if !self.popout_windows.tracker.finish(&key, generation) {
                // 切库/关主窗发生在异步打开途中：立刻关掉迟到的旧库独立窗。
                let _ = handle.update(cx, |_, window, _| window.remove_window());
                return;
            }
            let clip_id = key
                .strip_prefix("clip:")
                .unwrap_or(key.as_str())
                .to_string();
            self.popout_windows.entries.push(super::super::PopoutWindowEntry {
                key,
                handle,
                view,
                clip_id,
            });
            let _ = handle.update(cx, |_, window, _| {
                crate::platform::compare_window::show_pinned_first_frame(window);
            });
            cx.notify();
        }

        /// 通知主窗立刻释放独立窗登记与去重键（顶栏关闭按钮 / 系统关窗共用；主窗侧释放幂等）。
        pub(crate) fn release_reader_popout_entry_in_main(
            &mut self,
            key: &str,
            cx: &mut Context<Self>,
        ) {
            if let Some(main) = crate::app::run::main_window(cx) {
                let key = key.to_string();
                let _ = main.handle.update(cx, |_, window, cx| {
                    let _ = main
                        .view
                        .update(cx, |main, cx| main.release_reader_popout_key(&key, window, cx));
                });
            }
        }

        /// 关闭独立阅读窗（顶栏关闭按钮 / 安全态「关闭窗口」/ ⌘W）。
        pub(crate) fn close_reader_popout(
            &mut self,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            self.translation.reader.cancel_in_flight();
            if let Some(clip) = &mut self.clip_reader {
                clip.clear_annotation_transients();
                clip.editing_hl = None;
            }
            if let Some(pop) = self.reader_popout.take() {
                #[cfg(feature = "devtools")]
                crate::devtools::popout_probe::forget(&pop.key);
                self.release_reader_popout_entry_in_main(&pop.key, cx);
            }
            window.remove_window();
            Self::restore_main_focus_after_popout_close(cx);
            cx.notify();
        }

        /// 切库 / 关主窗：关闭全部独立阅读窗并清空去重登记。
        pub(crate) fn close_all_reader_popouts(&mut self, cx: &mut Context<Self>) {
            self.popout_windows.tracker.clear_for_library_switch();
            #[cfg(feature = "devtools")]
            crate::devtools::popout_probe::forget_all();
            let entries: Vec<super::super::PopoutWindowEntry> =
                self.popout_windows.entries.drain(..).collect();
            for entry in entries {
                let _ = entry
                    .handle
                    .update(cx, |_, window, _| window.remove_window());
            }
        }

        /// 把变更广播给主窗 + 除 `skip_key` 外全部存活独立窗。
        pub(crate) fn broadcast_reader_event(
            &mut self,
            event: ReaderSyncEvent,
            skip_key: Option<&str>,
            cx: &mut Context<Self>,
        ) {
            if self.popout_windows.entries.is_empty() {
                return;
            }
            self.prune_reader_popouts(cx);
            let targets: Vec<(AnyWindowHandle, WeakEntity<AppView>)> = self
                .popout_windows
                .entries
                .iter()
                .filter(|entry| Some(entry.key.as_str()) != skip_key)
                .map(|entry| (entry.handle, entry.view.clone()))
                .collect();
            for (handle, weak) in targets {
                let event = event.clone();
                let _ = handle.update(cx, |_, window, cx| {
                    if let Some(view) = weak.upgrade() {
                        view.update(cx, |app, cx| {
                            app.apply_reader_sync_event(event, window, cx);
                        });
                    }
                });
            }
        }

        /// 独立窗发起写入后：通知主窗并扇出到其它独立窗（不回环）。
        pub(crate) fn emit_reader_event_from_popout(
            &mut self,
            event: ReaderSyncEvent,
            cx: &mut Context<Self>,
        ) {
            let skip = self.reader_popout.as_ref().map(|pop| pop.key.clone());
            if let Some(main) = crate::app::run::main_window(cx) {
                let _ = main.handle.update(cx, |_, window, cx| {
                    let _ = main.view.update(cx, |main, cx| {
                        main.apply_reader_sync_event(event.clone(), window, cx);
                        main.broadcast_reader_event(event.clone(), skip.as_deref(), cx);
                    });
                });
            }
        }

        /// 把广播事件套用到当前窗口的阅读会话（主窗与独立窗共用同一套迁移）。
        ///
        /// 回收站 / 彻底删除 / 恢复 / 翻译更新不依赖正文是否已载入；条目字段更新在
        /// 正文加载中时暂存到 `pending_event`，载入后由 `flush_pending_reader_sync` 补放。
        pub(crate) fn apply_reader_sync_event(
            &mut self,
            event: ReaderSyncEvent,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            let Some(clip) = self.clip_reader.as_ref() else {
                return;
            };
            let clip_id = clip.id.clone();
            let current = clip.item.as_ref().map(ReaderSessionDoc::from_item);
            let safe = self
                .reader_popout
                .as_ref()
                .map(|pop| pop.safe_state)
                .unwrap_or(PopoutSafeState::Alive);
            let (apply, updated) =
                apply_reader_sync_for_state(&clip_id, current.as_ref(), safe, &event);
            let mut delta_status = None;
            if let ReaderSyncEvent::ItemUpdated(delta) = &event {
                delta_status = Some(delta.status);
                self.apply_reader_delta_to_collection(delta);
            }
            if apply.pending {
                if let Some(pop) = &mut self.reader_popout {
                    pop.pending_event = Some(event);
                }
                cx.notify();
                return;
            }
            match apply.effect {
                SyncEffect::None => {
                    if matches!(
                        event,
                        ReaderSyncEvent::ItemUpdated(_) | ReaderSyncEvent::TranslationUpdated(_)
                    ) {
                        cx.notify();
                    }
                }
                SyncEffect::Updated => {
                    if let Some(doc) = updated
                        && let Some(clip) = &mut self.clip_reader
                        && let Some(item) = clip.item.as_mut()
                        && item.id == doc.id
                    {
                        item.title = doc.title.clone();
                        item.highlights = doc.highlights.clone();
                        if let Some(status) = delta_status {
                            item.status = status;
                        }
                        if let Some(active) = &clip.active_hl_id
                            && !item.highlights.iter().any(|h| &h.id == active)
                        {
                            clip.active_hl_id = None;
                            clip.active_hl_pill_open = false;
                        }
                    }
                    self.sync_clip_highlights(cx);
                    cx.notify();
                }
                SyncEffect::SafeChanged => {
                    if let Some(pop) = &mut self.reader_popout {
                        pop.safe_state = apply.safe;
                        pop.pending_event = None;
                    }
                    if let Some(clip) = &mut self.clip_reader {
                        clip.clear_annotation_transients();
                        clip.editing_hl = None;
                        clip.pending_sel = None;
                    }
                    cx.notify();
                }
                SyncEffect::Reload => {
                    if let Some(pop) = &mut self.reader_popout {
                        pop.safe_state = PopoutSafeState::Alive;
                        pop.pending_event = None;
                    }
                    if self.reader_popout.is_some() {
                        self.retry_clip_reader(cx);
                    }
                    cx.notify();
                }
                SyncEffect::TranslationReload => {
                    let markdown = self
                        .clip_reader
                        .as_ref()
                        .filter(|clip| clip.id == clip_id)
                        .and_then(|clip| clip.markdown.clone());
                    if let Some(markdown) = markdown
                        && !self.translation.sync_echo
                    {
                        // 抑制回环：本次重载缓存触发的 TranslationLoaded 不再反向广播。
                        self.translation.sync_echo = true;
                        self.translation_prepare_for_article(&clip_id, &markdown, cx);
                    }
                    cx.notify();
                }
                SyncEffect::Recaptured => {
                    self.refresh_recaptured_reader(&clip_id, window, cx);
                    cx.notify();
                }
            }
        }

        /// 正文载入后补放加载期间暂存的条目更新事件。
        pub(crate) fn flush_pending_reader_sync(
            &mut self,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            let ready = self.reader_popout.as_ref().is_some_and(|pop| {
                pop.pending_event.is_some() && pop.safe_state == PopoutSafeState::Alive
            }) && self
                .clip_reader
                .as_ref()
                .is_some_and(|clip| clip.item.is_some());
            if !ready {
                return;
            }
            let Some(event) = self
                .reader_popout
                .as_mut()
                .and_then(|pop| pop.pending_event.take())
            else {
                return;
            };
            self.apply_reader_sync_event(event, window, cx);
        }

        /// 同伴窗口翻译更新后广播：独立窗经主窗扇出，主窗直接广播给独立窗。
        pub(crate) fn broadcast_reader_translation_sync(
            &mut self,
            clip_id: &str,
            cx: &mut Context<Self>,
        ) {
            let event = ReaderSyncEvent::TranslationUpdated(clip_id.to_string());
            if self.reader_popout.is_some() {
                self.emit_reader_event_from_popout(event, cx);
            } else {
                self.broadcast_reader_event(event, None, cx);
            }
        }

        /// 独立窗关闭后立刻释放主窗登记与去重键（允许再次打开同一篇）。
        pub(crate) fn release_reader_popout_key(
            &mut self,
            key: &str,
            _window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            self.prune_reader_popouts(cx);
            self.popout_windows.entries.retain(|entry| entry.key != key);
            #[cfg(feature = "devtools")]
            crate::devtools::popout_probe::forget(key);
            self.popout_windows.tracker.release(key);
            cx.notify();
        }

        fn apply_reader_delta_to_collection(&mut self, delta: &ReaderItemDelta) {
            if let Some(slot) = std::rc::Rc::make_mut(&mut self.collection.items)
                .iter_mut()
                .find(|item| item.id == delta.id)
            {
                slot.title = delta.title.clone();
                slot.highlight_count = delta.highlights.len();
            }
            if let Some((cur, item, _)) = &mut self.collection.sel_item
                && cur == &delta.id
            {
                item.title = delta.title.clone();
                item.highlights = delta.highlights.clone();
            }
            if let Some(slot) = self
                .collection
                .sel_items
                .iter_mut()
                .find(|item| item.id == delta.id)
            {
                slot.title = delta.title.clone();
                slot.highlights = delta.highlights.clone();
            }
        }

        /// 独立窗「在主窗口中定位 / 查看网页快照」：激活主窗并把这篇剪藏送到主窗阅读区。
        pub(crate) fn locate_clip_in_main(
            &mut self,
            id: &str,
            prefer_snapshot: bool,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            // 独立阅读窗「在主窗口定位」是列表外入口：若主窗在 Gallery 或被筛选/搜索
            // 隐藏目标，统一清筛选并切回剪藏重查，落地后选中；列表就绪后一次性滚到目标。
            if let Some(ix) = self.locate_clip_target_or_query(id, window, cx) {
                self.collection.selection = vec![id.to_string()];
                self.collection.anchor_ix = Some(ix);
                self.load_selection();
            }
            self.open_clip_in_pane(id.to_string(), cx);
            if prefer_snapshot {
                // 快照可用性与加载态同源：已加载且路径已校验/可懒加载时立即切快照；
                // 新条目仍在 Loading 时把偏好交给正文提交后消费，避免旧条目的
                // snapshot_available 被误用，也不能因 lazy 路径暂为 None 丢失偏好。
                let snapshot_ready = self.clip_reader.as_ref().is_some_and(|clip| {
                    clip.id == id
                        && !clip.loading
                        && (clip.snapshot.is_some() || clip.snapshot_available)
                });
                if snapshot_ready {
                    if let Some(clip) = &mut self.clip_reader {
                        clip.view_mode = crate::ui::reader_pane::ReaderViewMode::Snapshot;
                    }
                    self.navigation.pending_reader_snapshot = None;
                    self.ensure_reader_snapshot();
                } else if self
                    .clip_reader
                    .as_ref()
                    .is_some_and(|clip| clip.id == id && clip.loading)
                {
                    self.navigation.pending_reader_snapshot = Some(id.to_string());
                } else {
                    self.navigation.pending_reader_snapshot = None;
                }
            } else {
                self.navigation.pending_reader_snapshot = None;
            }
            if let Some(pop) = &mut self.reader_popout
                && pop.key == reader_popout_key(id)
            {
                pop.menu_open = false;
            }
            cx.notify();
        }

        pub(crate) fn reader_popout_keys(&self) -> Vec<String> {
            self.popout_windows.tracker.keys().to_vec()
        }

        /// 关闭当前独立窗的共享「更多」菜单（点击外部 / Esc 时调用）。
        pub(crate) fn close_popout_menu(&mut self, cx: &mut Context<Self>) {
            if self.navigation.popup == Some(crate::PopupKind::ReaderMore)
                || self.reader_popout.as_ref().is_some_and(|pop| pop.menu_open)
            {
                self.close_popup();
                cx.notify();
            }
        }

        pub(crate) fn toggle_popout_menu(&mut self, cx: &mut Context<Self>) {
            if self.reader_more_menu_open() {
                self.close_popup();
            } else {
                self.open_popup(crate::PopupKind::ReaderMore, false);
            }
            cx.notify();
        }

        pub(crate) fn toggle_popout_pin(
            &mut self,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            let Some(pop) = &mut self.reader_popout else {
                return;
            };
            let next = !pop.pinned;
            if crate::platform::compare_window::set_always_on_top(window, next) {
                pop.pinned = next;
            }
            cx.notify();
        }
    }
}

