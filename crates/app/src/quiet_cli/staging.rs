//! Temporary staging of images for Quiet import.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use web_time::{SystemTime, UNIX_EPOCH};

static STAGE_SEQ: AtomicUsize = AtomicUsize::new(0);

#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub struct StagedImageDir(PathBuf);

#[cfg(not(target_family = "wasm"))]
impl Drop for StagedImageDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Quiet CLI 解析 `![alt](path)` 时遇到空格、括号等字符会截断路径导致图片无法复制到 `.assets/`。
/// 此处在调用 `quiet` 前把含高风险字符的本地图片临时硬链接（失败时复制）到干净的无空格目录，
/// 待 `quiet new` 同步复制完成后随 guard 自动清理。
#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn stage_images_for_quiet(markdown: &str) -> (String, Option<StagedImageDir>) {
    let mut out_lines: Vec<String> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut stage_dir: Option<StagedImageDir> = None;
    let mut staged_map: HashMap<String, String> = HashMap::new();
    let mut seq = 0usize;

    for raw_line in markdown.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some((fch, flen)) = fence {
            out_lines.push(line.to_string());
            if is_closing_fence(line, fch, flen) {
                fence = None;
            }
            continue;
        }
        if let Some(opened) = opening_fence(line) {
            fence = Some(opened);
            out_lines.push(line.to_string());
            continue;
        }

        if let Some((alt, dest)) = parse_standalone_image_line(line) {
            if !is_remote_dest(dest) {
                // 链接目标里的括号可能已被编码成 %28/%29，落盘检查要能还原。
                let decoded = percent_decode_path(dest);
                let src_owned;
                let src_path = if Path::new(dest).is_file() {
                    Path::new(dest)
                } else {
                    src_owned = decoded;
                    Path::new(&src_owned)
                };
                if src_path.is_file() {
                    // Quiet 只复制 jpeg/jpg/png/gif/webp/bmp；其余格式转存成 PNG。
                    // 一律按解码后的真实文件判断扩展名（`pic(1).png` 不会因为编码看错）。
                    let convert = needs_png_conversion(src_path);
                    let src_text = src_path.to_string_lossy().to_string();
                    let encoded = src_path != Path::new(dest);
                    if needs_quiet_staging(dest)
                        || encoded
                        || needs_quiet_staging(&src_text)
                        || convert
                    {
                        if let Some(staged) = staged_map.get(dest) {
                            out_lines.push(format!("![{alt}]({staged})"));
                            continue;
                        }
                        if stage_dir.is_none() {
                            if let Some(dir) = create_clean_stage_dir() {
                                stage_dir = Some(StagedImageDir(dir));
                            }
                        }
                        if let Some(guard) = &stage_dir {
                            seq += 1;
                            let staged = if convert {
                                transcode_to_png(src_path, &guard.0, seq)
                            } else {
                                let target = guard.0.join(clean_staged_filename(seq, src_path));
                                std::fs::hard_link(src_path, &target)
                                    .or_else(|_| std::fs::copy(src_path, &target).map(|_| ()))
                                    .ok()
                                    .map(|_| target)
                            };
                            if let Some(target) = staged {
                                let staged_str = target.to_string_lossy().replace('\\', "/");
                                staged_map.insert(dest.to_string(), staged_str.clone());
                                out_lines.push(format!("![{alt}]({staged_str})"));
                                continue;
                            }
                            // 转存失败（如 .svg 无法解码）：保留原路径，不写会随 guard 删除的死临时路径。
                        }
                    }
                }
            }
        }
        out_lines.push(line.to_string());
    }

    let mut rewritten = out_lines.join("\n");
    if markdown.ends_with('\n') {
        rewritten.push('\n');
    }
    (rewritten, stage_dir)
}

#[cfg(not(target_family = "wasm"))]
fn parse_standalone_image_line(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix("![")?;
    let bytes = rest.as_bytes();
    let mut i = 0;
    let mut depth = 1usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if i + 1 < bytes.len() => i += 2,
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    if depth != 0 || bytes.get(i + 1) != Some(&b'(') || !trimmed.ends_with(')') {
        return None;
    }
    let alt = &rest[..i];
    let inner = rest[i + 2..rest.len() - 1].trim();
    let dest = inner
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(inner)
        .trim();
    if dest.is_empty() {
        return None;
    }
    Some((alt, dest))
}

/// `%28` / `%29` / `%20` 还原成字符（只处理这三类，路径里其它 `%` 原样保留）。
#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn percent_decode_path(dest: &str) -> String {
    if !dest.contains('%') {
        return dest.to_string();
    }
    let bytes = dest.as_bytes();
    let mut out = String::with_capacity(dest.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() + 1 {
            let hex = dest.get(i + 1..i + 3).unwrap_or("");
            let decoded = match hex {
                "28" => Some('('),
                "29" => Some(')'),
                "20" => Some(' '),
                "3C" => Some('<'),
                "3E" => Some('>'),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                i += 3;
                continue;
            }
        }
        let ch = dest[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(not(target_family = "wasm"))]
fn is_remote_dest(dest: &str) -> bool {
    let lower = dest.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("data:")
}

#[cfg(not(target_family = "wasm"))]
fn needs_quiet_staging(dest: &str) -> bool {
    if is_remote_dest(dest) {
        return false;
    }
    dest.chars().any(is_quiet_unsafe_path_char)
}

/// Quiet 只复制这些扩展名（`crates/cli/src/library.rs` 的 `picture_copy`）。
const QUIET_IMAGE_EXTS: &[&str] = &["jpeg", "jpg", "png", "gif", "webp", "bmp"];

#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn needs_png_conversion(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    !ext.is_empty() && !QUIET_IMAGE_EXTS.contains(&ext.as_str())
}

/// 把 Quiet 不认的图片格式（.tiff/.ico/…）转成 PNG 放进暂存目录。
pub(crate) fn transcode_to_png(src: &Path, stage: &Path, seq: usize) -> Option<PathBuf> {
    let decoded = image::open(src).ok()?;
    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("img")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(32)
        .collect::<String>();
    let stem = stem.trim_matches('_');
    let stem = if stem.is_empty() { "img" } else { stem };
    let target = stage.join(format!("{seq:03}_{stem}.png"));
    decoded.save_with_format(&target, image::ImageFormat::Png).ok()?;
    Some(target)
}

/// 把 Quiet 不认的图片格式转成指定路径的 PNG（导出资产用，失败返回 false）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn transcode_to_png_named(src: &Path, dest: &Path) -> bool {
    let Ok(decoded) = image::open(src) else {
        return false;
    };
    decoded.save_with_format(dest, image::ImageFormat::Png).is_ok()
}


#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn is_quiet_unsafe_path_char(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '(' | ')' | '<' | '>' | '"' | '\'' | '#' | '?')
}

/// Quiet 解析图片路径时遇到空格会截断，暂存目录必须整条路径无空格：
/// `%TEMP%` 是 `C:\\Users\\Alice Smith\\…` 时要回退到无空格目录。
#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn create_clean_stage_dir() -> Option<PathBuf> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    create_stage_dir_in(stage_dir_bases(), nanos)
}

/// 候选暂存根目录，按优先级排列；含空格/括号的一律不可用。
///
/// 不写死任何本机路径：先看 `FULLFOLD_STAGE_DIR` 显式覆盖，再试系统临时目录，
/// 最后退回各平台通用的无空格系统目录（Windows 用 ProgramData / SystemRoot\Temp /
/// LOCALAPPDATA，Unix 用 /tmp 与 `$HOME/.cache`）。候选是否真的可用由
/// `create_stage_dir_in` 逐个过滤（不可写或含空格就跳过）。
#[cfg(not(target_family = "wasm"))]
fn stage_dir_bases() -> Vec<PathBuf> {
    let mut bases: Vec<PathBuf> = Vec::new();
    if let Some(custom) = std::env::var_os("FULLFOLD_STAGE_DIR") {
        bases.push(PathBuf::from(custom));
    }
    let env_temp = std::env::temp_dir();
    if !has_unsafe_chars(&env_temp) {
        bases.push(env_temp);
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(program_data) = std::env::var_os("ProgramData") {
            bases.push(PathBuf::from(program_data).join("fullfold-stage"));
        }
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            bases.push(PathBuf::from(system_root).join("Temp").join("fullfold-stage"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            bases.push(PathBuf::from(local).join("fullfold").join("stage"));
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        bases.push(PathBuf::from("/tmp"));
        if let Some(home) = std::env::var_os("HOME") {
            bases.push(PathBuf::from(home).join(".cache/fullfold/stage"));
        }
    }
    bases
}

#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn create_stage_dir_in(bases: Vec<PathBuf>, nanos: u128) -> Option<PathBuf> {
    // 同一时钟刻度内多次调用也要拿到不同目录。
    let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    for base in bases {
        if has_unsafe_chars(&base) || std::fs::create_dir_all(&base).is_err() {
            continue;
        }
        for attempt in 0..8u32 {
            let dir = base.join(format!(
                "fullfold_qstage_{}_{}_{}_{}",
                std::process::id(),
                nanos,
                seq,
                attempt
            ));
            if std::fs::create_dir_all(&dir).is_ok() {
                return Some(dir);
            }
        }
    }
    None
}

#[cfg(not(target_family = "wasm"))]
fn has_unsafe_chars(path: &Path) -> bool {
    path.to_string_lossy().chars().any(is_quiet_unsafe_path_char)
}

#[cfg(not(target_family = "wasm"))]
fn clean_staged_filename(seq: usize, path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("img")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(32)
        .collect::<String>();
    let stem = stem.trim_matches('_');
    let stem = if stem.is_empty() { "img" } else { stem };
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(10)
        .collect::<String>();
    if ext.is_empty() {
        format!("{seq:03}_{stem}")
    } else {
        format!("{seq:03}_{stem}.{ext}")
    }
}

#[cfg(not(target_family = "wasm"))]
fn opening_fence(line: &str) -> Option<(char, usize)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    // 列表里缩进 >= 4 空格的围栏代码块也要认出来。
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    let ch = *bytes.get(i)? as char;
    if ch != '`' && ch != '~' {
        return None;
    }
    let mut count = 0;
    while i + count < bytes.len() && bytes[i + count] as char == ch {
        count += 1;
    }
    if count < 3 || (ch == '`' && line[i + count..].contains('`')) {
        return None;
    }
    Some((ch, count))
}

#[cfg(not(target_family = "wasm"))]
fn is_closing_fence(line: &str, ch: char, min_len: usize) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    let mut count = 0;
    while i + count < bytes.len() && bytes[i + count] as char == ch {
        count += 1;
    }
    count >= min_len && line[i + count..].trim().is_empty()
}
