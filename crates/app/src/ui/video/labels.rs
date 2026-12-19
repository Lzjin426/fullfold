//! 视频任务链纯文案与分类（控制条时间、任务卡、原位状态行、中断确认共用）。
//!
//! 只做格式化与错误归类，便于单测；不做任何界面绘制。

use crate::video_intake::{
    VIDEO_LINK_EXPIRED_HINT, VIDEO_LOGIN_REQUIRED_HINT, bytes_label,
};

/// 失败态在界面上的归类：登录受限 / 链接失效 / 网络中断 / 其它真实原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum VideoFailureUi {
    LoginRequired,
    LinkExpired,
    Network,
    Other(String),
}

/// 按后台返回的可读失败原因归类；登录/链接失效提示继续作为单一真相源。
pub(crate) fn classify_failure(reason: &str) -> VideoFailureUi {
    if reason == crate::i18n::t(VIDEO_LOGIN_REQUIRED_HINT) || reason == VIDEO_LOGIN_REQUIRED_HINT {
        return VideoFailureUi::LoginRequired;
    }
    if reason == crate::i18n::t(VIDEO_LINK_EXPIRED_HINT) || reason == VIDEO_LINK_EXPIRED_HINT {
        return VideoFailureUi::LinkExpired;
    }
    if reason.contains("网络") || reason.to_ascii_lowercase().contains("network") {
        return VideoFailureUi::Network;
    }
    VideoFailureUi::Other(reason.to_string())
}

/// 播放器进度时间：`00:12`，超过一小时用 `h:mm:ss`。
pub(crate) fn clock(sec: f64) -> String {
    let total = if sec.is_finite() && sec > 0.0 {
        sec.floor() as u64
    } else {
        0
    };
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub(crate) fn clock_ms(ms: u64) -> String {
    clock(ms as f64 / 1000.0)
}

fn trim_unit(v: f64) -> String {
    let s = format!("{v:.1}");
    s.strip_suffix(".0").unwrap_or(&s).to_string()
}

/// 体积对：`12.6 / 30 MB`（与总量同单位，整数省略 `.0`）。
pub(crate) fn transfer_pair(downloaded: u64, total: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let t = total as f64;
    let (unit, div) = if t >= GB {
        ("GB", GB)
    } else if t >= MB {
        ("MB", MB)
    } else if t >= KB {
        ("KB", KB)
    } else {
        ("B", 1.0)
    };
    format!(
        "{} / {} {unit}",
        trim_unit(downloaded as f64 / div),
        trim_unit(t / div)
    )
}

/// 真实百分比：只有知道总量时才给数字，绝不虚报。
pub(crate) fn real_percent(downloaded: u64, total: Option<u64>) -> Option<u64> {
    total
        .filter(|t| *t > 0)
        .map(|t| (downloaded.saturating_mul(100) / t).min(100))
}

/// 文章内原位状态行「正在下载 · 42%」；总量未知时如实显示阶段/已下载体积。
pub(crate) fn working_status_label(
    downloaded: u64,
    total: Option<u64>,
    phase: &'static str,
    cancelling: bool,
) -> String {
    if cancelling {
        return crate::i18n::t("正在取消…").to_string();
    }
    if let Some(pct) = real_percent(downloaded, total) {
        return crate::i18n::tf("正在下载 · {pct}%", &[("pct", pct.to_string())]);
    }
    if downloaded > 0 {
        return crate::i18n::tf(
            "正在下载 · {size}",
            &[("size", bytes_label(downloaded))],
        );
    }
    let stage = match phase {
        "finalize" | "remux" => crate::i18n::t("整理视频…"),
        _ => crate::i18n::t("解析视频地址…"),
    };
    crate::i18n::tf("正在下载 · {stage}", &[("stage", stage.to_string())])
}

/// 任务卡补充明细 / 已取消态文案：只展示真实可得的百分比、体积或阶段。
pub(crate) fn working_card_detail(downloaded: u64, total: Option<u64>, cancelling: bool) -> String {
    if cancelling {
        return crate::i18n::t("正在取消…").to_string();
    }
    match (real_percent(downloaded, total), total.filter(|t| *t > 0)) {
        (Some(pct), Some(total)) => format!("{pct}% · {}", transfer_pair(downloaded, total)),
        _ if downloaded > 0 => crate::i18n::tf("已下载 {size}", &[("size", bytes_label(downloaded))]),
        _ => crate::i18n::t("连接中…").to_string(),
    }
}

pub(crate) fn failure_card_title(kind: &VideoFailureUi) -> String {
    match kind {
        VideoFailureUi::LoginRequired => crate::i18n::t("需要登录原网站").to_string(),
        VideoFailureUi::LinkExpired => crate::i18n::t("视频链接已失效").to_string(),
        VideoFailureUi::Network => crate::i18n::t("下载中断").to_string(),
        VideoFailureUi::Other(_) => crate::i18n::t("视频下载失败").to_string(),
    }
}

pub(crate) fn failure_card_message(kind: &VideoFailureUi) -> String {
    match kind {
        VideoFailureUi::LoginRequired => crate::i18n::t(
            "打开原网页确认登录。如果网站允许下载，也可以保存后拖入图库。",
        )
        .to_string(),
        VideoFailureUi::LinkExpired => crate::i18n::t(
            "文章与封面还在。回原网页检查视频是否仍可访问。",
        )
        .to_string(),
        VideoFailureUi::Network => {
            crate::i18n::t("网络连接中断，文章和封面已保留。").to_string()
        }
        VideoFailureUi::Other(reason) => reason.clone(),
    }
}

pub(crate) fn failure_status_label(kind: &VideoFailureUi) -> String {
    match kind {
        VideoFailureUi::LoginRequired => crate::i18n::t("需要登录原网站").to_string(),
        VideoFailureUi::LinkExpired => crate::i18n::t("视频链接已失效").to_string(),
        VideoFailureUi::Network => {
            crate::i18n::t("网络中断，文章和封面已保留").to_string()
        }
        VideoFailureUi::Other(reason) => reason.clone(),
    }
}

pub(crate) fn failure_opens_page(kind: &VideoFailureUi) -> bool {
    matches!(
        kind,
        VideoFailureUi::LoginRequired | VideoFailureUi::LinkExpired
    )
}

/// 失败时顶部轻提示：网络中断用「下载中断」，登录/失效用中性短句，其它保留真实原因。
pub(crate) fn failure_notice(kind: &VideoFailureUi, reason: &str) -> String {
    match kind {
        VideoFailureUi::LoginRequired | VideoFailureUi::LinkExpired => {
            failure_card_title(kind)
        }
        VideoFailureUi::Network => crate::i18n::t("下载中断").to_string(),
        VideoFailureUi::Other(_) => crate::i18n::tf(
            "视频下载失败：{message}",
            &[("message", reason.to_string())],
        ),
    }
}

pub(crate) fn stopped_status_label() -> String {
    crate::i18n::t("已中断，文章和封面已保留").to_string()
}

pub(crate) fn done_status_label() -> String {
    crate::i18n::t("下载完成 · 可离线播放").to_string()
}

pub(crate) fn done_card_title() -> String {
    crate::i18n::t("下载完成").to_string()
}

pub(crate) fn done_card_message(title: &str) -> String {
    crate::i18n::tf("{title} · 可离线播放", &[("title", title.to_string())])
}

pub(crate) fn done_play_label() -> String {
    crate::i18n::t("播放本地视频").to_string()
}

/// 原位完成行只在「本次会话确有完成记录」且「本地可播文件真实存在」时显示，
/// 不因关闭完成卡而消失，也不在无真实本地视频或重启后伪造完成态。
pub(crate) fn done_status_visible(completed_record: bool, ready_local_file: bool) -> bool {
    completed_record && ready_local_file
}

/// 单条下载的真实进度短语：有总量给真实百分比，否则给真实已下载量或「正在下载」。
fn interrupt_progress_phrase(downloaded: u64, total: Option<u64>) -> String {
    match real_percent(downloaded, total) {
        Some(pct) => crate::i18n::tf("已下载 {pct}%", &[("pct", pct.to_string())]),
        None if downloaded > 0 => {
            crate::i18n::tf("已下载 {size}", &[("size", bytes_label(downloaded))])
        }
        None => crate::i18n::t("正在下载").to_string(),
    }
}

/// 中断确认（退出保护 / 主动取消共用）的标题与正文。
///
/// - 单条：`已下载 42%`（真实总量）或 `已下载 12.6 MB` / `正在下载`，不造假 42%，不重复片名；
/// - 多条：按真实数量汇总全部活跃任务的进度（全部已知总量给合计真实百分比，否则给真实已下载总量），
///   绝不拿第一条冒充全部。
pub(crate) fn interrupt_copy(count: usize, tasks: &[(u64, Option<u64>)]) -> (String, String) {
    let n = count.max(tasks.len()).max(1);
    let heading = if n <= 1 {
        crate::i18n::t("中断这次下载？").to_string()
    } else {
        crate::i18n::tf("中断这 {n} 个下载？", &[("n", n.to_string())])
    };
    let body = if n <= 1 {
        let (downloaded, total) = tasks.first().copied().unwrap_or((0, None));
        let progress = interrupt_progress_phrase(downloaded, total);
        crate::i18n::tf(
            "{progress}。中断后文章和封面会保留。",
            &[("progress", progress)],
        )
    } else if tasks.len() >= n {
        let all_known = tasks.iter().all(|(_, total)| total.is_some_and(|t| t > 0));
        let sum_downloaded: u64 = tasks.iter().map(|(downloaded, _)| *downloaded).sum();
        let sum_total: u64 = tasks.iter().filter_map(|(_, total)| *total).sum();
        if all_known && sum_total > 0 {
            let pct = (sum_downloaded.saturating_mul(100) / sum_total).min(100);
            crate::i18n::tf(
                "还有 {n} 个视频正在下载，合计已下载 {pct}%。中断后文章和封面会保留。",
                &[("n", n.to_string()), ("pct", pct.to_string())],
            )
        } else if sum_downloaded > 0 {
            crate::i18n::tf(
                "还有 {n} 个视频正在下载，已下载共 {size}。中断后文章和封面会保留。",
                &[
                    ("n", n.to_string()),
                    ("size", bytes_label(sum_downloaded)),
                ],
            )
        } else {
            crate::i18n::tf(
                "还有 {n} 个视频正在下载。中断后文章和封面会保留。",
                &[("n", n.to_string())],
            )
        }
    } else {
        crate::i18n::tf(
            "还有 {n} 个视频正在下载。中断后文章和封面会保留。",
            &[("n", n.to_string())],
        )
    };
    (heading, body)
}
