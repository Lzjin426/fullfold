//! 正文原位视频块的在线播放决策与在线失败/无直链交互行。
//!
//! 纯决策函数不发任何网络请求：只有已保存的 `media_url` 通过公网校验且不是明显的
//! 分片清单时，才在用户点击后允许原位在线播放；本地文件始终优先。

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::AppView;
use crate::api::ItemVideo;
use crate::bg::Job;
use crate::palette::{Palette, RADIUS_CONTROL, alpha_mul};
use crate::state::video::InlinePlayError;

/// 静息态点击语义：本地可播优先，其次在线播放，否则保留原「下载并播放」入口。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum InlineBlockAction {
    LocalPlay,
    OnlinePlay,
    /// 无可用公开直链：保留既有下载入口，并展示准确原因与原网页路径。
    DownloadOnly,
}

/// 静息态决策（纯函数，绝不发起网络请求或下载）。
pub(crate) fn inline_block_action(ready: bool, video: &ItemVideo) -> InlineBlockAction {
    if ready {
        return InlineBlockAction::LocalPlay;
    }
    if crate::snapshot_webview::video_webview_supported()
        && crate::platform::webview::remote_media::online_media_url(video).is_some()
    {
        return InlineBlockAction::OnlinePlay;
    }
    InlineBlockAction::DownloadOnly
}

/// 无可用在线入口时的界面提示：平台不支持内嵌播放与直链受限分别说清楚。
pub(crate) fn no_direct_link_hint(video: &ItemVideo) -> &'static str {
    if !crate::snapshot_webview::video_webview_supported() {
        "当前平台不支持正文内嵌在线播放，可下载到本地或在原网页查看"
    } else {
        crate::platform::webview::remote_media::no_direct_link_reason(video)
    }
}

/// 在线播放失败覆盖层文案：网络路由阻断使用独立准确提示（引导回原网页），
/// 其余在线失败沿用通用说明。
pub(crate) fn online_error_message(network_blocked: bool) -> &'static str {
    if network_blocked {
        crate::platform::webview::remote_media::NETWORK_BLOCKED_MESSAGE
    } else {
        "在线视频加载失败：可能是链接已过期、需要登录、站点受限或格式不支持。可打开原网页查看，或下载到本地。"
    }
}

/// 优先使用视频自身原页，回退条目来源页；只接受 http(s)。
pub(crate) fn open_page_url(video_page_url: &str, item_source_url: Option<&str>) -> Option<String> {
    let raw = [Some(video_page_url), item_source_url]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|url| !url.is_empty())?;
    let lower = raw.to_ascii_lowercase();
    let http = lower.starts_with("http://") || lower.starts_with("https://");
    (http && !raw.chars().any(|c| c.is_control() || c.is_whitespace())).then(|| raw.to_string())
}

/// 下载失败行可用的原网页：复用 [`open_page_url`] 的 http(s) 校验，并拒绝把视频文件直链
/// （媒体直链本身或直链媒体扩展名）冒充原网页；无可用原页时返回 `None`。
pub(crate) fn failure_source_page_url(
    video_page_url: &str,
    video_media_url: Option<&str>,
    item_source_url: Option<&str>,
) -> Option<String> {
    let is_media = |url: &str| {
        let url = url.trim();
        !url.is_empty()
            && (crate::video_intake::is_direct_media(url)
                || video_media_url.is_some_and(|media| media.trim().eq_ignore_ascii_case(url)))
    };
    let video_page = (!is_media(video_page_url)).then_some(video_page_url);
    let item_page = item_source_url.filter(|url| !is_media(url));
    open_page_url(video_page.unwrap_or(""), item_page)
}

/// 下载失败行是否提供「打开原网页」入口：登录提示与链接可能失效提示共用同一入口与校验。
pub(crate) fn failure_row_offers_source_page(reason: &str) -> bool {
    reason == crate::i18n::t(crate::video_intake::VIDEO_LOGIN_REQUIRED_HINT)
        || reason == crate::i18n::t(crate::video_intake::VIDEO_LINK_EXPIRED_HINT)
}

fn open_source_button(
    color: Hsla,
    weak: WeakEntity<AppView>,
    item_id: String,
    vid: String,
    id_prefix: &'static str,
    url: String,
) -> impl IntoElement {
    div()
        .id(ElementId::Name(format!("{id_prefix}:{item_id}:{vid}").into()))
        .flex_shrink_0()
        .cursor_pointer()
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .hover(|s| s.underline())
        .child(crate::i18n::t("打开原网页"))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            let _ = weak.update(cx, |app, cx| {
                app.bg.send(Job::OpenUrl(url.clone()));
                cx.notify();
            });
        })
}

/// 在线播放可用的静息态：显式「下载到本地」次入口（下载必须由用户单独点击）。
pub(crate) fn render_online_download_row(
    p: Palette,
    weak: WeakEntity<AppView>,
    item_id: String,
    vid: String,
    _is_first_video: bool,
    expected_bytes: Option<u64>,
) -> Div {
    let size_part = expected_bytes
        .filter(|bytes| *bytes > 0)
        .map(|bytes| format!(" · {}", crate::video_intake::bytes_label(bytes)))
        .unwrap_or_default();
    let label = format!("{}{}", crate::i18n::t("下载到本地"), size_part);
    let (weak_click, did, dvid) = (weak, item_id.clone(), vid.clone());
    h_flex()
        .w_full()
        .justify_end()
        .child(
            div()
                .id(ElementId::Name(format!("rv:odl:{item_id}:{vid}").into()))
                .px(px(10.))
                .h(px(26.))
                .rounded(px(RADIUS_CONTROL))
                .border_1()
                .border_color(alpha_mul(p.card_border, 0.9))
                .hover(|s| s.bg(alpha_mul(p.text, 0.06)))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(p.text_secondary)
                .child(label)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let _ = weak_click.update(cx, |app, cx| {
                        app.start_video_download_at(
                            did.clone(),
                            Some(dvid.clone()),
                            false,
                            false,
                            cx,
                        );
                    });
                }),
        )
}

/// 无公开直链/受限：准确原因 + 打开原网页（保留块上的既有下载入口，不自动改为下载）。
pub(crate) fn render_no_direct_link_row(
    p: Palette,
    weak: WeakEntity<AppView>,
    item_id: String,
    vid: String,
    reason: &'static str,
    page_url: Option<String>,
) -> Div {
    let mut row = h_flex()
        .w_full()
        .px(px(10.))
        .py(px(7.))
        .gap(px(8.))
        .items_center()
        .justify_between()
        .bg(alpha_mul(p.text, if p.is_dark { 0.05 } else { 0.04 }))
        .text_size(px(12.))
        .text_color(p.text_secondary)
        .child(div().flex_1().min_w(px(0.)).child(crate::i18n::t(reason).to_string()));
    if let Some(url) = page_url {
        row = row.child(open_source_button(p.accent, weak, item_id, vid, "rv:nsrc", url));
    }
    row
}

/// 在线播放失败覆盖层：重试只重新激活在线播放（不变成下载），并始终提供打开原网页。
pub(crate) fn render_online_error_overlay(
    error: &InlinePlayError,
    item_id: &str,
    vid: &str,
    page_url: Option<String>,
    accent: Hsla,
    weak: WeakEntity<AppView>,
) -> Div {
    let mut actions = h_flex().items_center().gap(px(8.));
    let (weak_retry, rid, rvid) = (weak.clone(), item_id.to_string(), vid.to_string());
    actions = actions.child(
        div()
            .id(ElementId::Name(format!("rv:oretry:{item_id}:{vid}").into()))
            .px(px(12.))
            .h(px(28.))
            .rounded(px(RADIUS_CONTROL))
            .bg(accent)
            .hover(|s| s.opacity(0.9))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(white())
            .child(crate::i18n::t("重试在线播放"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let _ = weak_retry.update(cx, |app, cx| {
                    app.activate_inline_video(rid.clone(), rvid.clone(), cx);
                });
            }),
    );
    if let Some(url) = page_url {
        actions = actions.child(open_source_button(
            hsla(0., 0., 1., 0.92),
            weak.clone(),
            item_id.to_string(),
            vid.to_string(),
            "rv:osrc",
            url,
        ));
    }
    let (weak_close, cid, cvid) = (weak, item_id.to_string(), vid.to_string());
    actions = actions.child(
        div()
            .id(ElementId::Name(format!("rv:oclose:{item_id}:{vid}").into()))
            .px(px(10.))
            .h(px(28.))
            .rounded(px(RADIUS_CONTROL))
            .bg(hsla(0., 0., 1., 0.14))
            .hover(|s| s.bg(hsla(0., 0., 1., 0.24)))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_size(px(12.))
            .text_color(hsla(0., 0., 1., 0.90))
            .child(crate::i18n::t("关闭"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let _ = weak_close.update(cx, |app, cx| {
                    app.video.deactivate_video();
                    app.video.clear_inline_play_error();
                    let _ = (&cid, &cvid);
                    app.notify_reader_text_view(cx);
                    cx.notify();
                });
            }),
    );
    v_flex()
        .absolute()
        .inset_0()
        .items_center()
        .justify_center()
        .p(px(16.))
        .child(
            v_flex()
                .max_w(px(420.))
                .px(px(16.))
                .py(px(12.))
                .gap(px(10.))
                .items_center()
                .bg(hsla(0., 0., 0., 0.80))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(0., 0., 1., 0.95))
                        .child(error.message.clone()),
                )
                .child(actions),
        )
}
