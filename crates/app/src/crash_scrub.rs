//! 崩溃消息与位置脱敏：路径、文件名、用户名、图库标题与环境变量 → 占位符。
//!
//! 先按完整路径整体消费（支持 Windows 盘符 / UNC、Unix 绝对路径、`~`、`file://`
//! 等 URI、含空格目录与未知扩展名），再处理环境变量、用户名与独立文件名，最后
//! 限长。只保留 `crates/...` / `src/...` 这类相对源码位置，不依赖符号表。

/// 翻译引擎密钥进程内脱敏表：只保存非空密钥值用于日志/崩溃文本替换，绝不落盘。
static TRANSLATION_SECRETS: std::sync::OnceLock<std::sync::Mutex<Vec<String>>> =
    std::sync::OnceLock::new();

/// 更新要脱敏的密钥值列表（由翻译状态在加载/保存凭据时调用）。
pub(crate) fn set_translation_secrets(values: Vec<String>) {
    let list: Vec<String> = values
        .into_iter()
        .map(|v| v.trim().to_string())
        .filter(|v| v.chars().count() >= 4)
        .collect();
    let slot = TRANSLATION_SECRETS.get_or_init(|| std::sync::Mutex::new(Vec::new()));
    if let Ok(mut guard) = slot.lock() {
        *guard = list;
    }
}

/// 对任意日志/崩溃文本执行密钥脱敏（含已知密钥值、Bearer 头与常见 Key 形态）。
pub(crate) fn redact_translation_secrets(text: &str) -> String {
    let values = TRANSLATION_SECRETS
        .get()
        .and_then(|slot| slot.lock().ok().map(|g| g.clone()))
        .unwrap_or_default();
    fullfold_core::translate::redact_text(text, &values)
}

/// 脱敏消息字符上限。
pub(crate) const MAX_MESSAGE_CHARS: usize = 2000;
/// 线程名保留字符上限。
pub(crate) const MAX_THREAD_CHARS: usize = 80;
const MAX_LOCATION_CHARS: usize = 240;
const MIN_KNOWN_PATH_CHARS: usize = 3;
const MAX_FILENAME_EXT_CHARS: usize = 8;

/// 脱敏上下文：仅用于替换，绝不写入崩溃摘要或上报内容。
#[derive(Clone, Debug, Default)]
pub(crate) struct ScrubContext {
    pub home_paths: Vec<String>,
    pub user_names: Vec<String>,
    pub extra_paths: Vec<String>,
}

impl ScrubContext {
    /// 从环境变量与进程内已登记的隐私路径构造；只读取，不落盘。
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn from_system(extra_paths: Vec<String>) -> Self {
        let mut home_paths = Vec::new();
        for key in ["HOME", "USERPROFILE"] {
            if let Ok(value) = std::env::var(key)
                && !value.trim().is_empty()
            {
                home_paths.push(value);
            }
        }
        let mut user_names = Vec::new();
        for key in ["USER", "USERNAME"] {
            if let Ok(value) = std::env::var(key) {
                let trimmed = value.trim();
                if trimmed.chars().count() >= 2 {
                    user_names.push(trimmed.to_string());
                }
            }
        }
        Self {
            home_paths,
            user_names,
            extra_paths,
        }
    }
}

pub(crate) fn clean_capped(raw: &str, max_chars: usize) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    let count = trimmed.chars().count();
    if count > max_chars {
        trimmed.chars().take(max_chars).collect()
    } else {
        trimmed.to_string()
    }
}

/// 线程名脱敏：只保留安全字符并限长。
pub(crate) fn sanitize_thread(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if out.chars().count() >= MAX_THREAD_CHARS {
            break;
        }
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | ':') {
            out.push(ch);
        } else if ch.is_whitespace() {
            out.push('_');
        }
    }
    if out.is_empty() {
        "<unnamed>".to_string()
    } else {
        out
    }
}

fn has_drive_prefix(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// 位置脱敏：只保留相对 crate 源码路径（如 `crates/app/src/foo.rs:12:3`），
/// 绝对路径/用户家目录/可疑路径一律折叠为 `<redacted>`。
pub(crate) fn sanitize_location(raw: &str) -> String {
    let normalized: String = raw
        .trim()
        .replace('\\', "/")
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    if normalized.is_empty() {
        return "<unknown>".to_string();
    }
    if normalized == "<unknown>" {
        return normalized;
    }
    let candidate = if let Some(ix) = normalized.find("/crates/") {
        &normalized[ix + 1..]
    } else if normalized.starts_with("crates/") || normalized.starts_with("src/") {
        normalized.as_str()
    } else if normalized.starts_with('/')
        || normalized.starts_with("//")
        || has_drive_prefix(&normalized)
        || normalized.split('/').any(|part| part == "..")
    {
        return "<redacted>".to_string();
    } else if let Some(ix) = normalized.find("/src/") {
        &normalized[ix + 1..]
    } else {
        normalized.as_str()
    };
    let lowered = candidate.to_ascii_lowercase();
    if lowered.contains("/users/")
        || lowered.contains("/home/")
        || lowered.contains("/root/")
        || lowered.contains("/private/")
        || lowered.contains('\\')
        || !candidate
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '/' | '_' | '-' | ':'))
    {
        return "<redacted>".to_string();
    }
    if candidate.chars().count() > MAX_LOCATION_CHARS {
        candidate.chars().take(MAX_LOCATION_CHARS).collect()
    } else {
        candidate.to_string()
    }
}

fn find_chars_ci(hay: &[char], needle: &[char], from: usize) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() + from {
        return None;
    }
    (from..=hay.len() - needle.len()).find(|&ix| {
        hay[ix..ix + needle.len()]
            .iter()
            .zip(needle)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
    })
}

fn replace_word_ci(haystack: &str, needle: &str, replacement: &str) -> String {
    let needle = needle.trim();
    if needle.is_empty() {
        return haystack.to_string();
    }
    let mut out = String::with_capacity(haystack.len());
    let mut cursor = 0usize;
    let bytes = haystack.as_bytes();
    let lowered_hay = haystack.to_ascii_lowercase();
    let lowered_needle = needle.to_ascii_lowercase();
    while let Some(rel) = lowered_hay[cursor..].find(&lowered_needle) {
        let ix = cursor + rel;
        let end = ix + needle.len();
        if end > haystack.len() {
            break;
        }
        let before_ok = ix == 0
            || !bytes
                .get(ix.wrapping_sub(1))
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
        let after_ok = end >= bytes.len()
            || !bytes
                .get(end)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
        out.push_str(&haystack[cursor..ix]);
        if before_ok && after_ok {
            out.push_str(replacement);
        } else {
            out.push_str(&haystack[ix..end]);
        }
        cursor = end;
    }
    out.push_str(&haystack[cursor..]);
    out
}

fn is_cjk_punct(ch: char) -> bool {
    matches!(
        ch,
        '；' | '，' | '。' | '！' | '？' | '：' | '）' | '（' | '】' | '【' | '》' | '《' | '、'
            | '「' | '」' | '『' | '』'
    )
}

fn is_hard_delimiter(ch: char) -> bool {
    ch.is_control()
        || is_cjk_punct(ch)
        || matches!(
            ch,
            '"' | '\'' | '`' | '<' | '>' | '|' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';'
        )
}

fn is_file_run_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '.' | '_' | '-')
}

fn source_token_core(token: &str) -> &str {
    token.trim_matches(|c: char| {
        !(c.is_alphanumeric() || matches!(c, '.' | '/' | '\\' | ':' | '_' | '-'))
    })
}

fn is_source_relative_token(token: &str) -> bool {
    let core = source_token_core(token);
    let lowered = core.to_ascii_lowercase();
    let rest = lowered
        .strip_prefix("crates/")
        .or_else(|| lowered.strip_prefix("crates\\"))
        .or_else(|| lowered.strip_prefix("src/"))
        .or_else(|| lowered.strip_prefix("src\\"));
    rest.is_some_and(|rest| {
        !rest.is_empty()
            && core.chars().all(|ch| {
                ch.is_ascii_alphanumeric() || matches!(ch, '.' | '/' | '\\' | ':' | '_' | '-')
            })
    })
}

fn looks_like_filename(core: &str) -> bool {
    if core.is_empty() || is_source_relative_token(core) {
        return false;
    }
    let trimmed = core.trim_matches('.');
    if trimmed.is_empty() {
        return false;
    }
    if core.starts_with('.') && !trimmed.contains('.') {
        return trimmed
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-'));
    }
    let Some((stem, ext)) = trimmed.rsplit_once('.') else {
        return false;
    };
    if stem.is_empty()
        || ext.is_empty()
        || ext.chars().count() > MAX_FILENAME_EXT_CHARS
        || !ext.chars().all(|ch| ch.is_ascii_alphanumeric())
        || ext.chars().all(|ch| ch.is_ascii_digit())
    {
        return false;
    }
    stem.chars()
        .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.'))
}

fn path_boundary(chars: &[char], ix: usize) -> bool {
    ix == 0 || {
        let prev = chars[ix - 1];
        !prev.is_ascii_alphanumeric() && !matches!(prev, '_' | '.' | '~' | '/' | '\\')
    }
}

fn token_continues_path(token: &[char], prev_segment: &[char], prev_char: char) -> bool {
    if token.is_empty() {
        return false;
    }
    if token.iter().any(|&c| c == '/' || c == '\\') {
        return true;
    }
    if matches!(prev_char, '/' | '\\') {
        return true;
    }
    let token_str: String = token.iter().collect();
    let trimmed = token_str.trim_end_matches('.');
    if trimmed.contains('.') && looks_like_filename(trimmed) {
        return true;
    }
    let segment_has_dot = prev_segment.contains(&'.');
    if !segment_has_dot
        && token.iter().all(|&c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '~' | '%' | '+' | '@')
        })
    {
        return true;
    }
    false
}

/// 从路径中段（前缀之后）继续消费剩余路径段，允许目录名含空格，遇到硬边界/普通正文停止。
fn consume_path_end(chars: &[char], mut ix: usize) -> usize {
    let mut segment_start = ix;
    loop {
        while ix < chars.len() {
            let ch = chars[ix];
            if ch == '/' || ch == '\\' {
                ix += 1;
                segment_start = ix;
                continue;
            }
            if is_hard_delimiter(ch) || ch.is_whitespace() {
                break;
            }
            ix += 1;
        }
        if ix >= chars.len() {
            return ix;
        }
        if chars[ix] != ' ' {
            return ix;
        }
        let mut next = ix;
        while next < chars.len() && chars[next] == ' ' {
            next += 1;
        }
        if next >= chars.len()
            || is_hard_delimiter(chars[next])
            || chars[next].is_whitespace()
        {
            return ix;
        }
        let mut token_end = next;
        while token_end < chars.len()
            && !is_hard_delimiter(chars[token_end])
            && !chars[token_end].is_whitespace()
        {
            token_end += 1;
        }
        let token = &chars[next..token_end];
        let prev_segment = if segment_start <= ix {
            &chars[segment_start..ix]
        } else {
            &[]
        };
        let prev_char = chars[ix - 1];
        if token_continues_path(token, prev_segment, prev_char) {
            ix = next;
        } else {
            return ix;
        }
    }
}

fn replace_known_path(chars: &[char], needle: &str) -> Vec<char> {
    let needle_chars: Vec<char> = needle.chars().collect();
    if needle_chars.is_empty() {
        return chars.to_vec();
    }
    let mut out = Vec::with_capacity(chars.len());
    let mut cursor = 0usize;
    while let Some(pos) = find_chars_ci(chars, &needle_chars, cursor) {
        out.extend_from_slice(&chars[cursor..pos]);
        let after = pos + needle_chars.len();
        let end = if chars.get(after).is_some_and(|ch| ch.is_whitespace()) {
            after
        } else {
            consume_path_end(chars, after).max(after)
        };
        out.push('<');
        out.push('p');
        out.push('a');
        out.push('t');
        out.push('h');
        out.push('>');
        cursor = end;
    }
    out.extend_from_slice(&chars[cursor..]);
    out
}

fn scrub_known_paths(input: &str, ctx: &ScrubContext) -> String {
    let mut chars: Vec<char> = input.chars().collect();
    let mut seen = std::collections::BTreeSet::new();
    for raw in ctx.home_paths.iter().chain(ctx.extra_paths.iter()) {
        let trimmed = raw.trim().trim_end_matches(['/', '\\']);
        if trimmed.chars().count() < MIN_KNOWN_PATH_CHARS {
            continue;
        }
        let variants = [
            trimmed.to_string(),
            trimmed.replace('\\', "/"),
            trimmed.replace('/', "\\"),
        ];
        for variant in variants {
            if variant.chars().count() < MIN_KNOWN_PATH_CHARS || !seen.insert(variant.clone()) {
                continue;
            }
            chars = replace_known_path(&chars, &variant);
        }
    }
    chars.into_iter().collect()
}

fn scheme_start(chars: &[char], ix: usize) -> Option<usize> {
    if !path_boundary(chars, ix) || !chars[ix].is_ascii_alphabetic() {
        return None;
    }
    let mut j = ix + 1;
    while j < chars.len()
        && (chars[j].is_ascii_alphanumeric() || matches!(chars[j], '+' | '-' | '.'))
    {
        j += 1;
    }
    if j + 2 < chars.len() && chars[j] == ':' && chars[j + 1] == '/' && chars[j + 2] == '/' {
        Some(j + 3)
    } else {
        None
    }
}

fn path_start_end(chars: &[char], ix: usize) -> Option<usize> {
    if let Some(after_scheme) = scheme_start(chars, ix) {
        return Some(consume_path_end(chars, after_scheme));
    }
    let ch = chars[ix];
    if path_boundary(chars, ix)
        && ch.is_ascii_alphabetic()
        && ix + 2 < chars.len()
        && chars[ix + 1] == ':'
        && matches!(chars[ix + 2], '\\' | '/')
    {
        return Some(consume_path_end(chars, ix + 3));
    }
    if path_boundary(chars, ix)
        && ch == '\\'
        && ix + 1 < chars.len()
        && chars[ix + 1] == '\\'
    {
        return Some(consume_path_end(chars, ix + 2));
    }
    if path_boundary(chars, ix)
        && ch == '/'
        && ix + 1 < chars.len()
        && chars[ix + 1] != '/'
        && !chars[ix + 1].is_whitespace()
        && !is_hard_delimiter(chars[ix + 1])
    {
        return Some(consume_path_end(chars, ix + 1));
    }
    if ch == '~' {
        let mut j = ix + 1;
        while j < chars.len()
            && (chars[j].is_ascii_alphanumeric() || matches!(chars[j], '_' | '-'))
        {
            j += 1;
        }
        if j < chars.len() && matches!(chars[j], '/' | '\\') {
            return Some(consume_path_end(chars, ix + 1));
        }
    }
    None
}

/// 把文本中的绝对路径/盘符/UNC/`~`/URI 整体替换为 `<path>`（含空格目录与未知扩展名）。
fn scrub_paths(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut ix = 0usize;
    while ix < chars.len() {
        // 已生成的 `<path>` 后面若紧跟残留路径段，一并消费，避免二次泄漏。
        if chars[ix] == '<'
            && chars.get(ix + 1) == Some(&'p')
            && chars.get(ix + 2) == Some(&'a')
            && chars.get(ix + 3) == Some(&'t')
            && chars.get(ix + 4) == Some(&'h')
            && chars.get(ix + 5) == Some(&'>')
        {
            let end = consume_path_end(&chars, ix + 6);
            out.push_str("<path>");
            ix = end;
            continue;
        }
        if let Some(end) = path_start_end(&chars, ix) {
            out.push_str("<path>");
            ix = end;
            continue;
        }
        out.push(chars[ix]);
        ix += 1;
    }
    out
}

/// 把文本中任意位置的环境变量 `$NAME` 与 `KEY=VALUE` 赋值替换为 `<env>`。
fn scrub_env_segments(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut ix = 0usize;
    while ix < chars.len() {
        let ch = chars[ix];
        if ch == '$' {
            let mut end = ix + 1;
            while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '_') {
                end += 1;
            }
            if end > ix + 1 {
                out.push_str("<env>");
                ix = end;
                continue;
            }
        }
        if ch.is_ascii_uppercase() {
            let mut end = ix + 1;
            while end < chars.len()
                && (chars[end].is_ascii_uppercase()
                    || chars[end].is_ascii_digit()
                    || chars[end] == '_')
            {
                end += 1;
            }
            if end < chars.len() && chars[end] == '=' && end - ix >= 3 {
                let mut value_end = end + 1;
                while value_end < chars.len()
                    && !chars[value_end].is_whitespace()
                    && !is_cjk_punct(chars[value_end])
                    && !matches!(chars[value_end], '"' | '\'' | '`' | '<' | '>' | ')' | ']' | '}')
                {
                    value_end += 1;
                }
                out.push_str("<env>");
                ix = value_end;
                continue;
            }
        }
        out.push(ch);
        ix += 1;
    }
    out
}

fn scrub_token(token: &str) -> String {
    if is_source_relative_token(token) {
        return token.to_string();
    }
    if token.contains('\\') || token.contains('/') {
        let core = source_token_core(token);
        if core.contains('\\') || core.contains('/') {
            let start = token.find(core).unwrap_or(0);
            let lead = &token[..start];
            let trail = &token[start + core.len()..];
            return format!("{lead}<path>{trail}");
        }
    }
    let chars: Vec<char> = token.chars().collect();
    let mut out = String::with_capacity(token.len());
    let mut ix = 0usize;
    while ix < chars.len() {
        if is_file_run_char(chars[ix]) {
            let mut end = ix + 1;
            while end < chars.len() && is_file_run_char(chars[end]) {
                end += 1;
            }
            let run: String = chars[ix..end].iter().collect();
            if looks_like_filename(&run) {
                out.push_str("<file>");
            } else {
                out.push_str(&run);
            }
            ix = end;
        } else {
            out.push(chars[ix]);
            ix += 1;
        }
    }
    out
}

/// 消息脱敏：剔除已知隐私路径/家目录/用户名/图库标题/绝对路径/文件名/env 变量，并限长。
pub(crate) fn sanitize_message(raw: &str, ctx: &ScrubContext) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut text = scrub_known_paths(&cleaned, ctx);
    text = scrub_paths(&text);
    for user in ctx.user_names.iter().filter(|name| name.trim().chars().count() >= 2) {
        text = replace_word_ci(&text, user, "<user>");
    }
    text = scrub_env_segments(&text);
    text = redact_translation_secrets(&text);
    let mut out = String::new();
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&scrub_token(word));
    }
    let count = out.chars().count();
    if count > MAX_MESSAGE_CHARS {
        let mut truncated: String = out.chars().take(MAX_MESSAGE_CHARS - 1).collect();
        truncated.push('…');
        truncated
    } else {
        out
    }
}
