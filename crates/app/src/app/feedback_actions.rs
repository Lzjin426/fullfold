//! 设置 → 意见反馈的交互动作：附件选择/校验、提交、回执与「我的反馈」同步。

use std::sync::Arc;

use gpui_kit::component::input::TextareaState;

use crate::feedback::{
    self, CreateFeedbackRequest, CreatedFeedback, FeedbackDetail, FeedbackError, FeedbackKind,
    ImageKind, MAX_SCREENSHOTS, MAX_SCREENSHOT_BYTES, Screenshot, ValidationError,
    validate_request, validate_screenshot_bytes,
};
use crate::state::feedback::{FeedbackAttachment, FeedbackDetailState, description_error_key};
use crate::*;

impl AppView {
    /// 懒创建反馈问题描述输入框并同步草稿镜像（跨页签/关窗保留草稿）。
    pub(crate) fn ensure_feedback_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        if let Some(input) = &self.feedback.description_input {
            return input.clone();
        }
        let initial = self.feedback.description.clone();
        let input = {
            let window = &mut *window;
            cx.new(move |cx| {
                let mut state = TextareaState::new(window, cx)
                    .placeholder(crate::i18n::t("请描述你遇到的问题或建议…"))
                    .auto_grow(4, 10);
                if !initial.is_empty() {
                    state.set_value(initial, window, cx);
                }
                state
            })
        };
        let observer = cx.observe(&input, |this, entity, cx| {
            let text = entity.read(cx).value().to_string();
            if text != this.feedback.description {
                this.feedback.description = text;
                if this.feedback.description_error.is_some()
                    && description_error_key(&this.feedback.description).is_none()
                {
                    this.feedback.description_error = None;
                }
                cx.notify();
            }
        });
        self.subscriptions.push(observer);
        self.feedback.description_input = Some(input.clone());
        input
    }
}

#[cfg(not(target_family = "wasm"))]
mod desktop {
    use super::*;

    enum FeedbackFetchMsg {
        Item {
            number: u64,
            result: std::result::Result<(FeedbackDetail, Vec<Option<Vec<u8>>>), FeedbackError>,
        },
        Done,
    }

    struct PreparedScreenshot {
        bytes: Vec<u8>,
        kind: ImageKind,
        preview_png: Option<Vec<u8>>,
    }

    fn read_screenshots(paths: Vec<std::path::PathBuf>) -> std::result::Result<Vec<PreparedScreenshot>, &'static str> {
        // 防御性上限：任何路径都不能在未校验总量前触发读盘/解码。
        if paths.len() > MAX_SCREENSHOTS {
            return Err(ValidationError::TooManyScreenshots.message_key());
        }
        let mut out = Vec::with_capacity(paths.len());
        for path in paths {
            let meta = std::fs::metadata(&path).map_err(|_| "无法读取所选图片")?;
            // 目录（含被拖入的文件夹）不是可上传图片：按不支持的图片格式给出温和提示。
            if meta.is_dir() {
                return Err(ValidationError::ScreenshotInvalid.message_key());
            }
            if meta.len() == 0 {
                return Err(ValidationError::ScreenshotEmpty.message_key());
            }
            if meta.len() > MAX_SCREENSHOT_BYTES as u64 {
                return Err(ValidationError::ScreenshotTooLarge.message_key());
            }
            let bytes = std::fs::read(&path).map_err(|_| "无法读取所选图片")?;
            let kind = validate_screenshot_bytes(&bytes).map_err(|error| error.message_key())?;
            let preview_png =
                feedback::preview_png(&bytes).ok_or("无法读取所选图片")?;
            out.push(PreparedScreenshot {
                bytes,
                kind,
                preview_png: Some(preview_png),
            });
        }
        Ok(out)
    }

    fn submit_request(
        kind: FeedbackKind,
        description: String,
        screenshots: Vec<Screenshot>,
    ) -> std::result::Result<CreatedFeedback, FeedbackError> {
        // 先确认 Worker 已配置，再自动附带软件版本与系统版本（不读取本地日志）。
        let api = feedback::default_feedback_api()?;
        let request = CreateFeedbackRequest {
            kind,
            description,
            screenshots,
            app_version: crate::version::display(),
            os_version: crate::platform::system_info::os_version_string(),
        };
        validate_request(&request)?;
        api.create(&request)
    }

    impl AppView {
        /// 进入「意见反馈」页：首次读取本机保存的编号列表，并刷新一次远端状态（无常驻轮询）。
        pub(crate) fn feedback_enter(&mut self, cx: &mut Context<Self>) {
            if !self.feedback.records_loaded {
                let store = feedback::load_store();
                self.feedback.records = store.records;
                self.feedback.records_loaded = true;
            }
            self.feedback_refresh_all(cx);
        }

        pub(crate) fn feedback_refresh_all(&mut self, cx: &mut Context<Self>) {
            self.feedback.refresh_gen = self.feedback.refresh_gen.wrapping_add(1);
            let generation = self.feedback.refresh_gen;
            let records = self.feedback.records.clone();
            for record in &records {
                let state = if record.usable_token().is_some() {
                    FeedbackDetailState::Loading
                } else {
                    FeedbackDetailState::Failed {
                        error: FeedbackError::MissingToken,
                    }
                };
                self.feedback.details.insert(record.number, state);
            }
            self.feedback.refresh_pending = !records.is_empty();
            if records.is_empty() {
                cx.notify();
                return;
            }
            let api = match feedback::default_feedback_api() {
                Ok(api) => api,
                Err(error) => {
                    for record in &records {
                        let error = if record.usable_token().is_some() {
                            error.clone()
                        } else {
                            FeedbackError::MissingToken
                        };
                        self.feedback
                            .details
                            .insert(record.number, FeedbackDetailState::Failed { error });
                    }
                    self.feedback.refresh_pending = false;
                    cx.notify();
                    return;
                }
            };
            cx.notify();
            let (tx, rx) = async_channel::unbounded::<FeedbackFetchMsg>();
            std::thread::spawn(move || {
                for record in records {
                    let number = record.number;
                    let result = match record.usable_token() {
                        // 旧版本本地记录缺 token：安全降级，不向服务端发匿名请求。
                        None => Err(FeedbackError::MissingToken),
                        Some(token) => api.status(number, token).map(|detail| {
                            let previews: Vec<Option<Vec<u8>>> = detail
                                .images
                                .iter()
                                .take(MAX_SCREENSHOTS)
                                .map(|url| {
                                    api.image(url, token)
                                        .ok()
                                        .and_then(|bytes| feedback::preview_png(&bytes))
                                })
                                .collect();
                            (detail, previews)
                        }),
                    };
                    if tx
                        .send_blocking(FeedbackFetchMsg::Item { number, result })
                        .is_err()
                    {
                        return;
                    }
                }
                let _ = tx.send_blocking(FeedbackFetchMsg::Done);
            });
            cx.spawn(async move |this, cx| {
                loop {
                    let Ok(msg) = rx.recv().await else { break };
                    let done = matches!(msg, FeedbackFetchMsg::Done);
                    let _ = this.update(cx, |this, cx| {
                        if this.feedback.refresh_gen != generation {
                            return;
                        }
                        match msg {
                            FeedbackFetchMsg::Item { number, result } => {
                                let state = match result {
                                    Ok((detail, previews)) => FeedbackDetailState::Loaded {
                                        detail,
                                        previews: previews
                                            .into_iter()
                                            .map(|png| {
                                                png.map(|bytes| {
                                                    Arc::new(Image::from_bytes(
                                                        ImageFormat::Png,
                                                        bytes,
                                                    ))
                                                })
                                            })
                                            .collect(),
                                    },
                                    Err(error) => FeedbackDetailState::Failed { error },
                                };
                                this.feedback.details.insert(number, state);
                            }
                            FeedbackFetchMsg::Done => {
                                this.feedback.refresh_pending = false;
                            }
                        }
                        cx.notify();
                    });
                    if done {
                        break;
                    }
                }
            })
            .detach();
        }

        pub(crate) fn feedback_set_kind(
            &mut self,
            kind: FeedbackKind,
            cx: &mut Context<Self>,
        ) {
            if self.feedback.submit.is_submitting() {
                return;
            }
            self.feedback.kind = kind;
            cx.notify();
        }

        /// 点击上传区弹出原生多选图片选择器；与拖拽共用同一整批校验/读取入口与竞态保护。
        pub(crate) fn feedback_pick_screenshots(
            &mut self,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            if !self.feedback.begin_attachment_pick() {
                cx.notify();
                return;
            }
            cx.notify();
            let picker = crate::pick::feedback_images(window);
            cx.spawn(async move |this, cx| {
                let paths = picker.await;
                let _ = this.update(cx, |this, cx| {
                    this.feedback.finish_attachment_pick();
                    if !paths.is_empty() {
                        this.feedback_add_dropped_screenshots(paths, cx);
                    } else {
                        cx.notify();
                    }
                });
            })
            .detach();
        }

        /// 拖入或选择外部图片文件：校验、生成预览并加入草稿附件。
        pub(crate) fn feedback_add_dropped_screenshots(
            &mut self,
            paths: Vec<std::path::PathBuf>,
            cx: &mut Context<Self>,
        ) {
            if paths.is_empty() {
                return;
            }
            let Some(generation) = self.feedback.begin_attachment_read(paths.len()) else {
                cx.notify();
                return;
            };
            cx.notify();
            cx.spawn(async move |this, cx| {
                let (tx, rx) = async_channel::bounded(1);
                std::thread::spawn(move || {
                    let _ = tx.send_blocking(read_screenshots(paths));
                });
                let prepared = rx
                    .recv()
                    .await
                    .unwrap_or_else(|_| Err("无法读取所选图片"));
                let _ = this.update(cx, |this, cx| {
                    // 提交成功清空草稿后，迟到的旧读取结果直接丢弃。
                    if !this.feedback.attachment_read_current(generation) {
                        return;
                    }
                    this.feedback.finish_attachment_read();
                    match prepared {
                        Ok(items) => {
                            let incoming: Vec<FeedbackAttachment> = items
                                .into_iter()
                                .map(|item| FeedbackAttachment {
                                    bytes: item.bytes,
                                    kind: item.kind,
                                    preview: item.preview_png.map(|png| {
                                        Arc::new(Image::from_bytes(ImageFormat::Png, png))
                                    }),
                                })
                                .collect();
                            let _ = this.feedback.add_attachments(incoming);
                        }
                        Err(key) => {
                            this.feedback.attachment_error = Some(key);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }

        pub(crate) fn feedback_remove_attachment(
            &mut self,
            index: usize,
            cx: &mut Context<Self>,
        ) {
            if self.feedback.submit.is_submitting() {
                return;
            }
            if index < self.feedback.attachments.len() {
                self.feedback.attachments.remove(index);
                self.feedback.attachment_error = None;
                cx.notify();
            }
        }

        pub(crate) fn feedback_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
            // 附件仍在读取或系统选图弹窗尚未返回时禁止提交，避免竞态。
            if self.feedback.attachment_working() {
                cx.notify();
                return;
            }
            if let Some(input) = &self.feedback.description_input {
                let value = input.read(cx).value().to_string();
                if value != self.feedback.description {
                    self.feedback.description = value;
                }
            }
            if !self.feedback.validate_description_field() {
                cx.notify();
                return;
            }
            if self.feedback.attachments.len() > MAX_SCREENSHOTS {
                self.feedback.attachment_error =
                    Some(ValidationError::TooManyScreenshots.message_key());
                cx.notify();
                return;
            }
            if !self.feedback.begin_submit() {
                return;
            }
            self.feedback.attachment_error = None;
            cx.notify();
            let kind = self.feedback.kind;
            let description = self.feedback.description.trim().to_string();
            let screenshots: Vec<Screenshot> = self
                .feedback
                .attachments
                .iter()
                .map(|attachment| Screenshot {
                    bytes: attachment.bytes.clone(),
                    kind: attachment.kind,
                })
                .collect();
            let is_fake = self.is_fake;
            let (tx, rx) = async_channel::bounded(1);
            std::thread::spawn(move || {
                let result = submit_request(kind, description, screenshots);
                let _ = tx.send_blocking(result);
            });
            cx.spawn_in(window, async move |this, cx| {
                let Ok(result) = rx.recv().await else { return };
                let _ = this.update_in(cx, |this, window, cx| {
                    match result {
                        Ok(created) => {
                            if let Some(input) = &this.feedback.description_input {
                                input.update(cx, |state, cx| state.set_value("", window, cx));
                            }
                            let mut store = feedback::load_store();
                            for record in this.feedback.records.iter().rev() {
                                store.add_record(record.clone());
                            }
                            store.add(created.number, Some(created.token.clone()));
                            if !is_fake {
                                feedback::save_store(&store);
                            }
                            let tracking_id = created.tracking_label();
                            this.feedback.apply_submit_success(
                                created.number,
                                tracking_id,
                                store.records,
                            );
                            this.feedback_refresh_all(cx);
                        }
                        Err(error) => {
                            this.feedback.apply_submit_failure(error);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }

        pub(crate) fn feedback_continue(&mut self, cx: &mut Context<Self>) {
            self.feedback.reset_after_success();
            cx.notify();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn write_png(path: &std::path::Path) {
            let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255]));
            image.save(path).expect("写入测试 PNG");
        }

        #[::core::prelude::v1::test]
        fn dropped_screenshot_batch_over_limit_is_rejected_before_touching_disk() {
            let dir = tempfile::tempdir().unwrap();
            let missing: Vec<std::path::PathBuf> = (0..=MAX_SCREENSHOTS)
                .map(|index| dir.path().join(format!("missing-{index}.png")))
                .collect();
            assert_eq!(
                read_screenshots(missing).err(),
                Some(ValidationError::TooManyScreenshots.message_key()),
                "超过 3 张的批次必须直接拒绝，不能先读盘"
            );
            assert_eq!(
                read_screenshots(Vec::new()).map(|items| items.len()),
                Ok(0)
            );
        }

        #[::core::prelude::v1::test]
        fn dropped_screenshot_reader_validates_directory_empty_invalid_and_valid_png() {
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path().join("folder");
            std::fs::create_dir(&folder).unwrap();
            assert_eq!(
                read_screenshots(vec![folder]).err(),
                Some(ValidationError::ScreenshotInvalid.message_key()),
                "目录按不支持的图片给出温和提示"
            );

            let empty = dir.path().join("empty.png");
            std::fs::write(&empty, b"").unwrap();
            assert_eq!(
                read_screenshots(vec![empty]).err(),
                Some(ValidationError::ScreenshotEmpty.message_key())
            );

            let invalid = dir.path().join("fake.png");
            std::fs::write(&invalid, b"not an image").unwrap();
            assert_eq!(
                read_screenshots(vec![invalid]).err(),
                Some(ValidationError::ScreenshotInvalid.message_key())
            );

            let missing = dir.path().join("missing.png");
            assert_eq!(
                read_screenshots(vec![missing]).err(),
                Some("无法读取所选图片")
            );

            let png = dir.path().join("shot.png");
            write_png(&png);
            let prepared = read_screenshots(vec![png]).expect("合法 PNG 应读取成功");
            assert_eq!(prepared.len(), 1);
            assert_eq!(prepared[0].kind, ImageKind::Png);
            assert!(prepared[0].preview_png.as_ref().is_some_and(|png| !png.is_empty()));
        }
    }
}

#[cfg(target_family = "wasm")]
mod web {
    use super::*;

    impl AppView {
        pub(crate) fn feedback_enter(&mut self, cx: &mut Context<Self>) {
            self.feedback.records_loaded = true;
            cx.notify();
        }

        pub(crate) fn feedback_refresh_all(&mut self, cx: &mut Context<Self>) {
            self.feedback.refresh_pending = false;
            cx.notify();
        }

        pub(crate) fn feedback_set_kind(&mut self, kind: FeedbackKind, cx: &mut Context<Self>) {
            self.feedback.kind = kind;
            cx.notify();
        }

        pub(crate) fn feedback_pick_screenshots(
            &mut self,
            _window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            // 网页演示没有本地文件系统与原生文件选择器：占位空实现，不 panic。
            cx.notify();
        }

        pub(crate) fn feedback_add_dropped_screenshots(
            &mut self,
            _paths: Vec<std::path::PathBuf>,
            cx: &mut Context<Self>,
        ) {
            // 网页演示没有本地文件系统：占位空实现，不 panic。
            cx.notify();
        }

        pub(crate) fn feedback_remove_attachment(&mut self, _index: usize, cx: &mut Context<Self>) {
            cx.notify();
        }

        pub(crate) fn feedback_submit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
            self.feedback
                .apply_submit_failure(FeedbackError::NotConfigured);
            cx.notify();
        }

        pub(crate) fn feedback_continue(&mut self, cx: &mut Context<Self>) {
            self.feedback.reset_after_success();
            cx.notify();
        }
    }
}
