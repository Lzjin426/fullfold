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
        // 新页面就绪同样需要重新下发当前查找词并重建高亮。
        self.find_sig = None;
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

impl SnapshotHost {
    /// 把当前页内查找状态推给快照页（幂等：查询词未变不重复 eval）。
    pub(crate) fn sync_find(&mut self, open: bool, query: &str) -> bool {
        let sig = if open {
            format!("q:{query}")
        } else {
            String::new()
        };
        if self.find_sig.as_deref() == Some(sig.as_str()) {
            return false;
        }
        let Some(live) = &self.live else {
            return false;
        };
        let js = if open {
            find_search_js(query)
        } else {
            find_clear_js().to_string()
        };
        if live.eval(&js).is_ok() {
            self.find_sig = Some(sig);
            true
        } else {
            false
        }
    }

    /// 上一条 / 下一条：页面内部循环并滚动到当前命中。
    pub(crate) fn step_find(&self, delta: i32) {
        let Some(live) = &self.live else {
            return;
        };
        let _ = live.eval(&find_step_js(delta));
    }

    /// 关闭查找条 / 切回纯净阅读时清除页面内高亮。
    pub(crate) fn clear_find(&mut self) {
        let _ = self.sync_find(false, "");
    }

    /// 下一次 sync 必须重新下发当前查找词（重新进入快照时强制重搜）。
    pub(crate) fn invalidate_find_sync(&mut self) {
        self.find_sig = None;
    }
}

impl SnapshotHost {
    /// 把快照页滚到相对位置（0..1）；尚未创建/已释放时静默忽略。
    /// 脚本只拼接了格式化后的浮点数，不含任何外部输入。
    pub fn scroll_to_fraction(&self, fraction: f32) {
        let Some(live) = &self.live else {
            return;
        };
        let f = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let js = format!(
            "(() => {{
  const doc = document.documentElement;
  const max = doc ? doc.scrollHeight - window.innerHeight : 0;
  window.scrollTo(0, {f:.4} * Math.max(0, max));
}})();"
        );
        let _ = live.eval(&js);
    }

    /// 阅读器方向键/翻页键滚动快照正文（像素增量，已夹紧为有限值）。
    pub(crate) fn scroll_by_px(&self, delta: f32) {
        let Some(live) = &self.live else {
            return;
        };
        let dy = if delta.is_finite() {
            delta.clamp(-1_000_000.0, 1_000_000.0)
        } else {
            0.0
        };
        let js = format!("window.scrollBy(0, {dy:.2});");
        let _ = live.eval(&js);
    }

    /// 关闭快照页内一次性配图菜单（GPUI 侧收到 Esc 时兜底，不触碰遮挡矩阵）。
    pub(crate) fn close_snapshot_menu(&self) {
        let Some(live) = &self.live else {
            return;
        };
        let _ = live.eval("if(window.__ffAdopt&&window.__ffAdopt.close){window.__ffAdopt.close();}");
    }
}
