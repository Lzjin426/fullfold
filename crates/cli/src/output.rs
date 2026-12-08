//! 输出格式：`--json` 为紧凑 JSON，否则为便于人和 AI 阅读的文本。

use fullfold_core::{ItemKind, ItemStatus};
use serde::Serialize;

use crate::errors::Result;

pub fn print_json<T: Serialize + ?Sized>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string(value)?);
    Ok(())
}

pub fn kind_name(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Article => "article",
        ItemKind::Image => "image",
        ItemKind::Video => "video",
    }
}

pub fn kind_label(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Article => "文章",
        ItemKind::Image => "图片",
        ItemKind::Video => "视频",
    }
}

pub fn status_name(status: ItemStatus) -> &'static str {
    match status {
        ItemStatus::Inbox => "inbox",
        ItemStatus::Filed => "filed",
        ItemStatus::Archived => "archived",
    }
}

pub fn status_label(status: ItemStatus) -> &'static str {
    match status {
        ItemStatus::Inbox => "收件箱",
        ItemStatus::Filed => "已整理",
        ItemStatus::Archived => "已归档",
    }
}

/// unix 毫秒 → `YYYY-MM-DD HH:MM`（UTC，避免不同机器的时区差异）。
pub fn timestamp(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|value| value.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| ms.to_string())
}

/// unix 毫秒 → `YYYY-MM-DD`。
pub fn date(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|value| value.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| ms.to_string())
}

/// 毫秒 → `m:ss`；0 表示容器没给时长。
pub fn duration(ms: u64) -> String {
    if ms == 0 {
        return "未知".to_string();
    }
    let total = (ms + 500) / 1000;
    format!("{}:{:02}", total / 60, total % 60)
}

pub fn bytes(value: u64) -> String {
    const KB: f64 = 1024.0;
    let value = value as f64;
    if value < KB {
        format!("{value:.0} B")
    } else if value < KB * KB {
        format!("{:.1} KB", value / KB)
    } else if value < KB * KB * KB {
        format!("{:.1} MB", value / KB / KB)
    } else {
        format!("{:.2} GB", value / KB / KB / KB)
    }
}

/// 按字符（不是字节）截断，返回（文本，是否截断）。
pub fn truncate_chars(value: &str, max: usize) -> (String, bool) {
    if max == 0 {
        return (value.to_string(), false);
    }
    let mut out = String::new();
    for (index, ch) in value.chars().enumerate() {
        if index >= max {
            return (out, true);
        }
        out.push(ch);
    }
    (out, false)
}
