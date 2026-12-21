//! 反馈时间展示：Worker / GitHub 的 UTC 时间统一换算为本机当地时间。

use chrono::{DateTime, FixedOffset, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};

const DISPLAY_FORMAT: &str = "%Y-%m-%d %H:%M";
const NAIVE_FORMATS: [&str; 6] = [
    "%Y-%m-%dT%H:%M:%S%.f",
    "%Y-%m-%d %H:%M:%S%.f",
    "%Y-%m-%dT%H:%M",
    "%Y-%m-%d %H:%M",
    "%Y/%m/%d %H:%M:%S",
    "%Y/%m/%d %H:%M",
];

/// 解析 Worker 返回的 UTC / ISO / 无时区历史时间；无时区值按 UTC 解释。
fn parse_feedback_time_utc(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let rfc_candidate = trimmed.replacen(' ', "T", 1);
    if let Ok(parsed) = DateTime::parse_from_rfc3339(&rfc_candidate) {
        return Some(parsed.with_timezone(&Utc));
    }
    if let Ok(parsed) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(parsed.with_timezone(&Utc));
    }
    let naive_text = trimmed
        .strip_suffix(" UTC")
        .or_else(|| trimmed.strip_suffix(" utc"))
        .unwrap_or(trimmed);
    for format in NAIVE_FORMATS {
        if let Ok(naive) = NaiveDateTime::parse_from_str(naive_text, format) {
            return Some(Utc.from_utc_datetime(&naive));
        }
    }
    NaiveDate::parse_from_str(naive_text, "%Y-%m-%d")
        .ok()?
        .and_hms_opt(0, 0, 0)
        .map(|naive| Utc.from_utc_datetime(&naive))
}

/// 解析失败时的安全回退：保留原有紧凑展示，不清空也不 panic。
fn fallback_feedback_time(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed
        .replace('T', " ")
        .chars()
        .take(16)
        .collect()
}

fn format_utc_in_zone<Z: TimeZone>(utc: DateTime<Utc>, zone: &Z) -> String
where
    Z::Offset: std::fmt::Display,
{
    utc.with_timezone(zone).format(DISPLAY_FORMAT).to_string()
}

/// 将反馈提交时间 / 官方回复时间格式化为本机当地时间 `YYYY-MM-DD HH:MM`。
pub(crate) fn format_feedback_time(raw: &str) -> String {
    match parse_feedback_time_utc(raw) {
        Some(utc) => format_utc_in_zone(utc, &Local),
        None => fallback_feedback_time(raw),
    }
}

/// 固定时区版本（纯函数，供跨时区/跨日边界单测与桌面、Wasm 共用同一解析链路）。
pub(crate) fn format_feedback_time_in_zone(raw: &str, offset: FixedOffset) -> String {
    match parse_feedback_time_utc(raw) {
        Some(utc) => format_utc_in_zone(utc, &offset),
        None => fallback_feedback_time(raw),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn beijing() -> FixedOffset {
        FixedOffset::east_opt(8 * 3600).expect("UTC+8")
    }

    #[test]
    fn utc_iso_and_naive_history_times_convert_to_beijing_local_time() {
        for raw in [
            "2026-12-21T11:27:00Z",
            "2026-12-21T11:27:00.123Z",
            "2026-12-21T11:27:00+00:00",
            "2026-12-21 11:27:00Z",
            "2026-12-21T19:27:00+08:00",
            "2026-12-21 11:27:00",
            "2026-12-21T11:27",
            "2026-12-21 11:27:00 UTC",
        ] {
            assert_eq!(
                format_feedback_time_in_zone(raw, beijing()),
                "2026-12-21 19:27",
                "raw={raw}"
            );
        }
    }

    #[test]
    fn conversion_handles_cross_day_forward_and_backward_and_date_only() {
        assert_eq!(
            format_feedback_time_in_zone("2026-12-21T20:30:00Z", beijing()),
            "2026-12-22 04:30"
        );
        let west_five = FixedOffset::west_opt(5 * 3600).expect("UTC-5");
        assert_eq!(
            format_feedback_time_in_zone("2026-12-21T01:15:00Z", west_five),
            "2026-12-20 20:15"
        );
        assert_eq!(
            format_feedback_time_in_zone("2026-12-21", beijing()),
            "2026-12-21 08:00"
        );
    }

    #[test]
    fn invalid_or_empty_values_fall_back_safely_without_panicking() {
        assert_eq!(format_feedback_time_in_zone("not-a-timestamp", beijing()), "not-a-timestamp");
        assert_eq!(
            format_feedback_time_in_zone("2026-12-21T11:27:00-invalid-long-tail", beijing())
                .chars()
                .count(),
            16
        );
        assert_eq!(format_feedback_time("   "), "");
        // 本机时区入口必须是合法 16 字符格式且不 panic（跨端编译/运行共用）。
        let local = format_feedback_time("2026-12-21T11:27:00Z");
        assert_eq!(local.chars().count(), 16);
        assert_eq!(local.as_bytes()[4], b'-');
        assert_eq!(local.as_bytes()[10], b' ');
        assert_eq!(local.as_bytes()[13], b':');
    }

    #[test]
    fn submit_and_reply_times_share_the_same_local_formatter_in_ui() {
        let ui = include_str!("../ui/settings/feedback.rs");
        assert!(ui.contains("detail.created_at.as_deref().map(format_feedback_time)"));
        assert!(ui.contains("reply.created_at.as_deref().map(format_feedback_time)"));
        assert!(!ui.contains("fn format_feedback_time"), "UI 不得保留旧的 UTC 截断实现");
    }
}
