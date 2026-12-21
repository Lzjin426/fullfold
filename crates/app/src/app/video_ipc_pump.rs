//! 快照/视频 IPC 通道的视频消息路由：常规校验当前挂载目标与代次，
//! 并对灯箱刚收起后旧页面排队中的草稿/冲刷消息做定向豁免（仅限已登记旧目标）。

use crate::platform::webview::{VideoIpcEvent, parse_video_ipc_message};
use crate::*;

impl AppView {
    pub(crate) fn handle_pumped_video_ipc_message(
        &mut self,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self
            .video
            .standalone
            .as_ref()
            .map(|video| (video.mount_id.clone(), video.video_id.clone()))
            .or_else(|| self.video.active_video.clone());
        let parsed = target.and_then(|(item_id, video_id)| {
            self.snapshot_webview
                .current_video_event(message, &item_id, &video_id)
        });
        let event = parsed.or_else(|| self.late_video_note_event_for_teardown(message));
        if let Some(event) = event {
            self.handle_video_ipc_event(event, window, cx);
        }
    }

    fn late_video_note_event_for_teardown(&self, message: &str) -> Option<VideoIpcEvent> {
        let teardown = self.media_notes.video_overlay_teardown_target.as_ref()?;
        let raw = parse_video_ipc_message(message);
        let late = match raw.as_ref() {
            Some(VideoIpcEvent::NoteStash { video_id, .. })
            | Some(VideoIpcEvent::NoteFlush { video_id, .. }) => {
                teardown.video_id() == Some(video_id.as_str())
            }
            _ => false,
        };
        late.then_some(raw).flatten()
    }
}
