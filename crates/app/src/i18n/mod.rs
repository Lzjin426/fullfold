//! 应用界面中英文国际化（简体中文 `zh-CN` / English `en`）。
//!
//! 设计要点：
//! - 运行时语言存于进程级原子变量，切换设置后立即重绘整个窗口，无需重启；
//! - 源文案（简体中文）即词典键，`t("中文")` 在英文模式返回英文译文，缺失时回退源文案；
//! - 词典按域拆分在 `dict_*` 模块（每文件 ≤ 500 行），单测强制 1:1 完整对齐与空串校验；
//! - 动态文案用 `tf("模板", &[("name", value)])`，英文模板保留同名占位符。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

mod dict_agent;
mod dict_cloud;
mod dict_common;
mod dict_content;
mod dict_dialog;
mod dict_feedback;
mod dict_inspector;
mod dict_media;
mod dict_migration;
mod dict_quick_jump;
mod dict_reader;
mod dict_settings;
mod dict_sidebar;
mod dict_shell;
mod dict_video_manager;
mod dict_whats_new;

/// 生效语言。`ZhCn` 为默认（探测失败也回退简体中文）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lang {
    ZhCn,
    En,
}

impl Lang {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Lang::ZhCn => fullfold_core::config::language::ZH_CN,
            Lang::En => fullfold_core::config::language::EN,
        }
    }
}

static ACTIVE: AtomicU8 = AtomicU8::new(0);

const TABLES: &[&[(&str, &str)]] = &[
    dict_agent::ENTRIES,
    dict_cloud::ENTRIES,
    dict_common::ENTRIES,
    dict_content::ENTRIES,
    dict_dialog::ENTRIES,
    dict_feedback::ENTRIES,
    dict_inspector::ENTRIES,
    dict_quick_jump::ENTRIES,
    dict_media::ENTRIES,
    dict_migration::ENTRIES,
    dict_reader::ENTRIES,
    dict_settings::ENTRIES,
    dict_sidebar::ENTRIES,
    dict_shell::ENTRIES,
    dict_video_manager::ENTRIES,
    dict_whats_new::ENTRIES,
];

fn dict() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| {
        let total: usize = TABLES.iter().map(|t| t.len()).sum();
        let mut map = HashMap::with_capacity(total);
        for table in TABLES {
            for (zh, en) in *table {
                map.insert(*zh, *en);
            }
        }
        map
    })
}

/// 当前生效语言。
pub(crate) fn lang() -> Lang {
    if ACTIVE.load(Ordering::Relaxed) == 1 {
        Lang::En
    } else {
        Lang::ZhCn
    }
}

/// 按用户偏好（`auto` / `zh-CN` / `en`）解析并设置生效语言。
pub(crate) fn apply_pref(pref: &str) -> Lang {
    let detected = crate::platform::locale::detect_locale();
    let resolved = fullfold_core::config::language::resolve(pref, detected.as_deref());
    let lang = if resolved == fullfold_core::config::language::EN {
        Lang::En
    } else {
        Lang::ZhCn
    };
    set_lang(lang);
    lang
}

/// 直接锁定生效语言（测试、启动覆盖与偏好切换共用）。
pub(crate) fn set_lang(lang: Lang) {
    let previous = self::lang();
    ACTIVE.store(if lang == Lang::En { 1 } else { 0 }, Ordering::Relaxed);
    // 网页演示：设置页手动切语言与官网联动共用同一刷新通道，避免界面与演示内容不同步。
    #[cfg(target_family = "wasm")]
    if previous != lang {
        crate::web::notify_locale_changed(lang);
    }
}

/// 按指定语言翻译静态源文案；未知键回退中文源文案。
pub(crate) fn translate_for(lang: Lang, zh: &'static str) -> &'static str {
    if lang == Lang::ZhCn {
        return zh;
    }
    dict().get(zh).copied().unwrap_or(zh)
}

/// 翻译一条静态源文案；未知键回退中文源文案。
pub(crate) fn t(zh: &'static str) -> &'static str {
    translate_for(lang(), zh)
}

/// 把模板里的裸 `{}` 按出现顺序规范为 `{0}`、`{1}`…，兼容位置占位符。
fn number_empty_placeholders(template: &str) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    let mut index = 0usize;
    while let Some(pos) = rest.find("{}") {
        out.push_str(&rest[..pos]);
        out.push('{');
        out.push_str(&index.to_string());
        out.push('}');
        index += 1;
        rest = &rest[pos + 2..];
    }
    out.push_str(rest);
    out
}

/// 翻译带占位符的模板并按 `args` 替换 `{name}` 占位符（裸 `{}` 按顺序编号）。
pub(crate) fn tf(zh: &'static str, args: &[(&str, String)]) -> String {
    let template = if lang() == Lang::ZhCn {
        zh
    } else {
        dict().get(zh).copied().unwrap_or(zh)
    };
    let mut out = number_empty_placeholders(template);
    for (name, value) in args {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

/// 词典是否收录某条源文案（测试与自检用）。
pub(crate) fn has_key(zh: &str) -> bool {
    dict().contains_key(zh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn language_resolution_rules() {
        use fullfold_core::config::language::{resolve, EN, ZH_CN};
        assert_eq!(resolve("zh-CN", Some("en-US")), ZH_CN);
        assert_eq!(resolve("en", Some("zh-CN")), EN);
        assert_eq!(resolve("auto", Some("zh-Hans-CN")), ZH_CN);
        assert_eq!(resolve("auto", Some("en-US")), EN);
        assert_eq!(resolve("auto", None), ZH_CN);
        assert_eq!(resolve("bogus", Some("en")), EN);
    }

    #[test]
    fn dictionaries_are_complete_and_unique() {
        let mut seen = HashMap::new();
        for table in TABLES {
            for (zh, en) in *table {
                assert!(!zh.trim().is_empty(), "中文键不能为空");
                assert!(!en.trim().is_empty(), "英文译文不能为空：{zh}");
                if let Some(prev) = seen.insert(*zh, *en) {
                    assert_eq!(prev, *en, "重复中文键映射不一致：{zh}");
                }
            }
        }
        assert!(dict().len() == seen.len());
    }

    #[test]
    fn dictionary_placeholders_are_simple() {
        for table in TABLES {
            for (zh, en) in *table {
                for text in [zh, en] {
                    assert!(!text.contains("{:"), "词典含不支持的格式占位符：{text}");
                    assert!(!text.contains(":?}"), "词典含不支持的调试占位符：{text}");
                }
            }
        }
    }

    #[test]
    fn all_source_keys_are_translated() {
        fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
            let Ok(rd) = std::fs::read_dir(dir) else { return };
            for entry in rd.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if path.file_name().and_then(|s| s.to_str()) != Some("i18n") {
                        rust_files(&path, out);
                    }
                } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
                    out.push(path);
                }
            }
        }
        fn unescape(raw: &str) -> String {
            let mut out = String::new();
            let mut chars = raw.chars();
            while let Some(c) = chars.next() {
                if c != '\\' {
                    out.push(c);
                    continue;
                }
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            }
            out
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&root, &mut files);
        assert!(files.len() > 20);
        let mut missing = Vec::new();
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            for marker in ["crate::i18n::t(", "crate::i18n::tf("] {
                let mut rest = text.as_str();
                while let Some(pos) = rest.find(marker) {
                    rest = &rest[pos + marker.len()..];
                    // 容忍 `t(` 与字符串字面量之间的空白、换行与注释。
                    let trimmed = rest.trim_start();
                    let Some(after_quote) = trimmed.strip_prefix('"') else {
                        continue;
                    };
                    let mut end = 0;
                    let mut escaped = false;
                    let mut closed = false;
                    for (i, c) in after_quote.char_indices() {
                        if escaped {
                            escaped = false;
                            continue;
                        }
                        if c == '\\' {
                            escaped = true;
                        } else if c == '"' {
                            end = i;
                            closed = true;
                            break;
                        }
                    }
                    if !closed {
                        continue;
                    }
                    let key = unescape(&after_quote[..end]);
                    if !has_key(&key) {
                        missing.push(format!("{}: {key}", file.display()));
                    }
                    rest = &after_quote[end + 1..];
                }
            }
        }
        assert!(missing.is_empty(), "以下源文案缺少英文词典：\n{}", missing.join("\n"));
    }
}
