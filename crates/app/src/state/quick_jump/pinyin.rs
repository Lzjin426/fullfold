//! 纯本地离线拼音匹配：内嵌常用汉字读音表，不依赖网络或额外 crate。
//!
//! 支持中文原文、全拼、拼音首字母（含 `sx` 这类常用简写子序列）以及中英混合名称；
//! 多音字通过同表内重复读音提供全部候选，生成变体数量有上限，避免组合爆炸。

use std::collections::HashMap;
use std::sync::OnceLock;

const PINYIN_DATA: &str = include_str!("pinyin_data.txt");
/// 单段文本最多展开的全拼/首字母变体数（多音字过多时取前若干种，保证延迟稳定）。
const FULL_VARIANT_CAP: usize = 12;
const INITIAL_VARIANT_CAP: usize = 8;

fn table() -> &'static HashMap<char, Vec<&'static str>> {
    static TABLE: OnceLock<HashMap<char, Vec<&'static str>>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut map: HashMap<char, Vec<&'static str>> = HashMap::new();
        for line in PINYIN_DATA.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((syllable, chars)) = line.split_once('|') else {
                continue;
            };
            let syllable = syllable.trim();
            if syllable.is_empty() {
                continue;
            }
            for ch in chars.chars() {
                let readings = map.entry(ch).or_default();
                if !readings.contains(&syllable) {
                    readings.push(syllable);
                }
            }
        }
        map
    })
}

fn is_separator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '/' | '\\' | '>' | '|' | '·' | '•' | '-' | '_' | ',' | '，' | '、' | '#' | '＃'
                | '(' | ')' | '[' | ']' | '（' | '）' | '／'
        )
}

/// 紧凑小写规范形：去掉空白与路径分隔符，`ü` 统一成 `v`（兼容 `lv` / `lü` 输入）。
pub(crate) fn compact_lower(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if is_separator(ch) {
            continue;
        }
        if matches!(ch, 'ü' | 'Ü' | 'ǖ' | 'ǘ' | 'ǚ' | 'ǜ') {
            out.push('v');
            continue;
        }
        for lower in ch.to_lowercase() {
            out.push(lower);
        }
    }
    out
}

/// 查询拆分：空白、斜杠、逗号等视为多词分隔；每个词再取紧凑小写形式。
pub(crate) fn tokenize_query(query: &str) -> Vec<String> {
    query
        .split(|c: char| {
            c.is_whitespace() || matches!(c, '/' | '\\' | '>' | ',' | '，' | '、' | '|')
        })
        .filter_map(|part| {
            let compact = compact_lower(part);
            (!compact.is_empty()).then_some(compact)
        })
        .collect()
}

/// 一段文本的匹配形态：原文、全拼变体与首字母变体（均去分隔符并小写）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TextForms {
    pub raw: String,
    pub full: Vec<String>,
    pub initials: Vec<String>,
}

fn append_variants(current: &mut Vec<String>, options: &[String], cap: usize) {
    if options.is_empty() {
        return;
    }
    if options.len() == 1 {
        let option = &options[0];
        for base in current.iter_mut() {
            base.push_str(option);
        }
        return;
    }
    let mut next = Vec::with_capacity((current.len() * options.len()).min(cap));
    'outer: for base in current.iter() {
        for option in options {
            let mut built = base.clone();
            built.push_str(option);
            if !next.contains(&built) {
                next.push(built);
                if next.len() >= cap {
                    break 'outer;
                }
            }
        }
    }
    *current = next;
}

pub(crate) fn forms_for(text: &str) -> TextForms {
    let raw = compact_lower(text);
    let mut full = vec![String::new()];
    let mut initials = vec![String::new()];
    let readings = table();
    for ch in text.chars() {
        if is_separator(ch) {
            continue;
        }
        if let Some(options) = readings.get(&ch) {
            let full_options: Vec<String> = options.iter().map(|s| (*s).to_string()).collect();
            append_variants(&mut full, &full_options, FULL_VARIANT_CAP);
            let mut initials_options: Vec<String> = options
                .iter()
                .filter_map(|s| s.chars().next())
                .map(|c| c.to_string())
                .collect();
            initials_options.sort();
            initials_options.dedup();
            append_variants(&mut initials, &initials_options, INITIAL_VARIANT_CAP);
        } else {
            for lower in ch.to_lowercase() {
                let literal = lower.to_string();
                append_variants(&mut full, std::slice::from_ref(&literal), FULL_VARIANT_CAP);
            }
        }
    }
    initials.retain(|variant| !variant.is_empty());
    TextForms {
        raw,
        full,
        initials,
    }
}

fn char_len(text: &str) -> i32 {
    text.chars().count() as i32
}

fn match_score(
    haystack: &str,
    needle: &str,
    exact: i32,
    prefix: i32,
    substring: i32,
) -> Option<i32> {
    if haystack.is_empty() || needle.is_empty() {
        return None;
    }
    if haystack == needle {
        return Some(exact);
    }
    let extra = (char_len(haystack) - char_len(needle)).max(0);
    if haystack.starts_with(needle) {
        return Some(prefix - extra * 3);
    }
    if let Some(pos) = haystack.find(needle) {
        let pos_chars = haystack[..pos].chars().count() as i32;
        return Some(substring - pos_chars * 6 - extra * 2);
    }
    None
}

fn subsequence_score(haystack: &str, needle: &str, base: i32) -> Option<i32> {
    let needle_chars: Vec<char> = needle.chars().collect();
    if needle_chars.len() < 2 || haystack.len() < needle.chars().count() {
        return None;
    }
    let hay_chars: Vec<char> = haystack.chars().collect();
    let mut hay_ix = 0usize;
    let mut first = None;
    let mut last = 0usize;
    for target in &needle_chars {
        while hay_ix < hay_chars.len() && hay_chars[hay_ix] != *target {
            hay_ix += 1;
        }
        if hay_ix >= hay_chars.len() {
            return None;
        }
        if first.is_none() {
            first = Some(hay_ix);
        }
        last = hay_ix;
        hay_ix += 1;
    }
    let first = first.unwrap_or(0) as i32;
    let span = last as i32 - first + 1;
    let gaps = (span - needle_chars.len() as i32).max(0);
    let extra = (hay_chars.len() as i32 - needle_chars.len() as i32).max(0);
    Some(base - gaps * 120 - first * 25 - extra * 2)
}

/// 单个查询词对一段文本的最佳匹配分；无命中返回 `None`。
pub(crate) fn score_text(forms: &TextForms, token: &str) -> Option<i32> {
    let token = token.trim();
    if token.is_empty() {
        return None;
    }
    let mut best: Option<i32> = match_score(&forms.raw, token, 10_000, 9_000, 8_000);
    let ascii = token.chars().all(|c| c.is_ascii_alphanumeric());
    if ascii {
        for full in &forms.full {
            if let Some(score) = match_score(full, token, 7_500, 7_000, 6_200) {
                best = Some(best.map_or(score, |current| current.max(score)));
            }
        }
        for initial in &forms.initials {
            if let Some(score) = match_score(initial, token, 6_500, 6_400, 6_000) {
                best = Some(best.map_or(score, |current| current.max(score)));
            }
            if let Some(score) = subsequence_score(initial, token, 5_200) {
                best = Some(best.map_or(score, |current| current.max(score)));
            }
        }
    }
    best
}

/// 多词查询：每个词都必须命中该目标的某个形态（可命中不同形态），取最小/总和混合分。
pub(crate) fn score_forms(forms: &[(TextForms, i32)], tokens: &[String]) -> Option<i32> {
    if tokens.is_empty() {
        return None;
    }
    let mut total = 0i32;
    let mut weakest = i32::MAX;
    for token in tokens {
        let mut best_for_token: Option<i32> = None;
        for (form, penalty) in forms {
            if let Some(score) = score_text(form, token) {
                let score = score - *penalty;
                best_for_token = Some(best_for_token.map_or(score, |current| current.max(score)));
            }
        }
        let score = best_for_token?;
        total += score;
        weakest = weakest.min(score);
    }
    Some(if tokens.len() == 1 {
        total
    } else {
        weakest + total / (tokens.len() as i32 * 10)
    })
}
