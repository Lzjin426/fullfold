//! 视频宿主就绪判定与暂停捕获专用 ACK 命令下发。

use super::{NativeWebView, SnapshotHost, SnapshotState, pause_video_js, video_webview_supported};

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
            "toggle" | "pause" | "seek:-5" | "seek:+5" | "vol:+5" | "vol:-5" | "mute" | "speed"
        ) {
            return;
        }
        let js = format!("window.__ffVideoCmd&&window.__ffVideoCmd('{cmd}');");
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
