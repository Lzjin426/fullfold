//! 意见反馈诊断日志脱敏：先替换 URL，再按键名脱敏敏感值，最后截断各平台本地路径。

/// 找出 Windows 盘符路径（`C:\` / `C:/`）起点：排除 `http://` 等协议前缀。
fn find_drive_path(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    for index in 0..bytes.len().saturating_sub(2) {
        let is_drive = bytes[index].is_ascii_alphabetic()
            && bytes[index + 1] == b':'
            && (bytes[index + 2] == b'\\' || bytes[index + 2] == b'/');
        if !is_drive {
            continue;
        }
        // `http://` / `file://` 里字母后紧跟 `:/` 属于协议而非盘符。
        if index > 0 && bytes[index - 1].is_ascii_alphabetic() {
            continue;
        }
        return Some(index);
    }
    None
}

fn token_is_secret(token: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "sk-",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "glpat-",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxr-",
        "AKIA",
        "AIza",
    ];
    if PREFIXES.iter().any(|prefix| token.starts_with(prefix)) {
        return true;
    }
    // `token=sk-...` / `api_key:ghp_...` 这类带键名的写法也要脱敏。
    let value = split_key_separator(token)
        .map(|(sep, _, _)| {
            token[sep + 1..].trim_matches(|c: char| {
                c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | '}' | ']' | ')')
            })
        })
        .unwrap_or("");
    !value.is_empty() && PREFIXES.iter().any(|prefix| value.starts_with(prefix))
}

/// 敏感字段键名（小写、`-` 归一为 `_`）→ 值一律脱敏。
fn is_sensitive_key(key: &str) -> bool {
    matches!(
        key,
        "cookie"
            | "set_cookie"
            | "session"
            | "session_id"
            | "sessionid"
            | "authorization"
            | "auth"
            | "proxy_authorization"
            | "password"
            | "passwd"
            | "pwd"
            | "secret"
            | "client_secret"
            | "token"
            | "access_token"
            | "refresh_token"
            | "id_token"
            | "api_key"
            | "apikey"
            | "x_api_key"
            | "credential"
            | "credentials"
            | "private_key"
            | "bearer"
    )
}

/// 值应视为本地路径的键名（绝对路径之外的相对路径 / 文档标题也截断）。
fn is_path_key(key: &str) -> bool {
    matches!(
        key,
        "path"
            | "file"
            | "file_path"
            | "filepath"
            | "doc"
            | "doc_path"
            | "quiet_path"
            | "source_path"
            | "dir"
            | "directory"
            | "folder"
            | "note"
            | "note_path"
            | "location"
            | "log_file"
    )
}

/// 定位键值分隔符（`=` 或 `:`），返回 `(分隔符字节下标, 归一化键名, 值起始下标)`。
fn split_key_separator(token: &str) -> Option<(usize, String, usize)> {
    let sep = token.find(|c| c == '=' || c == ':')?;
    let raw_key = token[..sep]
        .trim_start_matches(|c: char| matches!(c, '"' | '\'' | '{' | '[' | '(' | ',' | ';' | '<'));
    let key = raw_key
        .trim_end_matches(|c: char| matches!(c, '"' | '\'' | '}' | ']' | ')' | ',' | ';'))
        .to_ascii_lowercase()
        .replace('-', "_");
    if key.is_empty() {
        return None;
    }
    Some((sep, key, sep + 1))
}

fn value_is_empty(raw: &str) -> bool {
    raw.trim_matches(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | '}' | ']' | ')')
    })
    .is_empty()
}

const PATH_MARKERS: &[&str] = &[
    "/Users/",
    "/home/",
    "/private/",
    "/var/folders/",
    "/tmp/",
    "/etc/",
    "/var/",
    "/opt/",
    "/Volumes/",
    "/mnt/",
    "/run/",
    "/media/",
    "/root/",
    "file://",
    "~/",
    "\\\\",
];

fn find_path_marker(token: &str) -> Option<usize> {
    let mut best = find_drive_path(token);
    for marker in PATH_MARKERS {
        if let Some(index) = token.find(marker) {
            best = Some(best.map_or(index, |current| current.min(index)));
        }
    }
    best
}

/// 相对路径 / 多段路径令牌：含路径分隔符且含实际字符，排除 URL 与占位符。
fn looks_like_relative_path(token: &str) -> bool {
    if token.contains("://") || token.starts_with('<') || token.starts_with("</") {
        return false;
    }
    if !token.contains('/') && !token.contains('\\') {
        return false;
    }
    let trimmed = token.trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';'
        )
    });
    trimmed.chars().any(|c| c.is_alphanumeric())
}

fn append_path_cut(mut out: String, prefix: &str) -> String {
    out.push_str(prefix);
    if !out.is_empty() && !out.ends_with(char::is_whitespace) {
        out.push(' ');
    }
    out.push_str("<path>");
    out
}

/// 单行脱敏核心：先替换 URL（避免路径截断保留 URL 域名前缀），再按键名脱敏
/// cookie / session / authorization / password / api_key / token 等敏感值，
/// 最后截断任一平台绝对路径、`~/` 与相对路径令牌（含带空格的用户名目录）。
fn redact_tokens(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut redact_next = false;
    let mut redact_path_next = false;
    for part in line.split_inclusive(|c: char| c.is_whitespace()) {
        let (token, trailing) = match part.find(|c: char| c.is_whitespace()) {
            Some(index) => (&part[..index], &part[index..]),
            None => (part, ""),
        };
        if token.is_empty() {
            out.push_str(part);
            continue;
        }
        if redact_path_next {
            redact_path_next = false;
            return append_path_cut(out, "<path>");
        }
        if redact_next {
            if matches!(
                token.to_ascii_lowercase().as_str(),
                "bearer" | "basic" | "digest" | "token"
            ) {
                out.push_str(token);
                out.push_str(trailing);
                continue;
            }
            redact_next = false;
            out.push_str("<redacted>");
            out.push_str(trailing);
            continue;
        }

        // 1. 先识别 URL，整段替换避免域名或 URL 内路径被截断后泄漏。
        if token.contains("://") && !token.contains("file://") {
            out.push_str("<url>");
            out.push_str(trailing);
            continue;
        }

        // 2. 敏感键名：`password=...` / `Cookie: ...` / `"token":"..."` 等一律脱敏值。
        if let Some((sep, key, value_start)) = split_key_separator(token) {
            if is_sensitive_key(&key) {
                if value_is_empty(&token[value_start..]) {
                    out.push_str(&token[..=sep]);
                    out.push_str(trailing);
                    redact_next = true;
                } else {
                    out.push_str(&token[..=sep]);
                    out.push_str("<redacted>");
                    if token.ends_with(trailing) {
                        out.push_str(trailing);
                    }
                }
                continue;
            }
            if is_path_key(&key) {
                return append_path_cut(out, &token[..=sep]);
            }
        }
        if let Some((sep, key, _)) = split_key_separator(token) {
            if is_path_key(&key) {
                return append_path_cut(out, &token[..=sep]);
            }
            let _ = sep;
        } else {
            let key = token
                .trim_matches(|c: char| matches!(c, '"' | '\'' | '{' | '[' | '(' | ',' | ';' | '<'))
                .to_ascii_lowercase()
                .replace('-', "_");
            if is_sensitive_key(&key) {
                out.push_str(token);
                out.push_str(trailing);
                redact_next = true;
                continue;
            }
        }

        // 3. 显式协议头 Bearer / token=Bearer 形式。
        if token == "Bearer" || token.ends_with("=Bearer") || token == "token" {
            redact_next = true;
            out.push_str(token);
            out.push_str(trailing);
            continue;
        }

        // 4. 任意本地绝对路径 / 相对路径：截断并标注 `<path>`。
        if let Some(index) = find_path_marker(token) {
            return append_path_cut(out, &token[..index]);
        }
        if looks_like_relative_path(token) {
            let prefix = split_key_separator(token)
                .map(|(sep, _, _)| &token[..=sep])
                .unwrap_or("");
            return append_path_cut(out, prefix);
        }

        // 5. 其它已知前缀密钥。
        if token_is_secret(token) {
            out.push_str("<redacted>");
        } else {
            out.push_str(token);
        }
        out.push_str(trailing);
    }
    out
}

/// 对单行日志做脱敏：截断任意本地绝对路径（含带空格的用户名目录）、替换 URL 与密钥。
pub(crate) fn redact_log_line(line: &str) -> String {
    redact_tokens(line)
}

/// 脱敏整段日志并只保留最近的有界尾部（最多 200 行 / 64 KiB）。
pub(crate) fn redact_and_tail_logs(raw: &str, max_bytes: usize, max_lines: usize) -> String {
    let lines: Vec<String> = raw.lines().map(redact_log_line).collect();
    let start = lines.len().saturating_sub(max_lines);
    let mut kept: Vec<String> = lines[start..].to_vec();
    let mut total = 0usize;
    let mut cut_index = 0usize;
    for (index, line) in kept.iter().enumerate().rev() {
        let add = line.len() + 1;
        if total + add > max_bytes {
            // 仅保留能放进预算的最新片段，避免半截 UTF-8 字节。
            let remaining = max_bytes.saturating_sub(total);
            if remaining > 0 {
                let mut start = line.len().saturating_sub(remaining);
                while start < line.len() && !line.is_char_boundary(start) {
                    start += 1;
                }
                if start < line.len() {
                    kept[index] = line[start..].to_string();
                    cut_index = index;
                } else {
                    cut_index = index + 1;
                }
            } else {
                cut_index = index + 1;
            }
            break;
        }
        total += add;
    }
    kept.drain(..cut_index);
    kept.join("\n")
}
