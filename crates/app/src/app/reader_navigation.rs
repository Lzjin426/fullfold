//! Main-window coordination.

use crate::*;

impl AppView {
    pub fn request_article_meta(&mut self, id: &ItemId) {
        if self.article_meta.contains_key(id) || self.article_meta_pending.contains(id) {
            return;
        }
        self.article_meta_pending.insert(id.clone());
        self.bg.send(Job::ArticleMeta(id.clone()));
    }

    /// 渲染期间调用：返回缓存，未命中则触发后台加载。
    pub fn article_meta_for(&mut self, id: &ItemId) -> Option<ArticleMeta> {
        if let Some(meta) = self.article_meta.get(id) {
            return meta.clone();
        }
        self.request_article_meta(id);
        None
    }

    pub fn open_reader(&mut self, ix: usize) {
        let Some(summary) = self.collection.items.get(ix) else {
            return;
        };
        if summary.kind != ItemKind::Article {
            return;
        }
        let id = summary.id.clone();
        let title = summary.title.clone();
        let meta = self.article_meta.get(&id).cloned().flatten();
        let mut st = ReaderState {
            id: id.clone(),
            title,
            author: meta.as_ref().and_then(|m| m.author.clone()),
            published_at: meta.as_ref().and_then(|m| m.published_at.clone()),
            source_url: meta.as_ref().and_then(|m| m.source_url.clone()),
            reading_min: meta.as_ref().map(|m| m.reading_min).unwrap_or(0),
            dir: meta.as_ref().and_then(|m| m.dir.clone()),
            cover: meta.as_ref().and_then(|m| m.cover.clone()),
            markdown: None,
            image_overrides: None,
            error: None,
            anim: Tween::new(0.0),
            closing: false,
        };
        st.anim
            .retarget(1.0, OVERLAY_IN_MS, Curve::EaseOut, Instant::now());
        self.reader = Some(st);
        self.hover_intent.reset();
        if meta.is_none() {
            self.request_article_meta(&id);
        }
        self.bg.send(Job::ArticleDoc(id));
    }

    pub fn close_reader(&mut self) {
        if let Some(rd) = &mut self.reader {
            rd.closing = true;
            let now = Instant::now();
            rd.anim.retarget(0.0, OVERLAY_OUT_MS, Curve::EaseIn, now);
        }
    }

    /// 旧阅读叠层：正文与条目目录都就绪后，后台预处理动图首帧和超大静态图，
    /// 让图片源显示静态首帧而非透明占位（绝不把动图原件直连 GPUI）。
    pub(crate) fn ensure_reader_image_overrides(&mut self, cx: &mut Context<Self>) {
        let Some(rd) = self.reader.as_ref() else {
            return;
        };
        if rd.image_overrides.is_some() {
            return;
        }
        let (Some(dir), Some(markdown)) = (rd.dir.clone(), rd.markdown.clone()) else {
            return;
        };
        let Some(root) = self.lib.as_ref().map(|lib| lib.root.clone()) else {
            return;
        };
        let cache = crate::reader_frames::cache_dir(&root);
        let id = rd.id.clone();
        // 先置空映射标记为已排队，避免 ArticleMeta / ArticleDoc 先后到达时重复派发。
        if let Some(rd) = &mut self.reader {
            rd.image_overrides = Some(HashMap::new());
        }
        let bg = cx.background_executor().clone();
        let task = cx.spawn(async move |this, cx| {
            let md = markdown.clone();
            let dir_bg = dir.clone();
            let overrides = bg
                .spawn(async move { crate::reader_frames::hydrate(&md, &dir_bg, &cache) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if let Some(rd) = &mut app.reader
                    && rd.id == id
                {
                    if rd.dir.as_ref() == Some(&dir)
                        && rd.markdown.as_deref() == Some(markdown.as_str())
                    {
                        rd.image_overrides = Some(overrides);
                    } else {
                        rd.image_overrides = None;
                    }
                    cx.notify();
                }
            });
        });
        task.detach();
    }

    /// 来源行：站点 · 作者 · 日期（缺项跳过）。
    pub(crate) fn reader_source_line(&self) -> String {
        let Some(rd) = &self.reader else {
            return String::new();
        };
        let mut parts: Vec<String> = Vec::new();
        if let Some(site) = site_name(rd.source_url.as_deref()) {
            parts.push(site);
        }
        if let Some(author) = rd
            .author
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(author.to_string());
        }
        if let Some(date) = rd
            .published_at
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(date.to_string());
        }
        if rd.reading_min > 0 {
            parts.push(crate::i18n::tf(
                "{} 分钟",
                &[("0", format!("{}", rd.reading_min))],
            ));
        }
        parts.join(" · ")
    }

    /// 阅读页「复制」：text/plain（正文 Markdown，图片改绝对 file 路径）+ text/html。
    pub fn reader_copy(&mut self, cx: &mut Context<Self>) {
        let Some(rd) = &self.reader else {
            return;
        };
        let Some(markdown) = rd.markdown.clone() else {
            self.show_notice(crate::i18n::t("正文还在加载，稍后再试").into());
            cx.notify();
            return;
        };
        let title = rd.title.clone();
        let source = self.reader_source_line();
        let dir = rd.dir.clone();
        let plain = match &dir {
            Some(dir) => absolutize_markdown_images(&markdown, dir),
            None => markdown.clone(),
        };
        let img_src = {
            let dir = dir.clone();
            move |dest: &str| match &dir {
                Some(dir) if !dest.contains("://") => clipboard::file_url(&dir.join(dest)),
                _ => dest.to_string(),
            }
        };
        let html = clipboard::render_html(&title, &source, &markdown, img_src);
        let dual = clipboard::write_text_and_html(&plain, &html);
        if !dual {
            cx.write_to_clipboard(ClipboardItem::new_string(plain));
            self.show_notice(crate::i18n::t("已复制到剪贴板（Markdown）").into());
        } else {
            self.show_notice(crate::i18n::t("已复制到剪贴板（Markdown + HTML）").into());
        }
        cx.notify();
    }

    /// 导出本地 Quiet `.xml` + `.assets/` 文件（无 CLI 时的兜底方式）。
    pub fn export_quiet_xml_file(&mut self, id: ItemId, cx: &mut Context<Self>) {
        self.flush_highlight_note(cx);
        let title = self
            .clip_reader
            .as_ref()
            .filter(|c| c.id == id)
            .and_then(|c| c.item.as_ref())
            .map(|i| i.title.clone())
            .or_else(|| {
                self.reader
                    .as_ref()
                    .filter(|r| r.id == id)
                    .map(|r| r.title.clone())
            })
            .or_else(|| {
                self.collection
                    .items
                    .iter()
                    .find(|i| i.id == id)
                    .map(|i| i.title.clone())
            })
            .unwrap_or_else(|| "article".into());
        let default_name = format!("{}.xml", clipboard::slugify(&title));
        cx.spawn(async move |this, cx| {
            let Some(dest) = crate::pick::save_xml(&default_name).await else {
                #[cfg(target_family = "wasm")]
                let _ = this.update(cx, |this, cx| {
                    this.show_notice(crate::i18n::t("网页演示版不支持导出到 Quiet").to_string());
                    cx.notify();
                });
                #[cfg(not(target_family = "wasm"))]
                let _ = &this;
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let target_lang = this.settings.translation.export_bilingual
                    .then(|| this.settings.translation.target_lang_code());
                this.bg.send(Job::QuietExport {
                    id: id.clone(),
                    dest,
                    target_lang,
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// 阅读页「导出到 Quiet」：直接打开新版导出弹窗，不再绕过它走丢批注的 `.xml` 旧流程。
    pub fn reader_export_quiet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rd) = &self.reader else {
            return;
        };
        let id = rd.id.clone();
        self.open_quiet_export_dialog(vec![id], window, cx);
    }

    pub fn open_popup(&mut self, kind: PopupKind, anchor_left: bool) {
        self.navigation.context_menu = None;
        self.navigation.popup = Some(kind);
        self.navigation.popup_anchor_left = anchor_left;
        self.navigation.popup_anchor = None;
        if kind == PopupKind::Filter {
            // 每次打开都回到默认收起态；剪藏空间只在展示层把 Size* 回落到时间维度，
            // 绝不在这里改写 / 落盘用户图库的排序偏好（只有用户点选排序才保存）。
            self.navigation.filter_picker.collapse();
            let phase = crate::ui::content::filter_popup::sort_axis_phase(
                self.navigation.sort,
                self.space == AppSpace::Gallery,
            );
            self.presentation.filter_sort_slide.jump(phase);
        }
        // 弹层展开时收起所有悬停说明与悬停底色，避免气泡压住菜单首项。
        self.hover_intent.reset();
        for value in self.presentation.hover.values_mut() {
            value.0 = 0.0;
            value.1 = 0.0;
        }
        let now = Instant::now();
        self.navigation.popup_anim.jump(0.0);
        self.navigation
            .popup_anim
            .retarget(1.0, OVERLAY_IN_MS, Curve::EaseOut, now);
    }

    pub fn close_popup(&mut self) {
        // 浮层菜单项带 focusable；鼠标点击后该项被聚焦，菜单收起即从渲染树移除，
        // 下一帧焦点会悬空。置位标记，由 `consume_popup_focus_restore` 在焦点
        // 真正悬空时补还根层，绝不抢走新弹窗/输入框已经拿到的焦点。
        if self.navigation.popup.is_some() {
            self.navigation.popup_focus_restore = true;
        }
        // 焦点停在浮层 HEX 输入框时，关闭后必须把键盘焦点还给主网格，
        // 否则 Esc / 单击空白关闭后方向键与快捷键会全部失灵。
        if self.navigation.filter_picker.hex_focused {
            self.navigation.filter_picker.hex_focused = false;
            self.navigation.filter_picker.restore_grid_focus = true;
        }
        self.navigation.filter_picker.collapse();
        self.navigation.filter_picker.hex_syncing = false;
        let now = Instant::now();
        self.navigation
            .popup_anim
            .retarget(0.0, OVERLAY_OUT_MS, Curve::EaseIn, now);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// 浮层关闭后的焦点兜底：仅当当前焦点已悬空（原焦点菜单项已随渲染树移除）才把
    /// 键盘交还根层 `grid_focus`；若新弹窗/输入框已显式聚焦，则等浮层退场后清标记不抢占。
    pub(crate) fn consume_popup_focus_restore(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.navigation.popup_focus_restore {
            return;
        }
        if window.focused(cx).is_none() {
            self.navigation.popup_focus_restore = false;
            self.grid_focus.focus(window, cx);
        } else if self.navigation.popup.is_none() {
            self.navigation.popup_focus_restore = false;
        }
    }

    pub fn nav_name(&self) -> String {
        match &self.navigation.nav {
            NavSel::All => crate::i18n::t("全部").into(),
            NavSel::Unread => crate::i18n::t("未读").into(),
            NavSel::Inbox => crate::i18n::t("收件箱").into(),
            NavSel::Archived => crate::i18n::t("归档").into(),
            NavSel::Highlighted => crate::i18n::t("标注").into(),
            NavSel::Uncategorized => crate::i18n::t("未分类").into(),
            NavSel::Untagged => crate::i18n::t("未标签").into(),
            NavSel::Tag(t) => format!("#{t}"),
            NavSel::Folder(id) => self
                .collection
                .folders
                .iter()
                .find(|f| &f.id == id)
                .map(|f| f.name.clone())
                .unwrap_or_else(|| crate::i18n::t("文件夹").into()),
            NavSel::Trash => crate::i18n::t("回收站").into(),
            NavSel::QuietRepo(id) => self
                .quiet
                .repos
                .iter()
                .find(|repo| &repo.id == id)
                .map(crate::ui::quiet_gallery_view::quiet_repo_display_name)
                .unwrap_or_else(|| crate::i18n::t("外部仓库").into()),
        }
    }

    /// 仅关闭搜索输入浮层、失焦回画廊，保留当前搜索词与匹配结果！
    pub fn dismiss_search_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.navigation.search_dirty_at.take().is_some() {
            self.hist_push();
        }
        self.navigation.search_open = false;
        self.navigation.search_focused = false;
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    /// 彻底清空搜索词并重新查询。
    pub fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.navigation.search_open = false;
        self.navigation.search_focused = false;
        self.navigation.search_dirty_at = None;
        self.break_view_motion();
        let had = !self.navigation.search_text.trim().is_empty();
        self.navigation.search_text.clear();
        let input = self.navigation.search.clone();
        input.update(cx, |state, cx| state.set_value("", window, cx));
        if had {
            self.request_query(true);
            self.hist_push();
        }
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    pub fn clear_all_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.break_view_motion();
        self.navigation.conds.clear();
        // 全部清空时调色板记忆也一并归零，避免「清空后拖动仍带出旧自定义色」。
        self.navigation.filter_picker.reset();
        self.navigation.search_text.clear();
        self.navigation.search_open = false;
        self.navigation.search_focused = false;
        self.navigation.search_debounce_at = None;
        let input = self.navigation.search.clone();
        input.update(cx, |state, cx| state.set_value("", window, cx));
        self.request_query(true);
        self.hist_push();
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    pub fn set_nav(&mut self, nav: NavSel, window: &mut Window, cx: &mut Context<Self>) {
        self.close_apple_menus();
        // 切导航前先把未提交的标题 / 备注写回绑定条目，绝不丢字。
        self.flush_editing(cx);
        self.leave_clip_images_view();
        let opening_external_vault = match &nav {
            NavSel::QuietRepo(next) => !matches!(
                &self.navigation.nav,
                NavSel::QuietRepo(current) if current == next
            ),
            _ => false,
        };
        // 记下旧视图的滚动位置，新视图落地后自动恢复上次位置。
        self.remember_current_scroll();
        self.dismiss_preview_immediately(cx);
        self.collection.hovered_gallery_item = None;
        self.navigation.context_menu = None;
        self.break_view_motion();
        // 侧栏导航落地：文件夹是独立视图（不写入筛选条件、不渲染筛选条）；
        // 标签仍折成条件芯片回到「全部」；旧版导航安全回退。
        let mut nav = crate::state::navigation::resolve_nav_target(nav, &mut self.navigation.conds);
        // Quiet 仓库里的选中语义属于图库条目，进入特殊视图时收起选区并确保扫描该仓库。
        if let NavSel::QuietRepo(id) = &nav {
            self.collection.selection.clear();
            self.collection.sel_item = None;
            self.collection.sel_items.clear();
            // 每次进入都走一次增量扫描：库可能在别处被改过，缓存命中时几乎无感，
            // 避免后退回 Quiet 仓库时继续显示离开前的旧图（串库旧图 Bug）。
            // 切到不同仓库时必须抢占旧仓的 pending 扫描（代际隔离迟到结果）。
            let current_repo = match &self.navigation.nav {
                NavSel::QuietRepo(current) => Some(current.as_str()),
                _ => None,
            };
            if crate::state::quiet::repo_nav_needs_scan(current_repo, id, self.quiet.pending) {
                self.request_quiet_repo_scan(&id.clone());
            }
        }
        // 离开 Quiet 仓库视图时把画面与滚动位置存进内存快照：回来后 0ms 原样恢复。
        if matches!(self.navigation.nav, NavSel::QuietRepo(_))
            && !matches!(nav, NavSel::QuietRepo(_))
        {
            // 离开外部仓库前先恢复原目录视图，快照与滚动位置不得记录筛选结果。
            self.cancel_quiet_folder_filter_restoring();
            self.quiet.remember_active_snapshot();
        }
        self.navigation.nav = nav;
        // 切换导航/QuietRepo 属于表面切换：旧保护区立刻清零，下一帧按新表面可见行重建。
        self.clear_protected_thumb_paths(cx);
        if opening_external_vault {
            crate::telemetry::increment("external_vault_open");
        }
        if !matches!(self.navigation.nav, NavSel::QuietRepo(_)) {
            // 离开外部仓库视图：立刻取消扫描与 Apple 任务，并让活跃源状态归零。
            self.quiet.cancel_auto = self.quiet.scan_cancel.is_some();
            self.cancel_quiet_scan();
            self.cancel_apple_tasks();
            self.cancel_apple_auto_requests();
            self.quiet.apple.active = false;
            self.quiet.thumbs.cancel_inflight();
        }
        self.collection.reset_scroll_pending = true;
        self.prepare_scroll_restore();
        self.request_query(true);
        self.collection.arm_scroll_restore_query(self.query_gen);
        self.hist_push();
        self.restart_view_fade();
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    pub fn hist_push(&mut self) {
        let snap = NavSnap {
            nav: self.navigation.nav.clone(),
            text: self.navigation.search_text.clone(),
            sort: self.navigation.sort,
            conds: self.navigation.conds.clone(),
        };
        if self.navigation.hist_ix < self.navigation.hist.len() {
            self.navigation.hist.truncate(self.navigation.hist_ix);
        }
        if let Some(last) = self.navigation.hist.last() {
            if last.nav == snap.nav
                && last.text == snap.text
                && last.sort == snap.sort
                && last.conds == snap.conds
            {
                return;
            }
        }
        self.navigation.hist.push(snap);
        if self.navigation.hist.len() > 50 {
            self.navigation.hist.remove(0);
        }
        self.navigation.hist_ix = self.navigation.hist.len();
    }

    pub fn can_go_back(&self) -> bool {
        self.navigation.hist_ix > 1
    }

    pub fn can_go_forward(&self) -> bool {
        self.navigation.hist_ix < self.navigation.hist.len()
    }

    pub(crate) fn hist_apply(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snap) = self.navigation.hist.get(ix).cloned() else {
            return;
        };
        self.leave_clip_images_view();
        self.remember_current_scroll();
        self.break_view_motion();
        // 历史快照也可能来自升级前：旧导航同样安全回退到「全部」，标签折成芯片。
        let mut conds = snap.conds.clone();
        let nav = crate::state::navigation::resolve_history_nav(
            snap.nav.clone(),
            &mut conds,
            &self.collection.folders,
        );
        self.navigation.nav = nav;
        self.navigation.search_text = snap.text.clone();
        self.navigation.sort = snap.sort;
        self.navigation.conds = conds;
        let text = snap.text.clone();
        self.navigation
            .search
            .clone()
            .update(cx, |state, cx| state.set_value(text, window, cx));
        self.navigation.hist_ix = ix + 1;
        self.collection.reset_scroll_pending = true;
        self.prepare_scroll_restore();
        self.request_query(true);
        self.collection.arm_scroll_restore_query(self.query_gen);
        self.restart_view_fade();
        cx.notify();
    }

    pub fn hist_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.clip_images.active && !self.can_go_back() {
            // 撤销旧「剪藏配图」独立路由：没有更早历史时回到当前图库导航快照。
            let ix = self.navigation.hist_ix.saturating_sub(1);
            if self.navigation.hist.get(ix).is_some() {
                self.hist_apply(ix, window, cx);
            } else {
                self.leave_clip_images_view();
                self.navigation.nav = NavSel::All;
                self.navigation.conds.clear();
                self.request_query(true);
                self.grid_focus.focus(window, cx);
                cx.notify();
            }
            return;
        }
        if self.can_go_back() {
            self.hist_apply(self.navigation.hist_ix - 2, window, cx);
        }
    }

    pub fn hist_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_go_forward() {
            self.hist_apply(self.navigation.hist_ix, window, cx);
        }
    }

    pub fn restart_view_fade(&mut self) {
        let now = Instant::now();
        self.presentation.view_fade.jump(0.0);
        self.presentation
            .view_fade
            .retarget(1.0, FADE_IN_MS, Curve::EaseOut, now);
    }

    pub fn set_hover_target(&mut self, key: &str, target: f32) {
        let entry = self
            .presentation
            .hover
            .entry(key.to_string())
            .or_insert((0.0f32, 0.0f32));
        entry.1 = target;
    }

    pub fn hover_value(&self, key: &str) -> f32 {
        self.presentation
            .hover
            .get(key)
            .map(|(v, _)| *v)
            .unwrap_or(0.0)
    }

    /// Quiet 仓库行悬停进度：devtools 冻结值（按仓库名）优先，否则取该行 180ms ease-out 补间。
    pub fn quiet_hover_progress(&self, key: &str, repo_name: &str) -> f32 {
        if let Some((name, p)) = &self.presentation.quiet_motion_hold.hover {
            if name == repo_name {
                return p.clamp(0., 1.);
            }
        }
        self.presentation
            .quiet_hover_tweens
            .get(key)
            .map(|tw| tw.value(Instant::now()))
            .unwrap_or(0.0)
    }

    /// 该仓库行的一次性入场进度；不在入场中（或已播完）返回 None。
    /// devtools 冻结按仓库名或 id 匹配（E2E 用名字，真实入场记 id）。
    pub fn quiet_enter_progress(&self, repo_id: &str, repo_name: &str) -> Option<f32> {
        if let Some((name, p)) = &self.presentation.quiet_motion_hold.enter {
            if name == repo_name || name == repo_id {
                return Some(p.clamp(0., 1.));
            }
        }
        self.presentation
            .quiet_enter
            .as_ref()
            .filter(|(id, _)| id == repo_id)
            .map(|(_, tw)| tw.value(Instant::now()))
    }

    /// 仓库行悬停进出：160–220ms ease-out 只动视觉；减少动态效果时直接落位。
    pub fn set_quiet_row_hover(&mut self, key: &str, hovered: bool, cx: &Context<Self>) {
        if self.presentation.quiet_motion_hold.hover.is_some() {
            return;
        }
        let target = if hovered { 1.0 } else { 0.0 };
        let now = Instant::now();
        let tw = self
            .presentation
            .quiet_hover_tweens
            .entry(key.to_string())
            .or_insert_with(|| Tween::new(0.0));
        if (cx.reduce_motion() || !crate::motion::ui_motion_enabled()) {
            tw.jump(target);
        } else {
            tw.retarget(target, QUIET_HOVER_MS, Curve::EaseOut, now);
        }
    }

    /// 首次导入后的仓库行入场（淡入 + 2px 轻位移，一次即止）；减少动态效果时静置终态。
    pub fn start_quiet_row_entrance(&mut self, repo_id: &str, cx: &Context<Self>) {
        if (cx.reduce_motion() || !crate::motion::ui_motion_enabled()) {
            self.presentation.quiet_enter = None;
            return;
        }
        let mut tw = Tween::new(0.0);
        tw.retarget(1.0, QUIET_ENTER_MS, Curve::EaseOut, Instant::now());
        self.presentation.quiet_enter = Some((repo_id.to_string(), tw));
    }

    pub fn set_theme_pref(&mut self, pref: ThemePref, cx: &mut Context<Self>) {
        if self.theme_pref == pref {
            return;
        }
        self.theme_pref = pref;
        apply_theme(self.theme_pref, cx);
        self.palette = resolve_palette(self.theme_pref, cx);
        self.sync_clip_highlights(cx);
        // 设置里「主题外观」滑块与偏好同源：从当前相位接力；减少动态效果时直接落位。
        let theme_target = match self.theme_pref {
            ThemePref::Light => 0.0,
            ThemePref::Dark => 0.5,
            ThemePref::System => 1.0,
        };
        self.presentation.settings_theme_slide.set(
            theme_target,
            (cx.reduce_motion() || !crate::motion::ui_motion_enabled()),
            Instant::now(),
        );
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        self.save_preferences();
        cx.notify();
    }

    // ---------- 设置：透明玻璃 / 命令行 / 软件更新 ----------

    /// 「透明玻璃效果」开关：同步全局玻璃标记、主题根底与窗口背景外观。
    pub fn set_translucent_glass(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.translucent_glass == on {
            return;
        }
        self.settings.translucent_glass = on;
        crate::palette::set_translucent_glass(on);
        self.native_glass
            .sync(0.0, self.palette.is_dark, window.is_fullscreen(), window);
        apply_theme(self.theme_pref, cx);
        self.palette = resolve_palette(self.theme_pref, cx);
        let platform_glass = crate::palette::platform_glass_supported();
        if !platform_glass {
            // 平台不支持原生玻璃：始终纯净底色，窗口外观无需切换。
        } else if on {
            // macOS 原生液态玻璃用 Transparent；旧版 macOS 与 Windows 11 22H2+ 用 Blurred。
            window.set_background_appearance(
                if cfg!(target_os = "macos") && crate::native_glass::supported() {
                    WindowBackgroundAppearance::Transparent
                } else {
                    WindowBackgroundAppearance::Blurred
                },
            );
        } else {
            window.set_background_appearance(WindowBackgroundAppearance::Opaque);
        }
        self.save_preferences();
        if !platform_glass {
            self.show_notice(crate::i18n::t("已保存透明玻璃偏好（当前系统使用纯净底色）").into());
        }
        cx.notify();
    }

    /// 命令行工具总开关：写入 `cli_enabled`，`fullfold-cli` 读同一份设置。
    pub fn set_cli_enabled(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.cli_enabled = on;
        self.save_preferences();
        self.show_notice(if on {
            crate::i18n::t("已允许 Agent 访问资料库").into()
        } else {
            crate::i18n::t("命令行工具已关闭").into()
        });
        cx.notify();
    }
}
