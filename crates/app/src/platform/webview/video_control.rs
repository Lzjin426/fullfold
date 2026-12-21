//! 视频宿主就绪判定与暂停捕获专用 ACK 命令下发。

use super::js_escape::safe_json_string;
use super::{SnapshotHost, SnapshotState, pause_video_js, video_webview_supported};

impl SnapshotHost {
    /// 视频宿主是否已 Ready 且精确挂载了目标条目/视频；失败或未就绪给出可显示原因。
    pub(crate) fn video_ready_for_mount(&self, mount_id: &str, video_id: &str) -> Result<(), String> {
        if !video_webview_supported() {
            return Err("当前平台不支持内嵌视频控制".to_string());
        }
        match &self.state {
            SnapshotState::Failed(reason) => {
                return Err(format!("视频播放器创建失败：{reason}"));
            }
            SnapshotState::Idle | SnapshotState::Creating => {
                return Err("视频播放器尚未就绪，请稍后再试".to_string());
            }
            SnapshotState::Ready => {}
        }
        if !self.video_command_live() || !self.has_video(mount_id, video_id) {
            return Err("当前视频尚未准备好，请稍后再试".to_string());
        }
        if self.video_script_ready_generation != Some(self.video_generation) {
            return Err("视频播放页脚本尚未就绪，请稍后再试".to_string());
        }
        Ok(())
    }

    /// 页内标注浮层是否真的可以承载交互（Ready + 脚本就绪 + 当前挂载匹配）。
    pub(crate) fn video_overlay_ready(&self, item_id: &str, video_id: &str) -> bool {
        self.video_ready_for_mount(item_id, video_id).is_ok()
    }

    /// 请求播放页同步冲刷页内编辑草稿（绑定请求号，结果由 `video-note-flush` 回传）。
    pub(crate) fn request_video_overlay_flush(
        &self,
        item_id: &str,
        video_id: &str,
        flush_id: u64,
    ) -> bool {
        if flush_id == 0 || !self.video_overlay_ready(item_id, video_id) {
            return false;
        }
        let Some(live) = self.live.as_ref() else {
            return false;
        };
        let js = format!(
            "window.__ffVideoCmd&&window.__ffVideoCmd('overlay:flush:{flush_id}');"
        );
        live.eval(&js).is_ok()
    }

    /// 向当前视频播放页派发轻量控制命令（仅限固定白名单命令名，不含外部输入）。
    /// 同步暂停当前内嵌视频（遮挡冻结 / 关闭卸载前调用）。
    pub(crate) fn pause_video(&self) {
        if let Some(live) = &self.live {
            let _ = live.eval(pause_video_js());
        }
    }

    /// 当前是否有可接收视频命令的播放页实例（用于暂停记时间前的就绪判断）。
    pub(crate) fn video_command_live(&self) -> bool {
        self.live.is_some()
    }

    pub(crate) fn eval_video_cmd(&self, cmd: &str) {
        let Some(live) = &self.live else {
            return;
        };
        if !matches!(
            cmd,
            "toggle"
                | "pause"
                | "seek:-5"
                | "seek:+5"
                | "vol:+5"
                | "vol:-5"
                | "mute"
                | "speed"
                | "overlay:1"
                | "overlay:0"
                | "overlay:teardown"
                | "overlay:add"
        ) {
            return;
        }
        let js = format!("window.__ffVideoCmd&&window.__ffVideoCmd('{cmd}');");
        let _ = live.eval(&js);
    }

    /// 注入最新视频播放页参数（记忆音量、静音与倍速）。
    pub(crate) fn set_video_options(&mut self, opts: super::video_player::VideoPlayerOptions) {
        if let Ok(mut guard) = self.video_options.write() {
            *guard = opts;
        }
    }

    /// 向当前挂载的视频播放页同步页内标注浮层（不改 `VideoPage`，绝不触发整页重载）。
    ///
    /// 仅在脚本就绪且挂载目标匹配时下发：打开时显式把焦点交给 WebView，关闭时归还主窗；
    /// 载荷未变化时不重复执行脚本。
    pub(crate) fn sync_video_overlay(
        &mut self,
        item_id: &str,
        video_id: &str,
        open: bool,
        payload_json: &str,
    ) -> bool {
        if !self.has_video(item_id, video_id)
            || self.state != SnapshotState::Ready
            || !self.video_command_live()
            || self.video_script_ready_generation != Some(self.video_generation)
        {
            return false;
        }
        let sig = format!("{}|{payload_json}", if open { 1 } else { 0 });
        if self.video_overlay_sig.as_deref() == Some(sig.as_str()) {
            return true;
        }
        if !open && self.video_overlay_open.is_none() {
            self.video_overlay_open = Some(false);
            self.video_overlay_sig = Some(sig);
            return true;
        }
        let generation = self.video_generation;
        let transition = self.video_overlay_open != Some(open);
        let eval_ok = {
            let Some(live) = self.live.as_ref() else {
                return false;
            };
            if open {
                let sync_js = format!(
                    "window.__ffNoteSync&&window.__ffNoteSync({payload_json},{generation});"
                );
                if live.eval(&sync_js).is_err() {
                    return false;
                }
                if transition {
                    if live
                        .eval("window.__ffVideoCmd&&window.__ffVideoCmd('overlay:1');")
                        .is_err()
                    {
                        return false;
                    }
                    let _ = live.focus_webview();
                }
            } else {
                if transition
                    && live
                        .eval("window.__ffVideoCmd&&window.__ffVideoCmd('overlay:0');")
                        .is_err()
                {
                    return false;
                }
                if transition {
                    let _ = live.focus_parent();
                }
            }
            true
        };
        if !eval_ok {
            return false;
        }
        if transition {
            self.video_overlay_open = Some(open);
        }
        self.video_overlay_sig = Some(sig);
        true
    }

    /// 隐藏页内标注浮层并把焦点归还主窗（退出灯箱 / 卸载前调用）。
    /// 使用 `overlay:teardown`：页面冲刷草稿但绝不在灯箱销毁后自动恢复播放。
    pub(crate) fn hide_video_overlay(&mut self) {
        if self.video_overlay_open == Some(true) {
            if let Some(live) = self.live.as_ref() {
                let _ = live.eval("window.__ffVideoCmd&&window.__ffVideoCmd('overlay:teardown');");
                let _ = live.focus_parent();
            }
        }
        self.video_overlay_open = None;
        self.video_overlay_sig = None;
    }

    /// 把页内标注操作结果回传给当前页面（绑定条目、视频槽位与页面代次）。
    pub(crate) fn send_video_note_result(
        &self,
        item_id: &str,
        video_id: &str,
        op_id: &str,
        ok: bool,
        message: &str,
    ) {
        if !self.has_video(item_id, video_id)
            || self.state != SnapshotState::Ready
            || !self.video_command_live()
            || self.mounted_video.is_none()
            || self.video_script_ready_generation != Some(self.video_generation)
        {
            return;
        }
        let Some(live) = self.live.as_ref() else {
            return;
        };
        let op_json = safe_json_string(op_id);
        let msg_json = safe_json_string(message);
        let js = format!(
            "window.__ffNoteResult&&window.__ffNoteResult({op_json},{},{msg_json},{});",
            if ok { "true" } else { "false" },
            self.video_generation
        );
        let _ = live.eval(&js);
    }

    /// 将当前播放页定位到指定毫秒（数值直接格式化，不接受外部字符串）。
    pub(crate) fn seek_video_ms(&self, ms: u64) {
        let Some(live) = &self.live else {
            return;
        };
        let js = format!("window.__ffVideoCmd&&window.__ffVideoCmd('seekms:{ms}');");
        let _ = live.eval(&js);
    }

    /// 下发暂停捕获请求（专用请求号 ACK）；宿主未就绪或脚本执行失败时返回 false。
    pub(crate) fn request_pause_capture(&self, capture_id: u64) -> bool {
        if capture_id == 0
            || self.state != SnapshotState::Ready
            || !self.video_command_live()
            || self.mounted_video.is_none()
            || self.video_script_ready_generation != Some(self.video_generation)
        {
            return false;
        }
        let Some(live) = &self.live else {
            return false;
        };
        let js = format!("window.__ffVideoCmd&&window.__ffVideoCmd('pausecap:{capture_id}');");
        live.eval(&js).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use crate::platform::webview::{
        FreezeOutcome, NativeWebView, VideoIpcEvent, VideoPage,
    };

    #[derive(Clone, Default)]
    struct MockLog {
        evals: Rc<RefCell<Vec<String>>>,
        focus_webview: Rc<Cell<u32>>,
        focus_parent: Rc<Cell<u32>>,
    }

    struct MockLive {
        log: MockLog,
    }

    impl NativeWebView for MockLive {
        fn set_rect(&self, _: (f64, f64), _: (f64, f64), _: f32) -> Result<(), String> {
            Ok(())
        }
        fn set_clip_rects(&self, _: Option<&[(i32, i32, u32, u32)]>) -> Result<(), String> {
            Ok(())
        }
        fn set_visible(&self, _: bool) -> Result<(), String> {
            Ok(())
        }
        fn focus_parent(&self) -> Result<(), String> {
            self.log.focus_parent.set(self.log.focus_parent.get() + 1);
            Ok(())
        }
        fn focus_webview(&self) -> Result<(), String> {
            self.log.focus_webview.set(self.log.focus_webview.get() + 1);
            Ok(())
        }
        fn load(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn eval(&self, js: &str) -> Result<(), String> {
            self.log.evals.borrow_mut().push(js.to_string());
            Ok(())
        }
        fn capture_snapshot(
            &self,
        ) -> Option<(
            async_channel::Sender<FreezeOutcome>,
            async_channel::Receiver<FreezeOutcome>,
        )> {
            None
        }
    }

    fn ready_host(log: MockLog) -> SnapshotHost {
        let mut host = SnapshotHost::new();
        host.state = SnapshotState::Ready;
        host.mounted_item = Some("item_1".into());
        host.mounted_video = Some(VideoPage {
            video_id: "v1".into(),
            file: "videos/v1.mp4".into(),
            poster: None,
            title: "示例".into(),
            autoplay: false,
            resume_ms: None,
            is_gif: false,
            native_controls: false,
        });
        host.video_generation = 3;
        host.video_script_ready_generation = Some(3);
        host.live = Some(Box::new(MockLive { log }));
        host
    }

    #[test]
    fn overlay_sync_binds_mount_generation_and_moves_focus() {
        let log = MockLog::default();
        let mut host = ready_host(log.clone());
        assert!(!host.sync_video_overlay("item_1", "v2", true, r#"{"notes":[]}"#));
        assert!(log.evals.borrow().is_empty());

        assert!(host.sync_video_overlay("item_1", "v1", true, r#"{"notes":[]}"#));
        let evals = log.evals.borrow().clone();
        assert_eq!(evals.len(), 2);
        assert!(evals[0].contains("__ffNoteSync") && evals[0].contains(r#"{"notes":[]},3"#));
        assert!(evals[1].contains("overlay:1"));
        assert_eq!(log.focus_webview.get(), 1);
        assert_eq!(log.focus_parent.get(), 0);

        assert!(host.sync_video_overlay("item_1", "v1", true, r#"{"notes":[]}"#));
        assert_eq!(log.evals.borrow().len(), 2, "同载荷不重复执行脚本");
        assert!(host.sync_video_overlay("item_1", "v1", true, r#"{"notes":[1]}"#));
        assert_eq!(log.evals.borrow().len(), 3, "载荷变化只回填不重复抢焦点");
        assert_eq!(log.focus_webview.get(), 1);

        assert!(host.sync_video_overlay("item_1", "v1", false, "{}"));
        let evals = log.evals.borrow().clone();
        assert_eq!(evals.len(), 4);
        assert!(evals[3].contains("overlay:0"));
        assert_eq!(log.focus_parent.get(), 1);
    }

    #[test]
    fn overlay_sync_waits_for_script_ready_and_resets_after_ready() {
        let log = MockLog::default();
        let mut host = ready_host(log.clone());
        host.video_script_ready_generation = None;
        assert!(!host.sync_video_overlay("item_1", "v1", true, "{}"));
        assert!(log.evals.borrow().is_empty());

        host.video_script_ready_generation = Some(3);
        assert!(host.sync_video_overlay("item_1", "v1", true, "{}"));
        let before = log.evals.borrow().len();
        let ready = r#"{"type":"video-ready","video_id":"v1","generation":3}"#;
        assert!(matches!(
            host.current_video_event(ready, "item_1", "v1"),
            Some(VideoIpcEvent::Ready { .. })
        ));
        assert!(host.sync_video_overlay("item_1", "v1", true, "{}"));
        assert_eq!(log.evals.borrow().len(), before + 2, "新脚本就绪后必须重新打开浮层");
        assert_eq!(log.focus_webview.get(), 2);
    }

    #[test]
    fn overlay_flush_and_readiness_require_ready_script_generation() {
        let log = MockLog::default();
        let mut host = ready_host(log.clone());
        if !video_webview_supported() {
            assert!(!host.video_overlay_ready("item_1", "v1"));
            assert!(!host.request_video_overlay_flush("item_1", "v1", 42));
            assert!(log.evals.borrow().is_empty());
            return;
        }
        assert!(host.video_overlay_ready("item_1", "v1"));
        assert!(host.request_video_overlay_flush("item_1", "v1", 42));
        assert_eq!(
            log.evals.borrow().last().map(String::as_str),
            Some("window.__ffVideoCmd&&window.__ffVideoCmd('overlay:flush:42');")
        );
        assert!(!host.request_video_overlay_flush("item_1", "v1", 0));
        assert!(!host.request_video_overlay_flush("item_1", "v2", 43));

        host.video_script_ready_generation = None;
        assert!(!host.video_overlay_ready("item_1", "v1"));
        assert!(!host.request_video_overlay_flush("item_1", "v1", 44));

        host.video_script_ready_generation = Some(3);
        host.state = SnapshotState::Creating;
        assert!(!host.video_overlay_ready("item_1", "v1"));
        host.state = SnapshotState::Failed("boom".into());
        assert!(!host.video_overlay_ready("item_1", "v1"));
        host.state = SnapshotState::Ready;
        assert!(host.video_overlay_ready("item_1", "v1"));
    }

    #[test]
    fn overlay_result_and_hide_are_bound_to_video_generation() {
        let log = MockLog::default();
        let mut host = ready_host(log.clone());
        assert!(host.sync_video_overlay("item_1", "v1", true, "{}"));
        let before = log.evals.borrow().len();
        host.send_video_note_result("item_1", "v2", "op1", true, "");
        assert_eq!(log.evals.borrow().len(), before, "错误视频槽位丢弃结果");
        host.send_video_note_result("item_1", "v1", "op1", false, "<坏>");
        let evals = log.evals.borrow().clone();
        assert_eq!(evals.len(), before + 1);
        assert!(evals[before].contains("__ffNoteResult(\"op1\",false,\"\\u003c坏\\u003e\",3)"));

        host.hide_video_overlay();
        let evals = log.evals.borrow().clone();
        assert_eq!(evals.last().map(String::as_str), Some("window.__ffVideoCmd&&window.__ffVideoCmd('overlay:teardown');"));
        assert_eq!(log.focus_parent.get(), 1);
        let count = evals.len();
        host.hide_video_overlay();
        assert_eq!(log.evals.borrow().len(), count, "重复隐藏不重复执行脚本");
    }
}
