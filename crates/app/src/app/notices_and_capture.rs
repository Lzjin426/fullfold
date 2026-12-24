//! Main-window coordination.

use crate::clipboard_text::{classify_clipboard_text, image_filename_from_url, ClipboardText};
use crate::*;

impl AppView {
    /// 兼容旧调用：普通反馈统一走顶部状态 Toast（3s 自动淡出）。
    pub fn show_notice(&mut self, msg: String) {
        self.interaction.import_hint = None;
        self.notices
            .apply(ui::notifications::NoticeRequest::Status(msg), Instant::now());
    }

    /// 可撤销操作：顶部 Toast 停留 5s，带「撤销」按钮，撤销后原地变为「已恢复」。
    pub fn show_undo_notice(&mut self, msg: String) {
        self.interaction.import_hint = None;
        self.notices
            .apply(ui::notifications::NoticeRequest::Undo(msg), Instant::now());
    }

    /// 重要异常 / 不可忽略反馈：右上角持久通知卡，绝不自动消失。
    /// 启动提示：仅当任一浏览器插件低于最低兼容版本时弹一枚可关闭轻提示（点击进
    /// 「设置 → 浏览器插件」）；普通小版本差异不主动催更。同一批只提示一次。
    pub(crate) fn maybe_show_extension_update_hint(&mut self) {
        // 演示 / 性能基准 / 假后端保持安静，与「新版本亮点」的既有逻辑一致。
        if self.is_fake || self.perf_on || self.showcase_scene.is_some() {
            return;
        }
        let min_compatible = extension_version::MIN_COMPATIBLE_VERSION;
        let Some(signature) = extension_version::startup_prompt(
            &self.extension_reports,
            Some(min_compatible),
            self.settings.extension_prompted.as_deref(),
        ) else {
            return;
        };
        let incompatible = extension_version::incompatible_browsers(&self.extension_reports, Some(min_compatible));
        let summary = extension_version::incompatible_summary(&incompatible);
        // 先记签名再展示：即使这一帧没渲染出来，也不会在下次启动重复打扰。
        self.settings.extension_prompted = Some(signature);
        settings::save(&self.settings);
        self.notify_important(
            "extension-update",
            crate::i18n::t("浏览器插件需要更新"),
            crate::i18n::tf(
                "{summary} 低于最低兼容版本 v{min}，请下载离线包并手动重新加载；打开「设置 → 浏览器插件」查看步骤。",
                &[("summary", format!("{}", summary)), ("min", min_compatible.to_string())],
            ),
            false,
            Some(ui::notifications::NoticeAction::OpenExtension),
        );
    }

    pub fn notify_important(
        &mut self,
        key: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
        danger: bool,
        action: Option<ui::notifications::NoticeAction>,
    ) {
        self.notices.apply(
            ui::notifications::NoticeRequest::Important {
                key: key.into(),
                title: title.into(),
                body: body.into(),
                tone: if danger {
                    ui::notifications::Tone::Danger
                } else {
                    ui::notifications::Tone::Neutral
                },
                action,
            },
            Instant::now(),
        );
        // 新卡片出现也是一次可观测状态：devtools 状态文件要立刻带上它，
        // 真实点击 E2E 才能在卡片出现后马上拿到关闭/动作探针。
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// 普通错误（操作未完成、导入失败等）：持久通知 + 可选重试。
    pub fn notify_failure(&mut self, title: impl Into<String>, body: impl Into<String>) {
        let title = title.into();
        let body = crate::error_copy::humanize(&body.into());
        // 凡提及「日志」的失败提示，动作换成可直接定位问题的日志文件夹。
        let action = if body.contains(crate::i18n::t("日志")) || title.contains(crate::i18n::t("日志")) {
            ui::notifications::NoticeAction::OpenLogFolder
        } else {
            ui::notifications::NoticeAction::RetryRescan
        };
        self.notify_important(
            format!("failure:{title}"),
            title,
            body,
            true,
            Some(action),
        );
    }

    /// 纯图标顶栏：指针进入一个触发器。
    pub fn tip_enter(&mut self, group: &str, key: &str) {
        self.hover_intent.enter(group, key, Instant::now());
    }

    pub fn tip_enter_with_dwell(&mut self, group: &str, key: &str, dwell: std::time::Duration) {
        self.hover_intent.enter_with_dwell(group, key, Instant::now(), dwell);
    }

    /// 纯图标顶栏：指针离开一个触发器。
    pub fn tip_leave(&mut self, group: &str, key: &str) {
        self.hover_intent.leave(group, key, Instant::now());
    }

    /// 纯图标顶栏：按下触发器后立刻收起提示，指针离开前不再重弹。
    pub fn tip_press(&mut self, _group: &str, _key: &str) {
        self.hover_intent.press();
    }

    /// 全窗口唯一激活的悬停提示快照（气泡显隐的唯一真相源）。
    pub(crate) fn active_tip(&self) -> crate::hover_intent::ActiveHoverTip<'_> {
        self.hover_intent.active_tip()
    }

    /// 打开任意模态弹窗/面板/菜单前的唯一收口：立刻清空悬停气泡，
    /// 并关闭同层顶栏弹层与右键菜单，保证互斥浮层不同时叠开。
    pub(crate) fn dismiss_transient_overlays(&mut self) {
        self.hover_intent.reset();
        self.navigation.clear_transients();
        self.clear_inline_video_menu_bounds();
        self.close_popup();
        self.navigation.popup = None;
    }
    /// 打开锚定菜单（右键/色板/导入目标）时的唯一收口。
    pub(crate) fn show_context_menu(&mut self, menu: ContextMenu) {
        self.dismiss_transient_overlays();
        self.navigation.context_menu_parent = None;
        self.navigation.context_menu_focus_restore = false;
        self.navigation.context_menu = Some(menu);
    }

    pub(crate) fn edit_may_change_view(&self) -> bool {
        !self.navigation.search_text.trim().is_empty()
            || matches!(self.navigation.sort, Sort::TitleAsc | Sort::TitleDesc)
            || matches!(
                self.navigation.nav,
                NavSel::Unread
                    | NavSel::Inbox
                    | NavSel::Archived
                    | NavSel::Highlighted
                    | NavSel::Uncategorized
                    | NavSel::Untagged
                    | NavSel::Tag(_)
                    | NavSel::Folder(_)
            )
            || !self.navigation.conds.is_empty()
    }

    pub fn refresh_stats(&mut self) {
        let scope = Some(self.space.scope());
        self.bg.send(Job::Counts(scope));
        self.bg.send(Job::Tags(scope));
        self.bg.send(Job::Folders(scope));
        if let Some(library_stamp) = self.lib.as_ref().map(crate::bg::library_stamp) {
            let request_id = self.navigation.quick_jump_destinations.next_request(&library_stamp);
            self.bg.send(Job::QuickJumpDestinations { library_stamp, request_id });
        }
        self.maybe_refresh_apple_imported();
    }

    pub fn start_import_into(&mut self, sources: Vec<ImportSource>, folder: Option<FolderId>) {
        self.start_import_job(sources, folder, None, Vec::new());
    }

    /// 外部只读仓库图片导入：原件照常复制入库，后台按当前库标签核对后随原件带入（首次带标签、重复只补缺少）。
    pub(crate) fn start_external_import(
        &mut self,
        entries: Vec<(PathBuf, PathBuf, String)>,
        folder: Option<FolderId>,
    ) {
        if entries.is_empty() {
            return;
        }
        let sources = entries
            .iter()
            .map(|(path, _, _)| ImportSource::Paths(vec![path.clone()]))
            .collect();
        // Eagle 来源标签只读，不写入本地标签关联；其导入不携带 external_tags 上下文。
        let external_tags = self.lib.as_ref().and_then(|lib| {
            crate::state::external_search::external_import_tags(&lib.root, &self.quiet.repos, &entries)
        });
        let eagle_checks = crate::state::external_search::external_import_eagle_checks(&self.quiet.repos, &entries);
        self.start_import_job(sources, folder, external_tags, eagle_checks);
    }

    fn start_import_job(
        &mut self,
        sources: Vec<ImportSource>,
        folder: Option<FolderId>,
        external_tags: Option<bg::ExternalImportTags>,
        eagle_checks: Vec<bg::EagleOriginalCheck>,
    ) {
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.interaction.import = Some(ImportAnim {
            progress: 0.0,
            target: 0.02,
            cancel: cancel.clone(),
            started_at: Instant::now(),
            done: 0,
            total: 0,
            cancelling: false,
        });
        self.interaction.import_hint = None;
        self.bg.send(Job::ImportInto {
            sources,
            folder,
            cancel,
            external_tags,
            eagle_checks,
        });
    }

    /// 取消正在进行的批量导入：已导入的条目保留，剩余文件不再处理。
    pub fn cancel_import(&mut self, cx: &mut Context<Self>) {
        if let Some(im) = &mut self.interaction.import {
            im.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
            im.cancelling = true;
        }
        self.notices.push_card(
            "import-progress",
            crate::i18n::t("正在导入素材"),
            crate::i18n::t("正在取消导入，已导入的素材会保留…"),
            ui::notifications::Tone::Neutral,
            Some(ui::notifications::NoticeAction::CancelImport),
            Instant::now(),
        );
        cx.notify();
    }

    pub fn import_from_clipboard(&mut self, folder: Option<FolderId>, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            self.show_notice(crate::i18n::t("剪贴板是空的：复制一张图片或图片链接后再试").into());
            return;
        };
        let stamp = Local::now().format("%Y%m%d-%H%M%S");
        let mut sources: Vec<ImportSource> = Vec::new();
        let mut text = String::new();
        for (idx, entry) in item.entries().iter().enumerate() {
            match entry {
                ClipboardEntry::Image(img) => {
                    let ext = if img.format() == ImageFormat::Jpeg {
                        "jpg"
                    } else {
                        "png"
                    };
                    let suffix = if idx == 0 {
                        String::new()
                    } else {
                        format!("-{}", idx + 1)
                    };
                    sources.push(ImportSource::Bytes {
                        bytes: img.bytes().to_vec(),
                        filename: crate::i18n::tf("剪贴板_{stamp}{suffix}.{ext}", &[("stamp", format!("{}", stamp)), ("suffix", format!("{}", suffix)), ("ext", format!("{}", ext))]),
                    });
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    sources.push(ImportSource::Paths(paths.paths().to_vec()));
                }
                ClipboardEntry::String(value) => {
                    text.push_str(value.text());
                    text.push('\n');
                }
                _ => {}
            }
        }
        if !sources.is_empty() {
            self.start_import_into(sources, folder);
            return;
        }
        // 纯文本剪贴板：先当图片直链下载；普通网页链接给出清晰指引，不再误报没图。
        match classify_clipboard_text(&text) {
            ClipboardText::ImageUrl(url) => self.download_pasted_image(url, folder, cx),
            ClipboardText::WebUrl(_) => {
                self.show_notice(crate::i18n::t("暂不支持直接粘贴文章链接，请用浏览器插件剪藏").into());
            }
            ClipboardText::Other => {
                self.show_notice(crate::i18n::t("剪贴板里没有可导入的图片或文件").into());
            }
        }
    }

    /// 粘贴图片直链：后台下载后按内存字节导入当前储存库（不落临时文件）。
    pub fn download_pasted_image(
        &mut self,
        url: String,
        folder: Option<FolderId>,
        cx: &mut Context<Self>,
    ) {
        #[cfg(target_family = "wasm")]
        {
            let _ = (url, folder, cx);
            self.show_notice(crate::i18n::t("网页演示版不支持下载图片链接").into());
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let filename = image_filename_from_url(&url);
            self.show_notice(crate::i18n::t("已识别图片链接，正在下载…").into());
            cx.notify();
            let (tx, rx) = async_channel::bounded(1);
            std::thread::spawn(move || {
                let _ = tx.send_blocking(fullfold_core::fetch_remote_image(&url));
            });
            cx.spawn(async move |this, cx| {
                let Ok(result) = rx.recv().await else {
                    return;
                };
                let _ = this.update(cx, |this, cx| match result {
                    Ok((bytes, _ext)) => {
                        this.start_import_into(
                            vec![ImportSource::Bytes { bytes, filename }],
                            folder,
                        );
                    }
                    Err(_) => this.notify_important(
                        "paste-image-failed",
                        crate::i18n::t("没能下载这张图片"),
                        crate::i18n::t("链接可能需要登录或已经失效。可以打开网页后右键另存图片，再拖进 Fullfold。"),
                        true,
                        None,
                    ),
                });
            })
            .detach();
        }
    }

    /// 剪贴板只有文本且含「视频类」链接时，按「粘贴视频链接」秒存进剪藏栏；
    /// 普通网页链接返回 false，保持改动前的图片导入 / 无图提示行为。
    pub fn paste_video_link(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        let mut text = String::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::String(value) => {
                    text.push_str(value.text());
                    text.push('\n');
                }
                ClipboardEntry::Image(_) | ClipboardEntry::ExternalPaths(_) => return false,
                _ => {}
            }
        }
        let Some(url) = video_intake::video_url_from_text(&text) else {
            return false;
        };
        // 未开库也要接管：给出「先打开图库」的明确提示，而不是退回图片导入。
        self.start_video_intake(url, cx);
        true
    }

    /// 粘贴链接秒存：后台探测元数据（需要已安装 yt-dlp），完成后落入剪藏栏。
    pub fn start_video_intake(&mut self, url: String, cx: &mut Context<Self>) {
        if self.lib.is_none() {
            self.show_notice(crate::i18n::t("先打开一个图库").into());
            cx.notify();
            return;
        }
        self.show_notice(crate::i18n::t("已识别视频链接，正在解析元数据…").into());
        self.bg.send(Job::VideoProbeAndSave { url });
        cx.notify();
    }

    /// 手动下载单条视频剪藏（默认首条视频）：引擎缺失先去设置引导；已下载/下载中不重复触发。
    pub fn start_video_download(&mut self, id: ItemId, cx: &mut Context<Self>) {
        self.start_video_download_force(id, false, cx);
    }

    /// 下载或「重新下载」默认首条视频（`force` 时忽略已有播放文件）。
    pub fn start_video_download_force(&mut self, id: ItemId, force: bool, cx: &mut Context<Self>) {
        // 若当前正在阅读该条目（且非切换过渡期），优先解析其首个有效视频 ID，保证下载键与原位块精确对齐。
        let video_id = self
            .clip_reader
            .as_ref()
            .filter(|clip| Self::clip_matches_loaded_item(clip, &id))
            .and_then(|clip| clip.item.as_ref())
            .and_then(|item| item.effective_videos().into_iter().next())
            .map(|v| v.id);
        self.start_video_download_at(id, video_id, force, false, cx);
    }

    /// 按条目内视频 ID 下载（原位视频块直接传 `Some(video_id)` 且 `auto_play=true`）。
    pub fn start_video_download_at(
        &mut self,
        id: ItemId,
        video_id: Option<String>,
        force: bool,
        auto_play: bool,
        cx: &mut Context<Self>,
    ) {
        let first_video_id = self
            .clip_reader
            .as_ref()
            .filter(|clip| Self::clip_matches_loaded_item(clip, &id))
            .and_then(|clip| clip.item.as_ref())
            .and_then(|item| item.effective_videos().into_iter().next())
            .map(|v| v.id);
        let key_video_id = video_id.clone().unwrap_or_default();
        let key = (id.clone(), key_video_id.clone());
        if self
            .video
            .is_downloading_slot(&id, video_id.as_deref(), first_video_id.as_deref())
        {
            return;
        }
        #[cfg(not(target_family = "wasm"))]
        if crate::video_extras::resolved_toolset().is_err() {
            // 记住这条待下载 `(item_id, video_id)`：装好组件后自动续下。
            self.video.pending_download = Some(key);
            self.show_notice(
                crate::i18n::t("视频下载引擎未安装：先在 设置 → 高级 → 视频下载引擎 安装或从本地导入").into(),
            );
            self.open_settings(ui::settings_modal::SettingsTab::Advanced, cx);
            self.request_video_engines_status();
            cx.notify();
            return;
        }
        // 平台与预计体量：优先从指定视频槽位读取，再回退到条目摘要。
        let mut platform = None;
        let mut expected: Option<u64> = None;
        if let Some(item) = self.collection.items.iter().find(|item| item.id == id) {
            platform = item.platform.clone();
            expected = item.expected_bytes;
        }
        if let Some(item) = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.item.as_ref())
            .filter(|item| item.id == id)
        {
            if let Some(vid) = video_id.as_deref()
                && let Some(v) = item.effective_videos().into_iter().find(|v| v.id == vid)
            {
                if !v.platform.trim().is_empty() {
                    platform = Some(v.platform);
                } else if !v.page_url.trim().is_empty() {
                    platform = fullfold_core::video::detect_platform(&v.page_url);
                }
                if v.expected_bytes.is_some() {
                    expected = v.expected_bytes;
                }
            }
            if platform.is_none() {
                platform = item
                    .source_url
                    .as_deref()
                    .and_then(fullfold_core::video::detect_platform);
            }
            if expected.is_none() {
                expected = item.expected_bytes;
            }
        }
        // 刚入库的条目可能还没刷新进当前列表：直接查后台条目解析平台/预期体积，
        // 保证需要登录态的平台能拿到桥侧会话 Cookie，而不是以空平台启动下载。
        if platform.is_none() || expected.is_none() {
            if let Some(backend) = self
                .bg
                .shared_backend
                .lock()
                .ok()
                .and_then(|guard| guard.clone())
            {
                if let Ok(item) = backend.item(&id) {
                    if platform.is_none() {
                        platform = item
                            .platform
                            .as_deref()
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                            .map(ToOwned::to_owned)
                            .or_else(|| {
                                item.source_url
                                    .as_deref()
                                    .and_then(fullfold_core::video::detect_platform)
                            });
                    }
                    if expected.is_none() {
                        expected = item.expected_bytes;
                    }
                }
            }
        }
        // 网页演示没有本地桥会话，平台串只参与桌面端 Cookie 选择。
        #[cfg(target_family = "wasm")]
        let _ = &platform;
        // 磁盘空间预检：宁可先提示，也不让用户在下载失败后才发现空间不够。
        #[cfg(not(target_family = "wasm"))]
        if let Some(lib) = &self.lib
            && let Some(free) = crate::video_extras::free_bytes(&lib.root)
        {
            const MARGIN: u64 = 256 * 1024 * 1024;
            let needed = expected.map(|bytes| bytes.saturating_add(MARGIN));
            let required_text = match needed {
                Some(bytes) => crate::i18n::tf("预计需要 {} 以上", &[("0", format!("{}", video_intake::bytes_label(bytes)))]),
                None => crate::i18n::tf("视频大小未知，至少需预留 {}", &[("0", format!("{}", video_intake::bytes_label(MARGIN * 2)))]),
            };
            if free < needed.unwrap_or(MARGIN * 2) {
                self.show_notice(crate::i18n::tf("磁盘空间不足：当前可用 {}，{}。清理磁盘后重试。", &[("0", format!("{}", video_intake::bytes_label(free))), ("1", format!("{}", required_text))]));
                cx.notify();
                return;
            }
        }
        // 按平台取内存会话：30 分钟内可复用，绝不落盘。
        #[cfg(not(target_family = "wasm"))]
        let session_platform = platform
            .as_deref()
            .filter(|p| fullfold_core::sites::video_platform_needs_session(p))
            .map(ToOwned::to_owned);
        #[cfg(not(target_family = "wasm"))]
        let (cookie, cookies) = {
            let session = session_platform
                .as_deref()
                .and_then(|p| self.bridge.as_ref().and_then(|bridge| bridge.video_session_for(p)));
            let cookie = session.as_ref().and_then(|session| session.cookie_header.clone());
            let cookies = session.map(|session| session.cookies).unwrap_or_default();
            (cookie, cookies)
        };
        // 网页演示没有本地桥与会话 Cookie。
        #[cfg(target_family = "wasm")]
        let (cookie, cookies): (Option<String>, Vec<fullfold_core::video::StructuredCookie>) =
            (None, Vec::new());
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        if self.video.pending_download.as_ref() == Some(&key) {
            self.video.pending_download = None;
        }
        self.video.failures.remove(&key);
        let is_first_for_orb =
            key_video_id.is_empty() || first_video_id.as_deref() == Some(key_video_id.as_str());
        if is_first_for_orb {
            self.video.failures.remove(&(id.clone(), String::new()));
            if let Some(first) = first_video_id.as_ref() {
                self.video.failures.remove(&(id.clone(), first.clone()));
            }
        }
        self.video
            .clear_attempt_marks_for_start(&id, &key_video_id, first_video_id.as_deref());
        self.register_orb_download(&id, &key_video_id, is_first_for_orb, expected);
        self.video.downloads.insert(
            key,
            VideoDlUi {
                cancel: cancel.clone(),
                downloaded: 0,
                total: expected,
                speed_bps: None,
                phase: "resolve",
                cancelling: false,
                auto_play,
            },
        );
        self.bg.send(Job::VideoDownload {
            id,
            video_id,
            key_video_id,
            cancel,
            cookie,
            cookies,
            force,
        });
        self.refresh_video_ui(cx);
    }

    /// 取消条目下正在进行的默认视频下载（列表卡用）。
    pub fn cancel_video_download(&mut self, id: &ItemId, cx: &mut Context<Self>) {
        if let Some(vid) = self
            .video
            .item_download(id)
            .map(|(vid, _)| vid.to_string())
        {
            let is_first = vid.is_empty();
            self.cancel_video_download_at(id, &vid, is_first, cx);
        } else if self
            .video
            .pending_download
            .as_ref()
            .is_some_and(|(pid, _)| pid == id)
        {
            self.video.pending_download = None;
            cx.notify();
        }
    }

    /// 按 `(item_id, video_id)` 取消正在进行的视频下载：置旗标后等后台回包确认；
    /// 仅首条视频才允许回退匹配 `(item_id, "")`，取消 v2/v3 绝不误杀 v1。
    pub fn cancel_video_download_at(
        &mut self,
        id: &ItemId,
        video_id: &str,
        is_first_video: bool,
        cx: &mut Context<Self>,
    ) {
        if self.video.cancel_slot(id, video_id, is_first_video) {
            self.refresh_video_ui(cx);
        }
    }

    /// 引擎组件安装成功后的收尾：若此前有被缺失引擎挡下的 `(item_id, video_id)` 且引擎已齐备，
    /// 自动续下那一条并保留自动开播意图；已下载完成则只清挂起。
    pub(crate) fn resume_pending_video_download(&mut self, cx: &mut Context<Self>) {
        let Some((id, vid)) = self.video.pending_download.clone() else {
            return;
        };
        let item_ready = self
            .clip_reader
            .as_ref()
            .filter(|clip| clip.id == id)
            .and_then(|clip| {
                let dir = clip.dir.as_deref()?;
                let item = clip.item.as_ref()?;
                let videos = item.effective_videos();
                let target = if vid.is_empty() {
                    videos.first()
                } else {
                    videos.iter().find(|v| v.id == vid)
                }?;
                target
                    .file
                    .as_deref()
                    .and_then(|rel| crate::reader_frames::safe_local_join(dir, rel))
                    .map(|p| p.is_file())
            })
            .or_else(|| {
                vid.is_empty().then(|| {
                    self.collection
                        .items
                        .iter()
                        .find(|item| item.id == id)
                        .is_some_and(|item| item.video_ready)
                })
            })
            .unwrap_or(false);
        #[cfg(not(target_family = "wasm"))]
        let engines_ready = crate::video_extras::resolved_toolset().is_ok();
        // 网页演示没有本机视频引擎。
        #[cfg(target_family = "wasm")]
        let engines_ready = false;
        let Some((id, vid)) = self
            .video
            .resume_after_engine_install(true, engines_ready, item_ready)
        else {
            return;
        };
        let video_id = (!vid.is_empty()).then_some(vid.clone());
        let auto_play = video_id.is_some();
        self.start_video_download_at(id.clone(), video_id, false, auto_play, cx);
        if self.video.downloads.contains_key(&(id, vid)) {
            self.show_notice(crate::i18n::t("视频组件已就绪，正在自动继续下载刚才的视频").into());
        }
    }

    /// 进入设置「视频下载引擎」区或安装结束后复检一次（无轮询）。
    pub(crate) fn request_video_engines_status(&mut self) {
        self.video.engines = None;
        self.bg.send(Job::VideoEnginesStatus);
    }

    /// 显式同意体积后安装一个引擎；同时只允许一个安装任务。
    pub(crate) fn start_video_engine_install(
        &mut self,
        tool: fullfold_core::video::EngineTool,
        cx: &mut Context<Self>,
    ) {
        if self.video.install.is_some() {
            return;
        }
        self.video.install_error = None;
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.video.install = Some(VideoEngineInstallUi {
            tool,
            stage: "download",
            downloaded: 0,
            total: None,
            cancel: cancel.clone(),
            cancelling: false,
        });
        self.bg.send(Job::VideoEnginesInstall { tool, cancel });
        cx.notify();
    }

    /// 取消正在进行的引擎安装（后台轮询取消旗标后尽快中止）。
    pub(crate) fn cancel_video_engine_install(&mut self, cx: &mut Context<Self>) {
        // 用户主动取消安装：此前「装好引擎自动续下」的挂起一并作废，
        // 避免下一次任意安装成功时把这条早已放弃的视频重新拉起来。
        self.video.clear_pending();
        if let Some(install) = &mut self.video.install
            && !install.cancelling
        {
            install
                .cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
            install.cancelling = true;
            cx.notify();
        }
    }

    /// 从本地文件导入引擎（断网/无梯子兜底）：系统文件对话框选可执行文件。
    pub(crate) fn start_video_engine_import(
        &mut self,
        tool: fullfold_core::video::EngineTool,
        cx: &mut Context<Self>,
    ) {
        if self.video.importing {
            return;
        }
        self.video.importing = true;
        self.video.install_error = None;
        let label = tool.label();
        cx.spawn(async move |this, cx| {
            let picked = crate::pick::executable(&crate::i18n::tf("选择本机已下载的 {label}", &[("label", format!("{}", label))])).await;
            let _ = this.update(cx, |this, cx| {
                this.video.importing = false;
                if let Some(path) = picked {
                    this.bg.send(Job::VideoEngineImport { tool, path });
                    this.show_notice(crate::i18n::tf("正在导入 {label}…", &[("label", format!("{}", label))]));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 按当前设置测试代理连通性（结果留在设置卡片里）。
    pub(crate) fn test_proxy(&mut self, cx: &mut Context<Self>) {
        if self.video.proxy_request.is_some() {
            return;
        }
        let request_id = crate::bg::next_recapture_request_id();
        self.video.proxy_request = Some(request_id);
        self.video.proxy_result = None;
        self.bg.send(Job::ProxyTest {
            request_id, config: self.settings.proxy_config(),
        });
        cx.notify();
    }

    /// 全局捕获（Ctrl+Alt+V）：图片字节或图片路径 → 导入当前库（默认收入收件箱）。
    /// 文本 / 空剪贴板只提示；不改窗口焦点、不前置。
    pub fn handle_global_capture(&mut self, cx: &mut Context<Self>) {
        if self.lib.is_none() {
            self.show_notice(crate::i18n::t("先打开一个图库").into());
            cx.notify();
            return;
        }
        // 与顶栏「从剪贴板粘贴」和 Cmd/Ctrl+V 同一条入口：视频链接优先走秒存。
        if self.paste_video_link(cx) {
            return;
        }
        let Some(item) = cx.read_from_clipboard() else {
            self.show_notice(crate::i18n::t("剪贴板里没有图片").into());
            cx.notify();
            return;
        };
        let stamp = Local::now().format("%Y%m%d-%H%M%S");
        let mut sources: Vec<ImportSource> = Vec::new();
        for (idx, entry) in item.entries().iter().enumerate() {
            match entry {
                ClipboardEntry::Image(img) => {
                    let ext = if img.format() == ImageFormat::Jpeg {
                        "jpg"
                    } else {
                        "png"
                    };
                    let suffix = if idx == 0 {
                        String::new()
                    } else {
                        format!("-{}", idx + 1)
                    };
                    sources.push(ImportSource::Bytes {
                        bytes: img.bytes().to_vec(),
                        filename: crate::i18n::tf("剪贴板_{stamp}{suffix}.{ext}", &[("stamp", format!("{}", stamp)), ("suffix", format!("{}", suffix)), ("ext", format!("{}", ext))]),
                    });
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    sources.push(ImportSource::Paths(paths.paths().to_vec()));
                }
                _ => {}
            }
        }
        if sources.is_empty() {
            self.show_notice(crate::i18n::t("剪贴板里没有图片").into());
            cx.notify();
            return;
        }
        self.interaction.capture_import_pending = true;
        self.start_import_into(sources, None);
        cx.notify();
    }
}
