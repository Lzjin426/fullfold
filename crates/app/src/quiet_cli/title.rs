//! Title cleanup and safe text truncation.

/// 只清理换行与控制字符：Quiet 自己会把 `/ : * ? " < > |` 映射成全角文件名，
/// 提前抹掉可读标点只会让标题变难认。
#[doc(hidden)]
pub fn sanitize_quiet_title(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let truncated = truncate_graphemes(&collapsed, 80);
    let trimmed = truncated.trim();
    if trimmed.is_empty() {
        crate::i18n::t("未命名剪藏").to_string()
    } else {
        trimmed.to_string()
    }
}

/// 按字符截断；没超长就原样返回，超长时只在实际切口处做安全回退，
/// 不切碎 ZWJ Emoji、肤色/变体修饰、组合音标与国旗（Regional Indicator 必须成对）。
#[doc(hidden)]
pub fn truncate_graphemes(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars {
        return text.to_string();
    }
    let mut keep = max_chars;
    while keep > 0 && is_grapheme_modifier(chars[keep - 1]) {
        keep -= 1;
    }
    let mut flags = 0usize;
    let mut idx = keep;
    while idx > 0 && is_regional_indicator(chars[idx - 1]) {
        flags += 1;
        idx -= 1;
    }
    if flags % 2 == 1 {
        keep -= 1;
    }
    chars[..keep].iter().collect()
}

/// 不能作为截断末字符的修饰符：ZWJ、变体选择符、肤色、标签字符、组合音标。
fn is_grapheme_modifier(ch: char) -> bool {
    let code = ch as u32;
    ch == '\u{200d}'
        || matches!(code, 0xfe00..=0xfe0f | 0x1f3fb..=0x1f3ff | 0xe0020..=0xe007f | 0x0300..=0x036f)
}

fn is_regional_indicator(ch: char) -> bool {
    matches!(ch as u32, 0x1f1e6..=0x1f1ff)
}
