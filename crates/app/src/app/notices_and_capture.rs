//! Main-window coordination.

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
    /// 启动提示：上次会话记录的任一浏览器插件版本落后于内置最新版时，弹一枚可关闭的
    /// 轻提示（点击进「设置 → 浏览器扩展」）。同一批（浏览器, 版本）只提示一次；
    /// 插件升级或桌面端内置版本变化后才会再次提示。
    pub(crate) fn maybe_show_extension_update_hint(&mut self) {
        // 演示 / 性能基准 / 假后端保持安静，与「新版本亮点」的既有逻辑一致。
        if self.is_fake || self.perf_on || self.showcase_scene.is_some() {
            return;
        }
        let Some(bundled) = extension_version::bundled_version() else {
            return;
        };
        let Some(signature) = extension_version::startup_prompt(
            &self.extension_reports,
            Some(bundled),
            self.settings.extension_prompted.as_deref(),
        ) else {
            return;
        };
        let outdated =
            extension_version::outdated_browsers(&self.extension_reports, Some(bundled));
        let summary = extension_version::outdated_summary(&outdated);
        // 先记签名再展示：即使这一帧没渲染出来，也不会在下次启动重复打扰。
        self.settings.extension_prompted = Some(signature);
        settings::save(&self.settings);
        self.notify_important(
            "extension-update",
            "浏览器插件有新版本",
            format!("{summary} 低于内置 v{bundled}，点击「插件设置」查看升级步骤。"),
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
        self.notify_important(
            format!("failure:{title}"),
            title,
            body,
            true,
            Some(ui::notifications::NoticeAction::RetryRescan),
        );
    }

    /// Toast 上的「撤销」：优先回滚回收站，其次回滚状态变更。
    pub fn undo_from_toast(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if let Some(u) = self.undo_trash.take() {
            self.presentation.card_exit.cancel(&u.ids);
            self.presentation.deferred_query = None;
            self.bg.send(Job::Restore(u.ids));
            self.undo_status = None;
            self.notices.resolve_undo("已恢复", now);
            self.request_query(true);
            self.refresh_stats();
            cx.notify();
            return;
        }
        let Some(u) = self.undo_status.take() else {
            return;
        };
        let restored_ids: Vec<ItemId> = u.entries.iter().map(|(id, _)| id.clone()).collect();
        self.presentation.card_exit.cancel(&restored_ids);
        self.presentation.deferred_query = None;
        let mut groups: Vec<(ItemStatus, Vec<ItemId>)> = Vec::new();
        for (id, status) in u.entries {
            if let Some((_, ids)) = groups.iter_mut().find(|(s, _)| *s == status) {
                ids.push(id);
            } else {
                groups.push((status, vec![id]));
            }
        }
        for (status, mut ids) in groups {
            let patch = Patch {
                status: Some(status),
                ..Default::default()
            };
            if ids.len() == 1 {
                // 单条撤销走 Patch：后台回包会同步 clip_reader.item，顶栏归档图标立即复原。
                self.bg.send(Job::Patch {
                    id: ids.remove(0),
                    patch,
                });
            } else {
                self.bg.send(Job::PatchMany { ids, patch });
            }
        }
        self.notices.resolve_undo("已恢复", now);
        self.request_query(true);
        self.refresh_stats();
        cx.notify();
    }

    /// 纯图标顶栏：指针进入一个触发器。
    pub fn tip_enter(&mut self, group: &str, key: &str) {
        self.hover_intent.enter(group, key, Instant::now());
    }

    /// 纯图标顶栏：指针离开一个触发器。
    pub fn tip_leave(&mut self, group: &str, key: &str) {
        self.hover_intent.leave(group, key, Instant::now());
    }

    /// 纯图标顶栏：按下触发器后立刻收起提示，指针离开前不再重弹。
    pub fn tip_press(&mut self, _group: &str, _key: &str) {
        self.hover_intent.press();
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
    }

    pub fn start_import_into(&mut self, sources: Vec<ImportSource>, folder: Option<FolderId>) {
        self.interaction.import = Some(ImportAnim {
            progress: 0.0,
            target: 0.02,
        });
        self.interaction.import_hint = None;
        self.bg.send(Job::ImportInto { sources, folder });
    }

    pub fn import_from_clipboard(&mut self, folder: Option<FolderId>, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            self.show_notice("剪贴板里没有图片或文件".into());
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
                        filename: format!("剪贴板_{stamp}{suffix}.{ext}"),
                    });
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    sources.push(ImportSource::Paths(paths.paths().to_vec()));
                }
                _ => {}
            }
        }
        if sources.is_empty() {
            self.show_notice("剪贴板里没有可导入的图片".into());
        } else {
            self.start_import_into(sources, folder);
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
            self.show_notice("先打开一个图库".into());
            cx.notify();
            return;
        }
        self.show_notice("已识别视频链接，正在解析元数据…".into());
        self.bg.send(Job::VideoProbeAndSave { url });
        cx.notify();
    }

    /// 手动下载单条视频剪藏：引擎缺失先去设置引导；已下载/下载中不重复触发。
    pub fn start_video_download(&mut self, id: ItemId, cx: &mut Context<Self>) {
        self.start_video_download_force(id, false, cx);
    }

    /// 下载或「重新下载」视频（`force` 时忽略已有播放文件）。
    pub fn start_video_download_force(&mut self, id: ItemId, force: bool, cx: &mut Context<Self>) {
        if self.video.downloads.contains_key(&id) {
            return;
        }
        if crate::video_extras::resolved_toolset().is_err() {
            self.show_notice(
                "视频下载引擎未安装：先在 设置 → 连接 → 视频下载引擎 安装或从本地导入".into(),
            );
            self.open_settings(ui::settings_modal::SettingsTab::Connections, cx);
            self.request_video_engines_status();
            cx.notify();
            return;
        }
        // 平台与预计体量：卡片摘要优先，回退到已打开的详情条目。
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
        // 磁盘空间预检：宁可先提示，也不让用户在下载失败后才发现空间不够。
        if let Some(lib) = &self.lib
            && let Some(free) = crate::video_extras::free_bytes(&lib.root)
        {
            const MARGIN: u64 = 256 * 1024 * 1024;
            let needed = expected.map(|bytes| bytes.saturating_add(MARGIN));
            let required_text = match needed {
                Some(bytes) => format!("预计需要 {} 以上", video_intake::bytes_label(bytes)),
                None => format!(
                    "视频大小未知，至少需预留 {}",
                    video_intake::bytes_label(MARGIN * 2)
                ),
            };
            if free < needed.unwrap_or(MARGIN * 2) {
                self.show_notice(format!(
                    "磁盘空间不足：当前可用 {}，{}。清理磁盘后重试。",
                    video_intake::bytes_label(free),
                    required_text
                ));
                cx.notify();
                return;
            }
        }
        // 需要登录态的平台（X / 微博 / 小红书 / 哔哩哔哩）：按平台取一次性会话，
        // 10 分钟内可重试复用，下载结束后清空，绝不落盘。
        let session_platform = platform
            .as_deref()
            .filter(|p| fullfold_core::sites::video_platform_needs_session(p))
            .map(ToOwned::to_owned);
        let cookie = session_platform.as_deref().and_then(|p| {
            self.bridge
                .as_ref()
                .and_then(|bridge| bridge.video_session_for(p))
                .map(|session| session.cookie_header)
        });
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.video.failures.remove(&id);
        self.video.downloads.insert(
            id.clone(),
            VideoDlUi {
                cancel: cancel.clone(),
                downloaded: 0,
                total: expected,
                phase: "download",
                cancelling: false,
                session_platform,
            },
        );
        self.show_notice("开始下载视频…".into());
        self.bg.send(Job::VideoDownload {
            id,
            cancel,
            cookie,
            force,
        });
        cx.notify();
    }

    /// 取消正在进行的视频下载：置旗标后等后台回包确认，界面显示「取消中」。
    pub fn cancel_video_download(&mut self, id: &ItemId, cx: &mut Context<Self>) {
        if let Some(dl) = self.video.downloads.get_mut(id) {
            dl.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
            dl.cancelling = true;
            cx.notify();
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
            let picked = crate::pick::executable(&format!("选择本机已下载的 {label}")).await;
            let _ = this.update(cx, |this, cx| {
                this.video.importing = false;
                if let Some(path) = picked {
                    this.bg.send(Job::VideoEngineImport { tool, path });
                    this.show_notice(format!("正在导入 {label}…"));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 按当前设置测试代理连通性（结果留在设置卡片里）。
    pub(crate) fn test_proxy(&mut self, cx: &mut Context<Self>) {
        if self.video.proxy_testing {
            return;
        }
        self.video.proxy_testing = true;
        self.video.proxy_result = None;
        self.bg.send(Job::ProxyTest {
            config: self.settings.proxy_config(),
        });
        cx.notify();
    }

    /// 全局捕获（Ctrl+Alt+V）：图片字节或图片路径 → 导入当前库（默认收入收件箱）。
    /// 文本 / 空剪贴板只提示；不改窗口焦点、不前置。
    pub fn handle_global_capture(&mut self, cx: &mut Context<Self>) {
        if self.lib.is_none() {
            self.show_notice("先打开一个图库".into());
            cx.notify();
            return;
        }
        // 与顶栏「从剪贴板粘贴」和 Cmd/Ctrl+V 同一条入口：视频链接优先走秒存。
        if self.paste_video_link(cx) {
            return;
        }
        let Some(item) = cx.read_from_clipboard() else {
            self.show_notice("剪贴板里没有图片".into());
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
                        filename: format!("剪贴板_{stamp}{suffix}.{ext}"),
                    });
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    sources.push(ImportSource::Paths(paths.paths().to_vec()));
                }
                _ => {}
            }
        }
        if sources.is_empty() {
            self.show_notice("剪贴板里没有图片".into());
            cx.notify();
            return;
        }
        self.interaction.capture_import_pending = true;
        self.start_import_into(sources, None);
        cx.notify();
    }


}
