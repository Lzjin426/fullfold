//! 重抓确认后的后台落盘：核对库身份/请求号/条目版本后才执行。

use super::video_ops::VideoDownloadTracker;
use super::*;
use std::time::Duration;

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_apply_recapture(
    backend: &Option<SharedBackend>,
    tx: &MsgSink,
    library_stamp: String,
    request_id: u64,
    item_version: String,
    item_id: ItemId,
    payload: CapturePayload,
    choice: fullfold_core::recapture::RecaptureChoice,
) {
    match backend {
        Some(b) if backend_library_stamp(b) == library_stamp => {
            let backend = b.clone();
            let tx = tx.clone();
            let _ = thread::Builder::new()
                .name("fullfold-recapture".into())
                .spawn(move || {
                    let result = (|| {
                        let item = backend.item(&item_id).map_err(err)?;
                        if item_version_token(&item) != item_version {
                            return Err("原条目已被修改或删除，请重新抓取后再确认".into());
                        }
                        let mut noop = |_: ImportProgress| {};
                        backend
                            .apply_article_recapture(&item_id, &payload, choice, &mut noop)
                            .map_err(err)
                    })();
                    let _ = tx.send(Msg::RecaptureApplied {
                        library_stamp,
                        request_id,
                        item_id,
                        choice,
                        result,
                    });
                });
        }
        _ => {
            let _ = tx.send(Msg::RecaptureApplied {
                library_stamp,
                request_id,
                item_id,
                choice,
                result: Err(crate::i18n::t("图库已切换或尚未打开图库").into()),
            });
        }
    }
}

/// 命中同来源旧剪藏且需用户决定时立即回给扩展的轻量报告。
/// 不阻塞等待桌面弹窗（扩展 HTTP 超时 45s，桥等待上限 90s）：告知条目已存在即可。
pub(super) fn recapture_prompt_report(item_id: fullfold_core::ItemId) -> CaptureReport {
    CaptureReport {
        duplicates: 1,
        items: vec![item_id],
        ..Default::default()
    }
}

/// 先有界等待下载线程停稳；确认全部结束后才清理临时文件与锁。
/// 超时说明仍有下载持有租约：保留任务目录与锁给下次打开维护回收，绝不与在飞写入者抢删。
pub(super) fn wait_for_video_downloads_and_cleanup(
    tracker: &VideoDownloadTracker,
    timeout: Duration,
    cleanup: impl FnOnce() -> usize,
) -> (bool, usize) {
    let all_stopped = tracker.wait_idle(timeout);
    let cleaned = if all_stopped { cleanup() } else { 0 };
    (all_stopped, cleaned)
}

