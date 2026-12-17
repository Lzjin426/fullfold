//! 快照宿主页内状态同步：标注与配图入库载荷的幂等下发。

use super::*;

impl SnapshotHost {
    /// 把当前主题/标注全量推给快照页（幂等同步 `window.__ffAnno.sync`）。
    ///
    /// 载荷未变化时不重复 eval；新页面实例/切换条目后由 invalidate 强制重发。
    pub(crate) fn sync_annotations(&mut self, payload_json: &str) -> bool {
        if self.annotation_sig.as_deref() == Some(payload_json) {
            return false;
        }
        let Some(live) = &self.live else {
            return false;
        };
        let js = format!(
            "if (window.__ffAnno) {{ window.__ffAnno.sync({payload_json}); }}"
        );
        if live.eval(&js).is_ok() {
            self.annotation_sig = Some(payload_json.to_string());
            true
        } else {
            false
        }
    }

    /// 下一次 sync 必须重新下发（新页面就绪 / 切文章 / 主题切换）。
    pub(crate) fn invalidate_annotations_sync(&mut self) {
        self.annotation_sig = None;
    }

    /// 把当前文章配图状态全量推给快照页（幂等同步 `window.__ffAdopt.sync`）。
    pub(crate) fn sync_adopt(&mut self, payload_json: &str) -> bool {
        if self.adopt_sig.as_deref() == Some(payload_json) {
            return false;
        }
        let Some(live) = &self.live else {
            return false;
        };
        let js = format!(
            "if (window.__ffAdopt) {{ window.__ffAdopt.sync({payload_json}); }}"
        );
        if live.eval(&js).is_ok() {
            self.adopt_sig = Some(payload_json.to_string());
            true
        } else {
            false
        }
    }

    /// 新页面就绪 / 切文章后强制重发配图状态载荷。
    pub(crate) fn invalidate_adopt_sync(&mut self) {
        self.adopt_sig = None;
    }

    /// 在快照页定位并轻脉冲高亮某条标注（修复抽屉点击在快照模式静默失效）。
    pub(crate) fn reveal_annotation(&self, hl_id: &str) {
        let Some(live) = &self.live else {
            return;
        };
        let quoted = serde_json::to_string(hl_id).unwrap_or_else(|_| "\"\"".to_string());
        let js = format!(
            "if (window.__ffAnno) {{ window.__ffAnno.reveal({quoted}); }}"
        );
        let _ = live.eval(&js);
    }
}
