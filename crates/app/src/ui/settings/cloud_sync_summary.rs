//! 云同步各步骤共用的连接摘要，只接收远端位置字段。

use fullfold_core::{CloudSyncProvider, CloudSyncTarget};

use crate::state::cloud_credentials::normalize_endpoint;
use crate::state::cloud_sync::CloudSyncPrefs;
use crate::ui::metrics::{SPACE_4, SPACE_8, SPACE_12};

use super::cloud_sync::{cloud_confirm_card, cloud_strong, ct, provider_label};
use super::rows::SettingsButtonKind;
use super::*;

pub(super) enum CloudConnectionStatus {
    Tested,
    Connected,
    Paused,
    MergeReady,
}

impl CloudConnectionStatus {
    fn label(&self) -> &'static str {
        match self {
            Self::Tested => "连接测试通过",
            Self::Connected => "已连接",
            Self::Paused => "已暂停",
            Self::MergeReady => "本机合并完成",
        }
    }
}

fn authority_looks_like_host(authority: &str) -> bool {
    if authority.starts_with('[') {
        return authority.contains(']');
    }
    let host = match authority.rsplit_once(':') {
        Some((host, port)) => {
            if host.contains(':')
                || (!port.is_empty() && !port.bytes().all(|byte| byte.is_ascii_digit()))
            {
                return false;
            }
            host
        }
        None => authority,
    };
    !host.is_empty()
        && (host.contains('.')
            || host == "localhost"
            || host.bytes().all(|byte| byte.is_ascii_digit()))
}

fn sanitized_endpoint(raw: &str) -> String {
    let trimmed = raw.trim();
    let (scheme, rest) = match trimmed.split_once("://") {
        Some((scheme, rest)) => (Some(scheme), rest),
        None => (None, trimmed),
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let tail = &rest[authority_end..];
    let clean_rest = if let Some((_, host)) = authority.rsplit_once('@') {
        format!("{host}{tail}")
    } else if rest.contains('@') && !authority_looks_like_host(authority) {
        // 非标准旧配置可能把 `/`、`?`、`#` 放进未编码的 userinfo，导致 `@` 落在首个分隔符之后。
        // 无法确认主机时保守丢弃最后一个 `@` 之前的全部内容，绝不展示疑似凭据片段。
        rest.rsplit_once('@')
            .map_or_else(|| rest.to_string(), |(_, host_and_tail)| host_and_tail.to_string())
    } else {
        rest.to_string()
    };
    let clean_rest = clean_rest.split(['?', '#']).next().unwrap_or_default();
    let endpoint = match scheme {
        Some(scheme) => format!("{scheme}://{clean_rest}"),
        None => clean_rest.to_string(),
    };
    normalize_endpoint(&endpoint)
}

pub(super) struct CloudConnectionSummary {
    provider: CloudSyncProvider,
    fields: Vec<(&'static str, String)>,
}

impl CloudConnectionSummary {
    pub(super) fn from_target(target: &CloudSyncTarget) -> Self {
        Self::new(
            target.provider,
            &target.endpoint,
            &target.bucket,
            &target.region,
            &target.prefix,
        )
    }

    pub(super) fn from_profile(profile: &CloudSyncPrefs) -> Self {
        Self::new(
            profile.provider,
            &profile.endpoint,
            &profile.bucket,
            &profile.region,
            &profile.prefix,
        )
    }

    fn new(
        provider: CloudSyncProvider,
        endpoint: &str,
        bucket: &str,
        region: &str,
        prefix: &str,
    ) -> Self {
        // 已测试的地址不能含凭据。旧配置也只展示和复制去掉登录信息、查询参数及片段的地址。
        let endpoint = sanitized_endpoint(endpoint);
        let fields = match provider {
            CloudSyncProvider::WebDav => {
                vec![("服务地址", endpoint), ("同步目录", prefix.to_owned())]
            }
            CloudSyncProvider::S3 => vec![
                ("服务端点", endpoint),
                ("存储桶", bucket.to_owned()),
                ("区域", region.to_owned()),
                ("对象前缀", prefix.to_owned()),
            ],
        };
        Self { provider, fields }
    }

    fn clipboard_text(&self) -> String {
        let mut lines = vec![provider_label(self.provider)];
        lines.extend(
            self.fields
                .iter()
                .map(|(label, value)| format!("{}: {value}", ct(label))),
        );
        lines.join("\n")
    }
}

impl AppView {
    pub(super) fn cloud_connection_summary(
        &self,
        s: &SettingsStyle,
        summary: CloudConnectionSummary,
        status: CloudConnectionStatus,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut labels = v_flex().flex_shrink_0().gap(px(SPACE_4));
        let mut values = v_flex().flex_1().min_w(px(0.)).gap(px(SPACE_4));
        for (label, value) in &summary.fields {
            labels = labels.child(t_caption().text_color(s.text2).child(ct(label)));
            values = values.child(
                t_caption()
                    .w_full()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(s.text_strong)
                    .child(value.clone()),
            );
        }

        let status_color = match status {
            CloudConnectionStatus::Paused => s.text2,
            _ => s.ok_dot,
        };
        let clipboard = summary.clipboard_text();
        let copy = self
            .cloud_hover_button(
                s,
                "set:conn:cloud:copy-summary",
                SettingsButtonKind::Ghost,
                ct("复制连接信息"),
                true,
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(clipboard.clone()));
                this.show_notice(ct("已复制连接信息"));
                cx.notify();
            }));

        cloud_confirm_card(s)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(SPACE_8))
                    .child(
                        h_flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(SPACE_8))
                            .child(cloud_strong(s, provider_label(summary.provider)))
                            .child(
                                pill(ct(status.label()), &self.palette).text_color(status_color),
                            ),
                    )
                    .child(copy),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(px(SPACE_12))
                    .child(labels)
                    .child(values),
            )
            .child(
                t_caption()
                    .text_color(s.text2)
                    .child(ct("这里的「同步目录 / 对象前缀」是云端存这个图库的文件夹/路径，不是本机图库名，不要求和图库同名；同一账号多个图库使用不同目录/前缀；已连接后修改它不会搬家。")),
            )
            .child(
                t_caption()
                    .text_color(s.text2)
                    .child(ct("不会展示或复制密码、密钥或令牌。")),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::CloudConnectionSummary;
    use crate::state::cloud_sync::CloudSyncPrefs;
    use fullfold_core::{CloudSyncProvider, CloudSyncTarget};

    fn location(provider: CloudSyncProvider) -> CloudSyncTarget {
        CloudSyncTarget {
            provider,
            endpoint: "https://example.test/dav/team/".into(),
            bucket: "photos".into(),
            region: "auto".into(),
            prefix: "Team photos".into(),
            path_style: None,
            username: "example-account".into(),
            secret: "example-secret".into(),
            session_token: Some("example-token".into()),
        }
    }

    #[test]
    fn cloud_sync_summary_has_provider_fields_and_only_copies_locations() {
        let dav = CloudConnectionSummary::from_target(&location(CloudSyncProvider::WebDav));
        assert_eq!(
            dav.fields
                .iter()
                .map(|(label, _)| *label)
                .collect::<Vec<_>>(),
            ["服务地址", "同步目录"]
        );
        let mut target = location(CloudSyncProvider::S3);
        target.prefix = "long-prefix-".repeat(14);
        let s3 = CloudConnectionSummary::from_target(&target);
        assert_eq!(
            s3.fields
                .iter()
                .map(|(label, _)| *label)
                .collect::<Vec<_>>(),
            ["服务端点", "存储桶", "区域", "对象前缀"]
        );
        assert!(s3.clipboard_text().contains(&target.prefix));
        assert!(s3.clipboard_text().contains("auto"));
        for value in [dav.clipboard_text(), s3.clipboard_text()] {
            for credential in ["example-account", "example-secret", "example-token"] {
                assert!(!value.contains(credential));
            }
        }
    }

    #[test]
    fn cloud_sync_summary_removes_sensitive_parts_from_legacy_urls() {
        let profile = CloudSyncPrefs {
            provider: CloudSyncProvider::WebDav,
            endpoint:
                "https://alice:example-password@example.test/dav/team/?token=example-token#fragment"
                    .into(),
            prefix: "Fullfold".into(),
            ..Default::default()
        };
        let summary = CloudConnectionSummary::from_profile(&profile);
        assert_eq!(summary.fields[0].1, "https://example.test/dav/team");
        let copied = summary.clipboard_text();
        for sensitive in ["alice", "example-password", "example-token", "fragment"] {
            assert!(!copied.contains(sensitive));
        }
    }

    #[test]
    fn cloud_sync_summary_strips_malformed_userinfo_and_keeps_path_at_signs() {
        let cases = [
            ("https://alice:pa?ss@example.test/dav", "https://example.test/dav"),
            ("https://alice:pa/ss@example.test/dav", "https://example.test/dav"),
            ("alice:secret@example.test/dav", "example.test/dav"),
            ("https://alice:123?ss@example.test/dav", "https://example.test/dav"),
            ("https://alice:123/ss@example.test/dav", "https://example.test/dav"),
            ("https://alice?ss@example.test/dav", "https://example.test/dav"),
            (
                "https://example.test/dav/user@example.com?email=alice@example.com",
                "https://example.test/dav/user@example.com",
            ),
            (
                "http://[::1]/dav/user@example.com",
                "http://[::1]/dav/user@example.com",
            ),
            (
                "https://[2001:db8::1]/dav/user@example.com?email=alice@example.com",
                "https://[2001:db8::1]/dav/user@example.com",
            ),
        ];
        for (raw, expected) in cases {
            let profile = CloudSyncPrefs {
                provider: CloudSyncProvider::WebDav,
                endpoint: raw.into(),
                prefix: "Fullfold".into(),
                ..Default::default()
            };
            let summary = CloudConnectionSummary::from_profile(&profile);
            assert_eq!(summary.fields[0].1, expected, "raw={raw}");
            let copied = summary.clipboard_text();
            for sensitive in ["alice", "pa?", "pa/", "secret", "email="] {
                assert!(!copied.contains(sensitive), "raw={raw} leaked {sensitive}");
            }
            if raw.contains(":123") {
                assert!(!copied.contains("123"), "raw={raw} leaked numeric password");
            }
        }
    }
}
