//! 文章正文：纯文本、HTML 清洗、URL 重写与 Quiet DocxXML 导出。

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use ammonia::Builder;
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use url::Url;

use crate::quiet_md;

/// 正文进索引的最大字节数。
pub(crate) const ARTICLE_TEXT_LIMIT: usize = 200 * 1024;

const MAX_SCAN_DEPTH: usize = 64;
const MIN_SCAN_WORK_BYTES: usize = 1024 * 1024;
const MAX_SCAN_WORK_BYTES: usize = 512 * 1024 * 1024;
const SCAN_WORK_MULTIPLIER: usize = 1024;
const MIN_SCAN_STEPS: usize = 1024;
const MAX_SCAN_STEPS: usize = 200_000;

#[derive(Clone)]
struct ScanBudget {
    work_used: usize,
    work_limit: usize,
    steps_used: usize,
    steps_limit: usize,
    exhausted: bool,
}

impl ScanBudget {
    fn new(input_len: usize) -> Self {
        let work_limit = input_len
            .saturating_mul(SCAN_WORK_MULTIPLIER)
            .max(MIN_SCAN_WORK_BYTES)
            .min(MAX_SCAN_WORK_BYTES);
        let steps_limit = input_len
            .saturating_mul(8)
            .clamp(MIN_SCAN_STEPS, MAX_SCAN_STEPS);
        Self {
            work_used: 0,
            work_limit,
            steps_used: 0,
            steps_limit,
            exhausted: false,
        }
    }

    fn charge(&mut self, work: usize, steps: usize) -> bool {
        if self.exhausted {
            return false;
        }
        self.work_used = self.work_used.saturating_add(work);
        self.steps_used = self.steps_used.saturating_add(steps);
        if self.work_used > self.work_limit || self.steps_used > self.steps_limit {
            self.exhausted = true;
            return false;
        }
        true
    }

    fn is_exhausted(&self) -> bool {
        self.exhausted
    }
}

pub(crate) use crate::api::{QuarantineReason, QUARANTINE_NOTICE_BODY, QUARANTINE_NOTICE_TITLE};

/// 公开文本投影结果：要么是可证安全的清洗文本，要么整字段隔离（不含任何原文）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublicText {
    /// 可安全展示/导出的文本。
    Safe(String),
    /// 无法确认安全：调用方不得回退到原文，必须展示重新剪藏提示。
    Quarantined(QuarantineReason),
}

impl PublicText {
    /// 安全文本；隔离时为 `None`。
    pub fn safe(&self) -> Option<&str> {
        match self {
            Self::Safe(text) => Some(text),
            Self::Quarantined(_) => None,
        }
    }

    /// 是否处于隔离状态。
    pub fn is_quarantined(&self) -> bool {
        matches!(self, Self::Quarantined(_))
    }

    /// 隔离原因；安全时为 `None`。
    pub fn reason(&self) -> Option<QuarantineReason> {
        match self {
            Self::Safe(_) => None,
            Self::Quarantined(reason) => Some(*reason),
        }
    }

    /// 转为安全文本；隔离时返回空串（绝不返回原文）。
    pub fn into_safe_text(self) -> String {
        match self {
            Self::Safe(text) => text,
            Self::Quarantined(_) => String::new(),
        }
    }
}

/// 纯文本形式的重新剪藏提示。
pub fn quarantine_notice_text() -> String {
    format!("{QUARANTINE_NOTICE_TITLE}。{QUARANTINE_NOTICE_BODY}")
}

/// Markdown 形式的重新剪藏提示（导出/复制安全替代）。
pub fn quarantine_notice_markdown() -> String {
    format!("# {QUARANTINE_NOTICE_TITLE}\n\n{QUARANTINE_NOTICE_BODY}\n")
}

const PUBLIC_DECODE_MAX_LAYERS: usize = 32;
const PUBLIC_DECODE_WORK_MULTIPLIER: usize = 64;
const PUBLIC_DECODE_MIN_WORK: usize = 64 * 1024;
const PUBLIC_DECODE_MAX_WORK: usize = 64 * 1024 * 1024;

fn decode_public_layer_once(input: &str) -> String {
    let mut current = std::borrow::Cow::Borrowed(input);
    if current.contains('\\') || has_control_css_escape(&current) {
        let (decoded, _) = decode_escapes_with_map(&current);
        current = std::borrow::Cow::Owned(decoded);
    }
    if current.contains('&') {
        let decoded = decode_html_entities(&current);
        if decoded != current {
            current = std::borrow::Cow::Owned(decoded);
        }
    }
    if current.contains('%') {
        let decoded = percent_decode_once(&current);
        if decoded != current {
            current = std::borrow::Cow::Owned(decoded);
        }
    }
    current.into_owned()
}

/// 有界多层解码；超过固定层数仍有变化判为不透明深层编码，预算耗尽判预算耗尽。
fn bounded_public_views(input: &str) -> Result<Vec<String>, QuarantineReason> {
    if input.is_empty() {
        return Ok(vec![String::new()]);
    }
    let work_limit = input
        .len()
        .saturating_mul(PUBLIC_DECODE_WORK_MULTIPLIER)
        .saturating_add(PUBLIC_DECODE_MIN_WORK)
        .max(PUBLIC_DECODE_MIN_WORK)
        .min(PUBLIC_DECODE_MAX_WORK);
    let mut work = 0usize;
    let mut current = input.to_string();
    let mut views = vec![current.clone()];
    for _ in 0..PUBLIC_DECODE_MAX_LAYERS {
        let next = decode_public_layer_once(&current);
        work = work.saturating_add(current.len()).saturating_add(next.len());
        if work > work_limit {
            return Err(QuarantineReason::BudgetExhausted);
        }
        if next == current {
            return Ok(views);
        }
        current = next;
        views.push(current.clone());
    }
    let next = decode_public_layer_once(&current);
    work = work.saturating_add(current.len()).saturating_add(next.len());
    if work > work_limit {
        return Err(QuarantineReason::BudgetExhausted);
    }
    if next != current {
        return Err(QuarantineReason::OpaqueEncoding);
    }
    Ok(views)
}

fn is_public_host_boundary(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '<' | '>' | '"' | '\'' | '`' | '，' | '。' | '！' | '？' | '；' | '：' | '、'
                | '（' | '）' | '【' | '】' | '《' | '》'
        )
}

fn host_has_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F
    )
}

fn host_label_is_plausible(label: &str) -> bool {
    if label.is_empty() || label.starts_with('-') || label.ends_with('-') {
        return false;
    }
    let mut has_cjk = false;
    let mut has_ascii_alnum = false;
    for ch in label.chars() {
        if ch.is_control() || matches!(ch, '/' | '\\' | '?' | '#' | '@' | ':' | '%' | ' ') {
            return false;
        }
        if ch.is_ascii_alphanumeric() || ch == '-' {
            if ch.is_ascii_alphanumeric() {
                has_ascii_alnum = true;
            }
            continue;
        }
        if host_has_cjk(ch) {
            has_cjk = true;
            continue;
        }
        if !ch.is_alphanumeric() && ch != '-' {
            return false;
        }
    }
    !(has_cjk && has_ascii_alnum)
}

fn host_is_explicit_safe(token: &str) -> bool {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return false;
    }
    let host = if let Some(rest) = trimmed.strip_prefix("//") {
        let Ok(parsed) = Url::parse(&format!("https:{rest}")) else {
            return false;
        };
        parsed.host_str().unwrap_or("").to_string()
    } else if trimmed.contains("://") {
        let Ok(parsed) = Url::parse(trimmed) else {
            return false;
        };
        if !matches!(parsed.scheme(), "http" | "https") {
            return false;
        }
        parsed.host_str().unwrap_or("").to_string()
    } else {
        let authority = trimmed
            .split(['/', '#', '?'])
            .next()
            .unwrap_or("")
            .rsplit('@')
            .next()
            .unwrap_or("");
        if authority.is_empty() {
            return false;
        }
        authority.to_string()
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let host = host.split(':').next().unwrap_or("");
    if host.is_empty() || host == "xiaohongshu.com" || host.ends_with(".xiaohongshu.com") {
        return false;
    }
    if host == "localhost" {
        return true;
    }
    if !host.contains('.') {
        return false;
    }
    host.split('.').all(|label| !label.is_empty() && host_label_is_plausible(label))
}

fn host_is_xhs(token: &str) -> bool {
    let trimmed = token.trim();
    let host = if let Some(rest) = trimmed.strip_prefix("//") {
        Url::parse(&format!("https:{rest}"))
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
    } else if trimmed.contains("://") {
        Url::parse(trimmed)
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
    } else {
        Some(
            trimmed
                .split(['/', '#', '?'])
                .next()
                .unwrap_or("")
                .rsplit('@')
                .next()
                .unwrap_or("")
                .split(':')
                .next()
                .unwrap_or("")
                .trim_end_matches('.')
                .to_ascii_lowercase(),
        )
    };
    host.is_some_and(|h| h == "xiaohongshu.com" || h.ends_with(".xiaohongshu.com"))
}

/// 对单一已解码视图检查是否残留敏感参数结构。
/// 明确可解析的非小红书主机（标准多标签 / localhost）上的旧参数按约定可保留；
/// 小红书主机、歧义主机（单标签词、CJK 粘连 ASCII）或无法解析结构即视为无法确认安全。
fn view_has_unresolved_sensitive_structure(view: &str) -> bool {
    let root = root_view(view);
    let normalized_view = view_nfkc(&root);
    let normalized = normalized_view.text.as_str();
    let lower = normalized.to_ascii_lowercase();
    for key in ["xsec_token", "xsec_source"] {
        let mut from = 0usize;
        while let Some(rel) = lower[from..].find(key) {
            let at = from + rel;
            let before_ok = at == 0
                || (!lower.as_bytes()[at - 1].is_ascii_alphanumeric()
                    && lower.as_bytes()[at - 1] != b'_');
            let after = at + key.len();
            let rest = &lower[after..];
            let mut has_equals = false;
            for ch in rest.chars() {
                if ch.is_whitespace() {
                    continue;
                }
                if ch == '=' || ch == '＝' {
                    has_equals = true;
                }
                break;
            }
            if before_ok && has_equals {
                let raw_at = normalized_view
                    .map
                    .get(at)
                    .map(|span| span.start)
                    .unwrap_or(at)
                    .min(view.len());
                let raw_at = if view.is_char_boundary(raw_at) {
                    raw_at
                } else {
                    at.min(view.len())
                };
                let prefix_window = &view[..raw_at];
                let query_start = prefix_window.rfind(['?', '#']);
                let boundary_scope = match query_start {
                    Some(q) => prefix_window.get(..q).unwrap_or(""),
                    None => prefix_window,
                };
                let token_start = boundary_scope
                    .char_indices()
                    .rev()
                    .find(|(_, ch)| is_public_host_boundary(*ch))
                    .map(|(i, ch)| i + ch.len_utf8())
                    .unwrap_or(0);
                let token = boundary_scope.get(token_start..).unwrap_or("");
                let host_token = token.split(['?', '#']).next().unwrap_or("");
                let host_normalized = map_host_unicode(host_token);
                if host_is_xhs(&host_normalized) || !host_is_explicit_safe(&host_normalized)
                {
                    return true;
                }
            }
            from = after;
        }
    }
    false
}

fn scrub_public_text_with_budget(raw: &str, budget: &mut ScanBudget) -> String {
    let mut cleaned = raw.to_string();
    if cleaned.contains('\\') || has_control_css_escape(&cleaned) {
        cleaned = scrub_escaped_urls(&cleaned, 0, budget);
    }
    cleaned = scrub_share_token_urls_in_text_depth(&cleaned, 0, budget);
    cleaned = scrub_encoded_candidates_top(&cleaned, 0, budget);
    cleaned = scrub_bare_xhs_hosts_top(&cleaned, 0, budget);
    if cleaned.contains('\\') || has_control_css_escape(&cleaned) {
        cleaned = scrub_escaped_urls(&cleaned, 0, budget);
    }
    cleaned
}

/// 有界、可解释的公开文本安全投影（旧记录阅读/导出/查询统一入口）。
///
/// 能明确解析并清洗的普通文本返回 [`PublicText::Safe`]；预算耗尽、超过固定解码层数
/// 或清洗后仍残留无法确认安全的敏感结构时返回 [`PublicText::Quarantined`]，且结果
/// 不携带任何原文。调用方必须据此展示重新剪藏提示，不得回退到原始内容。
pub fn project_public_text(raw: &str) -> PublicText {
    if raw.is_empty() {
        return PublicText::Safe(String::new());
    }
    if let Err(reason) = bounded_public_views(raw) {
        return PublicText::Quarantined(reason);
    }
    let mut budget = ScanBudget::new(raw.len());
    let cleaned = scrub_public_text_with_budget(raw, &mut budget);
    if budget.is_exhausted() {
        return PublicText::Quarantined(QuarantineReason::BudgetExhausted);
    }
    let cleaned_views = match bounded_public_views(&cleaned) {
        Ok(views) => views,
        Err(reason) => return PublicText::Quarantined(reason),
    };
    if cleaned_views
        .iter()
        .any(|view| view_has_unresolved_sensitive_structure(view))
    {
        return PublicText::Quarantined(QuarantineReason::UnresolvedSensitiveStructure);
    }
    PublicText::Safe(cleaned)
}

/// 追踪/分享参数（小写匹配）；与扩展 `extension/src/lib/canonicalUrl.ts` 的
/// `TRACKING_PARAM_RE` 保持同一口径，避免同一页面不同分享链接产生两条记录。
fn is_tracking_param(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    const EXACT: &[&str] = &[
        "fbclid",
        "gclid",
        "dclid",
        "msclkid",
        "yclid",
        "gbraid",
        "wbraid",
        "mc_cid",
        "mc_eid",
        "igshid",
        "_hsenc",
        "_hsmi",
        "mkt_tok",
        "vero_id",
        "oly_enc_id",
        "oly_anon_id",
        "spm",
        "spm_id_from",
        "scm",
        "vd_source",
        "share",
        "ref_src",
        "ref_url",
        "xhsshare",
        "appuid",
        "apptime",
        "author_share",
        "red_id",
        "redid",
        "track_id",
    ];
    lower.starts_with("utm_")
        || lower.starts_with("share_")
        || lower.starts_with("app_share")
        || lower.starts_with("xsec")
        || EXACT.contains(&lower.as_str())
}

fn is_sensitive_xsec_param(key: &str) -> bool {
    matches!(
        key.trim().to_ascii_lowercase().as_str(),
        "xsec_token" | "xsec_source"
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParamDropMode {
    None,
    Sensitive,
    Tracking,
}

pub(crate) fn should_drop_param_key(key: &str, mode: ParamDropMode) -> bool {
    match mode {
        ParamDropMode::None => false,
        ParamDropMode::Sensitive => is_sensitive_xsec_param(key),
        ParamDropMode::Tracking => is_tracking_param(key),
    }
}

fn decode_match_fixpoint_budgeted(raw: &str, budget: &mut ScanBudget) -> Option<String> {
    if raw.is_ascii() && !raw.contains('&') && !raw.contains('%') {
        return Some(raw.to_string());
    }
    let mut current = raw.to_string();
    loop {
        let before = current.clone();
        let mapped = map_host_unicode(&current);
        let entities = decode_html_entities(&mapped);
        let percent = percent_decode_once(&entities);
        if !budget.charge(current.len().saturating_add(percent.len()), 1) {
            return None;
        }
        current = percent;
        if current == before {
            break;
        }
    }
    Some(current)
}

fn decode_key_for_match_budgeted(raw: &str, budget: &mut ScanBudget) -> Option<String> {
    decode_match_fixpoint_budgeted(raw.trim(), budget).map(|value| value.trim().to_string())
}

fn is_x_host(host: &str) -> bool {
    matches!(
        host,
        "x.com" | "www.x.com" | "mobile.x.com" | "twitter.com" | "www.twitter.com" | "mobile.twitter.com"
    )
}

/// X 详情链接规范到 `https://x.com/<handle>/status/<id>` 或长文章地址；列表页保持不变。
fn normalize_x_url(url: &Url) -> Option<String> {
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    if !is_x_host(&host) {
        return None;
    }
    let path = url.path();
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    // /<handle>/status/<id>[/photo/N] 或 /i/web/status/<id> 或 /statuses/<id>
    let status_id = segments
        .iter()
        .position(|seg| matches!(seg.to_ascii_lowercase().as_str(), "status" | "statuses"))
        .and_then(|idx| segments.get(idx + 1))
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        .copied();
    if let Some(id) = status_id {
        let first = segments.first().copied().unwrap_or("");
        let handle = if first.eq_ignore_ascii_case("i")
            && segments.get(1).is_some_and(|s| s.eq_ignore_ascii_case("web"))
        {
            None
        } else if !first.is_empty()
            && !matches!(first.to_ascii_lowercase().as_str(), "status" | "statuses" | "home" | "search")
        {
            Some(first)
        } else {
            None
        };
        return Some(match handle {
            Some(handle) => format!("https://x.com/{handle}/status/{id}"),
            None => format!("https://x.com/i/web/status/{id}"),
        });
    }
    // 长文章 /<handle>/article/<id>、/articles/<id>、/i/articles/<id>（去掉 /media/N）。
    let cleaned_path = segments
        .iter()
        .enumerate()
        .take_while(|(idx, seg)| {
            !(*idx > 0
                && segments.get(idx.saturating_sub(1)).is_some_and(|p| p.eq_ignore_ascii_case("media"))
                && seg.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(|(_, seg)| *seg)
        .collect::<Vec<_>>();
    let article_at = cleaned_path
        .iter()
        .position(|seg| matches!(seg.to_ascii_lowercase().as_str(), "article" | "articles"))
        .and_then(|idx| cleaned_path.get(idx + 1))
        .filter(|id| id.bytes().all(|b| b.is_ascii_digit()) && !id.is_empty())
        .copied();
    if let Some(id) = article_at {
        let prefix = &cleaned_path[..cleaned_path
            .iter()
            .position(|seg| matches!(seg.to_ascii_lowercase().as_str(), "article" | "articles"))
            .unwrap_or(0)];
        let article_word = if cleaned_path
            .iter()
            .any(|seg| seg.eq_ignore_ascii_case("articles"))
        {
            "articles"
        } else {
            "article"
        };
        let mut out = String::from("https://x.com");
        for seg in prefix {
            out.push('/');
            out.push_str(seg);
        }
        out.push('/');
        out.push_str(article_word);
        out.push('/');
        out.push_str(id);
        return Some(out);
    }
    None
}

/// X 推文/长文章详情规范地址（列表/首页返回 None）；供图片来源校验与展示清洗复用。
pub(crate) fn canonical_x_detail_url(raw: &str) -> Option<String> {
    Url::parse(raw.trim()).ok().and_then(|url| normalize_x_url(&url))
}

/// X 详情内容的身份键（忽略 handle / i-web / query / photo 等变体）。
fn x_detail_identity(raw: &str) -> Option<String> {
    let url = Url::parse(raw.trim()).ok()?;
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    if !is_x_host(&host) {
        return None;
    }
    let segments: Vec<&str> = url.path().split('/').filter(|s| !s.is_empty()).collect();
    if let Some(idx) = segments
        .iter()
        .position(|seg| matches!(seg.to_ascii_lowercase().as_str(), "status" | "statuses"))
        && let Some(id) = segments.get(idx + 1)
            .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
    {
        return Some(format!("status:{id}"));
    }
    if let Some(idx) = segments
        .iter()
        .position(|seg| matches!(seg.to_ascii_lowercase().as_str(), "article" | "articles"))
        && let Some(id) = segments.get(idx + 1)
            .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
    {
        return Some(format!("article:{id}"));
    }
    None
}

/// 存量旧 `source_url_norm` 与新规范化 URL 是否指向同一内容（只读比较，不改旧记录）。
///
/// 兼容旧规则保留的 utm/分享参数、query 顺序、X query/photo/twitter/i-web 变体与
/// 小红书 xsec token 变体；用于新捕获命中旧索引条目时避免新建重复。
pub(crate) fn source_url_norms_equivalent(stored_norm: &str, new_norm: &str) -> bool {
    let stored = stored_norm.trim();
    let new = new_norm.trim();
    if stored.is_empty() || new.is_empty() {
        return false;
    }
    if stored == new {
        return true;
    }
    if normalize_url(Some(stored)) == new {
        return true;
    }
    match (x_detail_identity(stored), x_detail_identity(new)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

/// 小红书私有打开链接：仅保留笔记路径与打开来源所需的 `xsec_token`，
/// 剥离 `xsec_source`、utm/share 等其余参数。真实浏览器实测仅带 `xsec_token`
/// 即可打开笔记（`xsec_source` 非必需）；非小红书笔记或缺少 token 返回 `None`。
pub(crate) fn xhs_private_open_url(raw: &str) -> Option<String> {
    let value = raw.trim();
    if value.is_empty() {
        return None;
    }
    let url = Url::parse(value).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    if host != "xiaohongshu.com" && !host.ends_with(".xiaohongshu.com") {
        return None;
    }
    let segments: Vec<&str> = url.path().split('/').filter(|s| !s.is_empty()).collect();
    let is_note_id = |id: &str| {
        (16..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit())
    };
    let is_note_path = match segments.as_slice() {
        [root, id] if root.eq_ignore_ascii_case("explore") => is_note_id(id),
        ["discovery", "item", id] => is_note_id(id),
        ["user", "profile", _, id] => is_note_id(id),
        _ => false,
    };
    if !is_note_path {
        return None;
    }
    let token = url
        .query_pairs()
        .find(|(key, _)| key.eq_ignore_ascii_case("xsec_token"))
        .map(|(_, value)| value.trim().to_string())
        .filter(|token| !token.is_empty())?;
    let mut out = url;
    out.set_fragment(None);
    out.set_query(None);
    out.query_pairs_mut().append_pair("xsec_token", &token);
    Some(out.to_string())
}

/// 校验并最小化私有打开链接：仅当公开来源与私有链接指向同一个小红书笔记时保留；
/// 只保留 xsec_token，绝不把 token 写进公开 source_url / 索引 / 快照 / 导出。
pub(crate) fn resolve_source_open_url(
    private_raw: Option<&str>,
    public_source_url: &str,
) -> Option<String> {
    let candidate = xhs_private_open_url(private_raw?)?;
    let public_norm = normalize_url(Some(public_source_url));
    let private_norm = normalize_url(Some(candidate.as_str()));
    (!public_norm.is_empty() && public_norm == private_norm).then_some(candidate)
}

/// HTML 实体解码：常用命名实体、十进制与十六进制数字实体（与 snapshot 清洗同口径）。
pub(crate) fn decode_html_entities(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    loop {
        let Some(pos) = rest.find('&') else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..pos]);
        let tail = &rest[pos + 1..];
        if let Some((ch, consumed)) = html_numeric_entity(tail) {
            out.push(ch);
            rest = &tail[consumed..];
            continue;
        }
        if let Some(semi) = tail.find(';').filter(|index| *index <= 32) {
            if let Some(ch) = html_named_entity(&tail[..semi]) {
                out.push(ch);
                rest = &tail[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = tail;
    }
    out
}

fn html_numeric_entity(tail: &str) -> Option<(char, usize)> {
    let bytes = tail.as_bytes();
    if bytes.first() != Some(&b'#') {
        return None;
    }
    let (hex, start) = match bytes.get(1) {
        Some(b'x') | Some(b'X') => (true, 2),
        _ => (false, 1),
    };
    let mut end = start;
    while end < bytes.len() {
        let digit = bytes[end];
        let is_digit = if hex {
            digit.is_ascii_hexdigit()
        } else {
            digit.is_ascii_digit()
        };
        if !is_digit {
            break;
        }
        end += 1;
    }
    if end == start {
        return None;
    }
    let significant = tail[start..end].trim_start_matches('0');
    let code = if significant.is_empty() {
        0
    } else if significant.len() > 8 {
        0x11_0000
    } else {
        u32::from_str_radix(significant, if hex { 16 } else { 10 }).unwrap_or(0x11_0000)
    };
    let ch = if code == 0 || code > 0x10ffff {
        '\u{fffd}'
    } else {
        char::from_u32(code).unwrap_or('\u{fffd}')
    };
    let consumed = end + usize::from(bytes.get(end) == Some(&b';'));
    Some((ch, consumed))
}

fn html_named_entity(name: &str) -> Option<char> {
    match name.to_ascii_lowercase().as_str() {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{00a0}'),
        "colon" => Some(':'),
        "tab" => Some('\t'),
        "newline" => Some('\n'),
        "sol" => Some('/'),
        "quest" => Some('?'),
        "semi" => Some(';'),
        "num" => Some('#'),
        "percnt" => Some('%'),
        "equals" => Some('='),
        "commat" => Some('@'),
        "period" => Some('.'),
        "comma" => Some(','),
        "plus" => Some('+'),
        "lowbar" => Some('_'),
        "excl" => Some('!'),
        "ast" => Some('*'),
        "tilde" => Some('~'),
        "lpar" => Some('('),
        "rpar" => Some(')'),
        "lsqb" => Some('['),
        "rsqb" => Some(']'),
        "lcub" => Some('{'),
        "rcub" => Some('}'),
        "hyphen" => Some('-'),
        _ => None,
    }
}

fn html_entity_at(raw: &str, pos: usize) -> Option<(char, usize)> {
    if raw.as_bytes().get(pos) != Some(&b'&') {
        return None;
    }
    let tail = &raw[pos + 1..];
    if let Some((ch, consumed)) = html_numeric_entity(tail) {
        return Some((ch, 1 + consumed));
    }
    let semi = tail.find(';').filter(|index| *index <= 32)?;
    html_named_entity(&tail[..semi]).map(|ch| (ch, 1 + semi + 1))
}

fn ends_with_html_entity(value: &str) -> bool {
    let Some(pos) = value.rfind('&') else {
        return false;
    };
    let tail = &value[pos + 1..];
    if let Some((_, consumed)) = html_numeric_entity(tail) {
        return consumed == tail.len();
    }
    tail.strip_suffix(';')
        .is_some_and(|name| html_named_entity(name).is_some())
}

fn decode_entities_once_with_map(input: &str) -> Option<(String, Vec<ByteSpanRef>)> {
    if !input.contains('&') {
        return None;
    }
    let mut out = String::with_capacity(input.len());
    let mut map: Vec<ByteSpanRef> = Vec::with_capacity(input.len());
    let mut i = 0usize;
    let mut changed = false;
    while i < input.len() {
        if input.as_bytes()[i] == b'&'
            && let Some((ch, len)) = html_entity_at(input, i)
        {
            push_mapped_char(&mut out, &mut map, ch, i, i + len);
            i += len;
            changed = true;
            continue;
        }
        let ch = input[i..].chars().next()?;
        let len = ch.len_utf8();
        push_mapped_char(&mut out, &mut map, ch, i, i + len);
        i += len;
    }
    changed.then_some((out, map))
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// 单层百分号解码；非法转义保持原样。用于识别 query/fragment 中被编码的嵌套 URL。
fn percent_decode_once(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                out.push((high << 4) | low);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 判断该字节之前能否出现协议相对 URL 的 `//`（避免把路径中的 `//` 当新 URL）。
fn is_protocol_relative_boundary(prev: u8) -> bool {
    !prev.is_ascii_alphanumeric() && !matches!(prev, b'.' | b'-' | b'_' | b'%')
}

/// 在 `//` 左侧识别可选 scheme：字面 http(s):、HTML 实体 `&#58;`/`&colon;`、百分号编码 `%3A`。
/// 返回候选 URL 的起始字节下标（scheme 起点；协议相对时为 `//` 起点）。
fn candidate_start_before_slashes(raw: &str, slash_pos: usize) -> Option<usize> {
    let before = raw.get(..slash_pos)?;
    let colon_tokens = [
        "&#x3a;", "&colon;", "&#58;", "&#x3a", "&#58", "%3a", "％3a", "﹪3a", "：", "﹕", ":",
    ];
    for colon in colon_tokens {
        if ends_with_ascii_ignore_case(before, colon) {
            let scheme_end = before.len().saturating_sub(colon.len());
            for scheme in ["https", "http"] {
                if scheme_end >= scheme.len() {
                    let start = scheme_end - scheme.len();
                    if before.as_bytes()[start..scheme_end]
                        .eq_ignore_ascii_case(scheme.as_bytes())
                    {
                        let prev_ok = start == 0
                            || !raw.as_bytes()[start - 1].is_ascii_alphanumeric();
                        if prev_ok {
                            return Some(start);
                        }
                    }
                }
            }
        }
    }
    if slash_pos == 0 || is_protocol_relative_boundary(raw.as_bytes()[slash_pos - 1]) {
        return Some(slash_pos);
    }
    None
}

fn push_nfkc_url_char(out: &mut String, ch: char) {
    if ch == '\u{3002}' || ch == '\u{ff61}' {
        out.push('.');
        return;
    }
    if let Some(mapped) = crate::nfkc::nfkc_char(ch) {
        for mch in mapped.chars() {
            if mch == '\u{3002}' || mch == '\u{ff61}' {
                out.push('.');
            } else {
                out.push(mch);
            }
        }
    } else {
        out.push(ch);
    }
}

fn map_host_unicode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        push_nfkc_url_char(&mut out, ch);
    }
    out
}

fn text_layer_mentions_xhs_url(text: &str, budget: &mut ScanBudget) -> bool {
    if text.is_empty() {
        return false;
    }
    let bytes = text.as_bytes();
    let lower = text.to_ascii_lowercase();
    let lower_bytes = lower.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let mut authority_start = None;
        if i + 7 <= bytes.len()
            && &lower_bytes[i..i + 7] == b"http://"
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            authority_start = Some(i + 7);
        } else if i + 8 <= bytes.len()
            && &lower_bytes[i..i + 8] == b"https://"
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            authority_start = Some(i + 8);
        } else if i + 2 < bytes.len()
            && bytes[i] == b'/'
            && bytes[i + 1] == b'/'
            && bytes[i + 2] != b'/'
        {
            authority_start = Some(i + 2);
        }
        if let Some(start) = authority_start {
            let mut end = start;
            while end < bytes.len() {
                let b = bytes[end];
                if b.is_ascii_whitespace()
                    || matches!(b, b'/' | b'?' | b'#' | 92 | b'"' | 39 | b'<' | b'>' | b'`' | b'|')
                {
                    break;
                }
                end += 1;
            }
            if end > start {
                let authority = &text[start..end];
                if classify_host_budgeted(extract_host_raw(authority), budget) == HostClass::Xhs {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn text_mentions_xhs_url_budgeted(text: &str, budget: &mut ScanBudget) -> bool {
    if text.is_empty() {
        return false;
    }
    let Some(mut current) = decode_match_fixpoint_budgeted(text, budget) else {
        return true;
    };
    loop {
        if text_layer_mentions_xhs_url(&current, budget) {
            return true;
        }
        let next = percent_decode_once(&current);
        if !budget.charge(current.len().saturating_add(next.len()), 1) {
            return true;
        }
        if next == current {
            break;
        }
        current = next;
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostClass {
    Xhs,
    Other,
    Uncertain,
}

pub(crate) fn extract_host_raw(authority: &str) -> &str {
    let host_port = authority.rsplit('@').next().unwrap_or(authority).trim();
    if host_port.starts_with('[') {
        return host_port;
    }
    if let Some((host, port)) = host_port.rsplit_once(':')
        && !host.is_empty()
        && (port.is_empty() || port.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return host;
    }
    host_port
}

fn source_host_fallback_other(raw: &str, trimmed: &str) -> bool {
    !trimmed.is_empty()
        && !trimmed.starts_with('.')
        && !trimmed.ends_with('.')
        && (raw.len() > 2048
            || trimmed.chars().count() > 1024
            || trimmed.contains(',')
            || !raw.is_ascii()
            || !trimmed.is_ascii())
}

fn strip_host_port_for_classify(host: &str) -> &str {
    let trimmed = host.trim();
    let host_port = trimmed.rsplit('@').next().unwrap_or(trimmed).trim();
    if host_port.starts_with('[') {
        return host_port;
    }
    if let Some((h, port)) = host_port.rsplit_once(':')
        && !h.is_empty()
        && (port.is_empty() || port.bytes().all(|b| b.is_ascii_digit()))
    {
        return h;
    }
    host_port
}

fn long_host_suffix_is_xhs(raw: &str, budget: &mut ScanBudget) -> bool {
    let count = raw.chars().count();
    let window: String = if count > 1024 {
        raw.chars().skip(count - 1024).collect()
    } else {
        raw.to_string()
    };
    let mapped = match decode_match_fixpoint_budgeted(&window, budget) {
        Some(value) => value,
        None => window,
    };
    let host_part = strip_host_port_for_classify(&mapped);
    let trimmed = host_part.trim().trim_matches('.').to_ascii_lowercase();
    trimmed == "xiaohongshu.com" || trimmed.ends_with(".xiaohongshu.com")
}

fn classify_host_budgeted(raw: &str, budget: &mut ScanBudget) -> HostClass {
    if raw.chars().count() > 2048 {
        if long_host_suffix_is_xhs(raw, budget) {
            return HostClass::Xhs;
        }
        return HostClass::Other;
    }
    let Some(mapped) = decode_match_fixpoint_budgeted(raw, budget) else {
        return HostClass::Uncertain;
    };
    let trimmed = mapped.trim().trim_matches('.').to_lowercase();
    let host_trimmed = strip_host_port_for_classify(&trimmed);
    if host_trimmed.is_empty()
        || host_trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
        || host_trimmed.contains('/')
        || host_trimmed.contains('?')
        || host_trimmed.contains('#')
        || host_trimmed.contains("..")
    {
        return HostClass::Uncertain;
    }
    let valid_host_chars = |value: &str| {
        value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '[' | ']' | ':'))
    };
    match url::Host::parse(host_trimmed) {
        Ok(host) => {
            let normalized = host
                .to_string()
                .trim_end_matches('.')
                .to_ascii_lowercase();
            if normalized == "xiaohongshu.com" || normalized.ends_with(".xiaohongshu.com") {
                HostClass::Xhs
            } else if normalized.is_empty()
                || normalized.contains("..")
                || normalized.starts_with('.')
                || !valid_host_chars(&normalized)
            {
                if source_host_fallback_other(raw, &trimmed) {
                    HostClass::Other
                } else {
                    HostClass::Uncertain
                }
            } else {
                HostClass::Other
            }
        }
        Err(_) => {
            if (host_trimmed == "xiaohongshu.com" || host_trimmed.ends_with(".xiaohongshu.com"))
                && valid_host_chars(host_trimmed)
            {
                HostClass::Xhs
            } else if source_host_fallback_other(raw, &trimmed) {
                HostClass::Other
            } else {
                HostClass::Uncertain
            }
        }
    }
}

fn starts_quote_entity(tail: &str) -> bool {
    let prefix: String = tail.chars().take(8).collect::<String>().to_ascii_lowercase();
    prefix.starts_with("&quot;")
        || prefix.starts_with("&#34")
        || prefix.starts_with("&apos;")
        || prefix.starts_with("&#39")
}

#[derive(Clone, Copy, Debug)]
enum QuoteTerminator {
    Literal(char),
    Entity,
}

/// 判断 `text` 是否以 ASCII 大小写无关的 `suffix` 结尾；不分配、不扫描整个前缀。
fn ends_with_ascii_ignore_case(text: &str, suffix: &str) -> bool {
    text.len() >= suffix.len()
        && text.as_bytes()[text.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

/// 判断 `text` 是否以 ASCII 大小写无关的 `prefix` 开头；不分配。
fn starts_with_ascii_ignore_case(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

fn quote_terminator_before(raw: &str, start: usize) -> Option<QuoteTerminator> {
    let before = raw.get(..start)?;
    if ends_with_ascii_ignore_case(before, "&quot;")
        || ends_with_ascii_ignore_case(before, "&#34;")
        || ends_with_ascii_ignore_case(before, "&apos;")
        || ends_with_ascii_ignore_case(before, "&#39;")
    {
        return Some(QuoteTerminator::Entity);
    }
    if before.ends_with('"') {
        return Some(QuoteTerminator::Literal('"'));
    }
    if before.ends_with('\'') {
        return Some(QuoteTerminator::Literal('\''));
    }
    None
}

/// 扫描 URL 候选终点：保留 query 中合法的 `'`、`{}`、不平衡 `)`、`\`；
/// 仅按真实文本/属性边界停止，并剥离尾随 Markdown 强调、句末标点与未配对的
/// 包裹括号后缀（原样拼回，绝不吞内容）。
fn tail_starts_xsec_param(tail: &str) -> bool {
    let prefix: String = tail.chars().take(16).collect::<String>().to_ascii_lowercase();
    for name in ["xsec_token", "xsec_source"] {
        if prefix.starts_with(name) {
            let rest = &prefix[name.len()..];
            if rest.is_empty()
                || rest.starts_with('=')
                || rest.starts_with('&')
                || rest.starts_with(';')
            {
                return true;
            }
        }
    }
    false
}

fn is_fullwidth_url_punct(ch: char) -> bool {
    matches!(ch, '，' | '。' | '．' | '、' | '！' | '？' | '：' | '）' | '】' | '》' | '；')
}

fn is_path_boundary_punct(ch: char) -> bool {
    matches!(ch, '。' | '．' | '！' | '？' | '；' | '）' | '】' | '》')
}

#[derive(Clone, Copy)]
struct PunctSuffixInfo {
    has_new_url: bool,
    last_token_start: Option<usize>,
    stop_url_start: Option<usize>,
    incomplete: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UrlStartKind {
    None,
    Scheme,
    BareHost,
}

fn skip_ascii_ws(text: &str, mut pos: usize) -> usize {
    let bytes = text.as_bytes();
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    pos
}

fn is_cjk_prose_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x2E80..=0x2FFF
            | 0x3000..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2FA1F
    )
}

fn is_host_like_single_label(label: &str) -> bool {
    label.eq_ignore_ascii_case("localhost") || label.eq_ignore_ascii_case("intranet")
}

fn detect_url_start(text: &str, pos: usize) -> UrlStartKind {
    let bytes = text.as_bytes();
    if pos >= bytes.len() {
        return UrlStartKind::None;
    }
    if bytes[pos..].starts_with(b"//") {
        return UrlStartKind::Scheme;
    }
    let mut i = pos;
    if bytes[i].is_ascii_alphabetic() {
        i += 1;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'+' | b'-' | b'.'))
        {
            i += 1;
        }
        if i + 2 < bytes.len() && bytes[i] == b':' && bytes[i + 1] == b'/' && bytes[i + 2] == b'/' {
            return UrlStartKind::Scheme;
        }
    }
    let mut i = pos;
    let mut labels = 0usize;
    let mut last_start = pos;
    let mut has_non_ascii = false;
    loop {
        let label_start = i;
        let mut label_has_ascii_alnum = false;
        let mut label_has_cjk = false;
        while i < bytes.len() {
            let ch = text[i..].chars().next().unwrap();
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                if ch.is_ascii_alphanumeric() {
                    label_has_ascii_alnum = true;
                }
                i += 1;
                continue;
            }
            if !ch.is_ascii()
                && !ch.is_whitespace()
                && !ch.is_control()
                && !is_fullwidth_url_punct(ch)
                && !matches!(ch, '。' | '．' | '｡')
            {
                has_non_ascii = true;
                if is_cjk_prose_char(ch) {
                    label_has_cjk = true;
                }
                i += ch.len_utf8();
                continue;
            }
            break;
        }
        let len = i.saturating_sub(label_start);
        if len == 0 || (label_has_cjk && label_has_ascii_alnum) {
            return UrlStartKind::None;
        }
        labels += 1;
        last_start = label_start;
        if i < bytes.len() && bytes[i] == b'.' {
            i += 1;
            continue;
        }
        break;
    }
    let last_len = i.saturating_sub(last_start);
    let last = &text[last_start..last_start + last_len];
    if labels < 2 {
        if has_non_ascii
            || last_len < 2
            || !last
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return UrlStartKind::None;
        }
        if i >= bytes.len() {
            return UrlStartKind::None;
        }
        let next = bytes[i];
        if next == b'/' {
            return UrlStartKind::BareHost;
        }
        if next == b'?' || next == b'#' {
            if !is_host_like_single_label(last) {
                return UrlStartKind::None;
            }
            return UrlStartKind::BareHost;
        }
        if next == b':' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 {
                return UrlStartKind::BareHost;
            }
        }
        return UrlStartKind::None;
    }
    if last_len < 2 || !last.chars().all(|c| c.is_alphabetic()) {
        return UrlStartKind::None;
    }
    if i >= bytes.len() {
        return UrlStartKind::BareHost;
    }
    let next = bytes[i];
    if matches!(
        next,
        b'/' | b'?' | b'#' | b':' | b' ' | b'\t' | b'\r' | b'\n' | b'<' | b'>' | b'"' | b'\'' | b'`' | b'|'
    ) {
        UrlStartKind::BareHost
    } else {
        UrlStartKind::None
    }
}

fn lookahead_starts_url(raw: &str, pos: usize, budget: &mut ScanBudget) -> bool {
    let j = skip_ascii_ws(raw, pos);
    if j >= raw.len() {
        return false;
    }
    if detect_url_start(raw, j) != UrlStartKind::None {
        return true;
    }
    let bytes = raw.as_bytes();
    let mut end = j;
    while end < raw.len() && end < j.saturating_add(256) {
        let b = bytes[end];
        if b.is_ascii_whitespace() || matches!(b, b'<' | b'>' | b'`' | b'|') {
            break;
        }
        if b >= 0x80 {
            let ch = raw[end..].chars().next().unwrap();
            end += ch.len_utf8();
        } else {
            end += 1;
        }
    }
    if end <= j {
        return false;
    }
    let token = &raw[j..end];
    if !token.is_ascii() {
        if !budget.charge(token.len().saturating_mul(2), 1) {
            return false;
        }
        let normalized = normalize_detection_view(&root_view(token), budget);
        if normalized.complete {
            let cleaned = view_text_without_synthetic_slash(
                &normalized.view,
                0,
                normalized.view.text.len(),
            );
            let start = skip_ascii_ws(&cleaned, 0);
            if detect_url_start(&cleaned, start) != UrlStartKind::None {
                return true;
            }
        }
    }
    false
}

fn find_scan_hard_end(
    raw: &str,
    from: usize,
    quote: Option<QuoteTerminator>,
    budget: &mut ScanBudget,
) -> (usize, Option<usize>) {
    let bytes = raw.as_bytes();
    let mut i = from.min(bytes.len());
    while i < bytes.len() {
        let b = bytes[i];
        if matches!(b, b'\n' | b'\r' | b'<' | b'>' | b'`' | b'|') {
            break;
        }
        if let Some(terminator) = quote {
            match terminator {
                QuoteTerminator::Literal(q) if b == q as u8 => break,
                QuoteTerminator::Entity if b == b'&' && starts_quote_entity(&raw[i..]) => break,
                _ => {}
            }
        }
        if b.is_ascii_whitespace() {
            if i > from && lookahead_starts_url(raw, i, budget) {
                return (i, Some(i));
            }
            if skip_ascii_ws(raw, i) >= bytes.len() {
                break;
            }
            i += 1;
            continue;
        }
        if b >= 0x80 {
            let ch = raw[i..].chars().next().unwrap();
            i += ch.len_utf8();
        } else {
            i += 1;
        }
    }
    (i, None)
}

fn raw_suffix_starts_url_kind(
    raw: &str,
    after: usize,
    budget: &mut ScanBudget,
) -> UrlStartKind {
    let j = skip_ascii_ws(raw, after);
    if j >= raw.len() {
        return UrlStartKind::None;
    }
    let quick = detect_url_start(raw, j);
    if quick != UrlStartKind::None {
        return quick;
    }
    if raw.as_bytes()[j] < 0x80 {
        return UrlStartKind::None;
    }
    let bytes = raw.as_bytes();
    let mut end = j;
    while end < raw.len() && end < j.saturating_add(256) {
        let b = bytes[end];
        if b.is_ascii_whitespace() || matches!(b, b'<' | b'>' | b'`' | b'|') {
            break;
        }
        if b >= 0x80 {
            let ch = raw[end..].chars().next().unwrap();
            if is_fullwidth_url_punct(ch) {
                return UrlStartKind::None;
            }
            end += ch.len_utf8();
        } else {
            end += 1;
        }
    }
    if end <= j {
        return UrlStartKind::None;
    }
    if !budget.charge((end - j).saturating_mul(2), 1) {
        return UrlStartKind::None;
    }
    let normalized = normalize_detection_view(&root_view(&raw[j..end]), budget);
    if !normalized.complete {
        return UrlStartKind::None;
    }
    let cleaned = view_text_without_synthetic_slash(&normalized.view, 0, normalized.view.text.len());
    let start = skip_ascii_ws(&cleaned, 0);
    detect_url_start(&cleaned, start)
}

fn punct_in_authority(raw: &str, start: usize, pos: usize) -> bool {
    let before = &raw[start.min(raw.len())..pos.min(raw.len())];
    let rest_start = if starts_with_ascii_ignore_case(before, "https://") {
        8
    } else if starts_with_ascii_ignore_case(before, "http://") {
        7
    } else if starts_with_ascii_ignore_case(before, "https:/") {
        7
    } else if starts_with_ascii_ignore_case(before, "http:/") {
        6
    } else if before.starts_with("//") {
        2
    } else if before.starts_with('/') {
        1
    } else if let Some(idx) = before.find("://") {
        if idx > 0 && valid_structural_scheme(&before[..idx]) {
            idx + 3
        } else {
            0
        }
    } else if let Some(idx) = before.find(":/") {
        if idx > 0 && valid_structural_scheme(&before[..idx]) {
            idx + 2
        } else {
            0
        }
    } else {
        0
    };
    !before[rest_start.min(before.len())..]
        .bytes()
        .any(|b| matches!(b, b'/' | b'?' | b'#' | 92u8))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UrlScanState {
    Authority,
    Path,
    Query,
    Fragment,
}

fn scan_authority_content_start(raw: &str, start: usize) -> usize {
    let tail = &raw[start.min(raw.len())..];
    let prefix: String = tail.chars().take(16).collect::<String>().to_ascii_lowercase();
    if prefix.starts_with("https://") {
        start + 8
    } else if prefix.starts_with("http://") {
        start + 7
    } else if prefix.starts_with("https:/") {
        start + 7
    } else if prefix.starts_with("http:/") {
        start + 6
    } else if prefix.starts_with("//") {
        start + 2
    } else if prefix.starts_with('/') {
        start + 1
    } else {
        start
    }
}

fn starts_percent_query_marker(raw: &str, pos: usize) -> bool {
    let bytes = raw.as_bytes();
    let rest = &bytes[pos.min(bytes.len())..];
    if rest.len() >= 3
        && rest[0] == b'%'
        && rest[1].eq_ignore_ascii_case(&b'3')
        && rest[2].eq_ignore_ascii_case(&b'f')
    {
        return true;
    }
    if rest.len() >= 9 && rest[..9].eq_ignore_ascii_case(b"%ef%bc%9f") {
        return true;
    }
    false
}

fn query_ws_continues(raw: &str, pos: usize) -> bool {
    let bytes = raw.as_bytes();
    let mut j = pos.min(bytes.len());
    while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
        j += 1;
    }
    if j >= bytes.len() {
        return false;
    }
    let mut tail = &raw[j..];
    if let Some(rest) = tail.strip_prefix('&').or_else(|| tail.strip_prefix(';')) {
        tail = rest;
    }
    tail_starts_xsec_param(tail)
}

fn suffix_has_outer_amp_xsec(text: &str, pos: usize) -> bool {
    let bytes = text.as_bytes();
    let mut i = pos.min(bytes.len());
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace()
            || matches!(
                b,
                b'?' | b'#' | b'<' | b'>' | b'`' | b'|' | b'"' | b'\''
            )
        {
            return false;
        }
        if b == b'&' && tail_starts_xsec_param(&text[i + 1..]) {
            return true;
        }
        if b >= 0x80 {
            let ch = text[i..].chars().next().unwrap();
            i += ch.len_utf8();
        } else {
            i += 1;
        }
    }
    false
}

fn analyze_fullwidth_punct_suffix(
    raw: &str,
    after: usize,
    quote: Option<QuoteTerminator>,
    budget: &mut ScanBudget,
    in_authority: bool,
) -> PunctSuffixInfo {
    let (hard_end, boundary) = find_scan_hard_end(raw, after, quote, budget);
    if after >= hard_end {
        return PunctSuffixInfo {
            has_new_url: false,
            last_token_start: None,
            stop_url_start: None,
            incomplete: false,
        };
    }
    let segment = &raw[after..hard_end];
    let normalized = normalize_detection_view(&root_view(segment), budget);
    if !normalized.complete || normalized.view.text.is_empty()
        || !budget.charge(
            segment.len().saturating_add(normalized.view.text.len()),
            1,
        )
    {
        return PunctSuffixInfo {
            has_new_url: false,
            last_token_start: Some(usize::MAX),
            stop_url_start: None,
            incomplete: true,
        };
    }
    let start_clean =
        view_text_without_synthetic_slash(&normalized.view, 0, normalized.view.text.len());
    let start_pos = skip_ascii_ws(&start_clean, 0);
    let start_kind = detect_url_start(&start_clean, start_pos);
    let has_new_url = match start_kind {
        UrlStartKind::Scheme => !suffix_has_outer_amp_xsec(&start_clean, start_pos),
        UrlStartKind::BareHost => {
            !in_authority && !suffix_has_outer_amp_xsec(&start_clean, start_pos)
        }
        UrlStartKind::None => false,
    };
    if has_new_url {
        return PunctSuffixInfo {
            has_new_url: true,
            last_token_start: None,
            stop_url_start: None,
            incomplete: false,
        };
    }
    let text = normalized.view.text.as_str();
    let lower = text.to_ascii_lowercase();
    let mut last_norm: Option<usize> = None;
    for needle in ["xsec_token", "xsec_source"] {
        let mut pos = 0usize;
        while pos < lower.len() {
            let Some(rel) = lower[pos..].find(needle) else {
                break;
            };
            let idx = pos + rel;
            if normalized.view.map.get(idx).is_some() {
                last_norm = Some(last_norm.map_or(idx, |prev| prev.max(idx)));
            }
            pos = idx + needle.len();
        }
    }
    let last_token_start = last_norm.map(|idx| after + normalized.view.map[idx].start);
    PunctSuffixInfo {
        has_new_url: false,
        last_token_start,
        stop_url_start: boundary,
        incomplete: false,
    }
}

fn suffix_has_url_start(raw: &str, from: usize) -> bool {
    let bytes = raw.as_bytes();
    let mut i = from.min(bytes.len());
    let limit = bytes.len().min(from.saturating_add(4096));
    while i < limit {
        while i < limit && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= limit {
            break;
        }
        if matches!(bytes[i], b'<' | b'>' | b'`' | b'|') {
            break;
        }
        if detect_url_start(raw, i) != UrlStartKind::None {
            return true;
        }
        while i < limit
            && !bytes[i].is_ascii_whitespace()
            && !matches!(bytes[i], b'<' | b'>' | b'`' | b'|')
        {
            if bytes[i] >= 0x80 {
                let ch = raw[i..].chars().next().unwrap();
                i += ch.len_utf8();
            } else {
                i += 1;
            }
        }
    }
    false
}

fn scan_url_end(
    raw: &str,
    start: usize,
    quote: Option<QuoteTerminator>,
    budget: &mut ScanBudget,
) -> (usize, usize) {
    let bytes = raw.as_bytes();
    let mut i = start.min(bytes.len());
    let mut paren: i32 = 0;
    let mut bracket: i32 = 0;
    let mut brace: i32 = 0;
    let mut punct_info: Option<PunctSuffixInfo> = None;
    let mut crossed_fullwidth_punct = false;
    let mut path_colon_crossed = false;
    let mut state = UrlScanState::Authority;
    let authority_start = scan_authority_content_start(raw, start);
    while i < bytes.len() {
        if punct_info
            .and_then(|info| info.stop_url_start)
            .is_some_and(|stop| i >= stop)
        {
            break;
        }
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            if state == UrlScanState::Path
                && path_colon_crossed
                && suffix_has_url_start(raw, i)
            {
                break;
            }
            let query_ws = query_ws_continues(raw, i);
            let lookahead_pos = skip_ascii_ws(raw, i);
            let lookahead_new_url = lookahead_pos > i
                && lookahead_pos < raw.len()
                && detect_url_start(raw, lookahead_pos) != UrlStartKind::None;
            if matches!(state, UrlScanState::Query | UrlScanState::Fragment)
                && matches!(b, b' ' | b'\t')
                && lookahead_new_url
            {
                break;
            }
            if !((crossed_fullwidth_punct && matches!(b, b' ' | b'\t')) || query_ws) {
                break;
            }
            if let Some(stop) = punct_info.and_then(|info| info.stop_url_start) {
                let mut j = i;
                while j < bytes.len() && j < stop && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j == stop {
                    break;
                }
            }
            i += 1;
            continue;
        } else if matches!(b, b'<' | b'>' | b'`' | b'|') {
            break;
        }
        if let Some(terminator) = quote {
            match terminator {
                QuoteTerminator::Literal(q) if b == q as u8 => break,
                QuoteTerminator::Entity if b == b'&' && starts_quote_entity(&raw[i..]) => break,
                _ => {}
            }
        }
        if b >= 0x80 {
            let ch = raw[i..].chars().next().unwrap();
            let next = i + ch.len_utf8();
            if is_fullwidth_url_punct(ch) {
                if ch == '：' {
                    let tail = &raw[next..];
                    if tail.starts_with('/') || tail.starts_with('／') {
                        i = next;
                        continue;
                    }
                }
                if matches!(state, UrlScanState::Query | UrlScanState::Fragment)
                    && ch == '：'
                {
                    crossed_fullwidth_punct = true;
                    i = next;
                    continue;
                }
                if state == UrlScanState::Path && ch == '：' {
                    crossed_fullwidth_punct = true;
                    path_colon_crossed = true;
                    i = next;
                    continue;
                }
                if punct_info.is_some() {
                    let kind = raw_suffix_starts_url_kind(raw, next, budget);
                    if kind == UrlStartKind::Scheme
                        || (kind == UrlStartKind::BareHost
                            && !punct_in_authority(raw, start, i))
                    {
                        break;
                    }
                }
                let info = match punct_info {
                    Some(info) => info,
                    None => {
                        let in_authority = punct_in_authority(raw, start, i);
                        let info = analyze_fullwidth_punct_suffix(
                            raw,
                            next,
                            quote,
                            budget,
                            in_authority,
                        );
                        punct_info = Some(info);
                        info
                    }
                };
                if info.has_new_url {
                    break;
                }
                let crosses = info.incomplete
                    || info
                        .last_token_start
                        .is_some_and(|token_start| token_start >= next);
                if state == UrlScanState::Path && ch != '：' && is_path_boundary_punct(ch) {
                    if !crosses {
                        break;
                    }
                }
                if !crosses {
                    break;
                }
                crossed_fullwidth_punct = true;
                if ch == '？' {
                    state = UrlScanState::Query;
                }
                i = next;
                continue;
            }
            i = next;
            continue;
        }
        if i >= authority_start {
            match b {
                b'/' => {
                    if state == UrlScanState::Authority {
                        state = UrlScanState::Path;
                    }
                }
                b'?' => state = UrlScanState::Query,
                b'#' => state = UrlScanState::Fragment,
                92u8 => {
                    if state == UrlScanState::Authority {
                        state = UrlScanState::Path;
                    }
                }
                b'%' => {
                    if !matches!(state, UrlScanState::Query | UrlScanState::Fragment)
                        && starts_percent_query_marker(raw, i)
                    {
                        state = UrlScanState::Query;
                    }
                }
                _ => {}
            }
        }
        match b {
            b'(' => paren += 1,
            b')' => paren -= 1,
            b'[' => bracket += 1,
            b']' => bracket -= 1,
            b'{' => brace += 1,
            b'}' => brace -= 1,
            _ => {}
        }
        i += 1;
    }
    let raw_end = i;
    let mut suffix_start = raw_end;
    loop {
        if suffix_start <= start {
            break;
        }
        let ch = raw[..suffix_start].chars().next_back().unwrap();
        if ch == ')' && paren < 0 {
            suffix_start -= ch.len_utf8();
            paren += 1;
            continue;
        }
        if ch == ']' && bracket < 0 {
            suffix_start -= ch.len_utf8();
            bracket += 1;
            continue;
        }
        if ch == '}' && brace < 0 {
            suffix_start -= ch.len_utf8();
            brace += 1;
            continue;
        }
        break;
    }
    while suffix_start > start {
        let ch = raw[..suffix_start].chars().next_back().unwrap();
        if matches!(
            ch,
            '.' | ',' | '!' | '?' | ';' | ':' | '_' | '~' | '*'
        ) {
            if ch == ';' && ends_with_html_entity(&raw[start..suffix_start]) {
                break;
            }
            suffix_start -= ch.len_utf8();
        } else {
            break;
        }
    }
    (suffix_start, raw_end)
}

#[derive(Clone, Copy)]
struct ByteSpanRef {
    start: usize,
    end: usize,
    synthetic_slash: bool,
}

fn push_mapped_char_flag(
    out: &mut String,
    map: &mut Vec<ByteSpanRef>,
    ch: char,
    raw_start: usize,
    raw_end: usize,
    synthetic_slash: bool,
) {
    let before = out.len();
    out.push(ch);
    let after = out.len();
    for _ in before..after {
        map.push(ByteSpanRef {
            start: raw_start,
            end: raw_end,
            synthetic_slash,
        });
    }
}

fn push_mapped_char(
    out: &mut String,
    map: &mut Vec<ByteSpanRef>,
    ch: char,
    raw_start: usize,
    raw_end: usize,
) {
    push_mapped_char_flag(out, map, ch, raw_start, raw_end, false);
}

fn decode_escapes_with_map(raw: &str) -> (String, Vec<ByteSpanRef>) {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut map = Vec::with_capacity(raw.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some((ch, raw_end)) = control_css_escape_at(raw, i) {
            push_mapped_char(&mut out, &mut map, ch, i, raw_end);
            i = raw_end;
            continue;
        }
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'u' && i + 6 <= bytes.len() {
                let hex = &raw[i + 2..i + 6];
                if hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    if let Ok(cp) = u32::from_str_radix(hex, 16) {
                        if let Some(ch) = char::from_u32(cp) {
                            push_mapped_char(&mut out, &mut map, ch, i, i + 6);
                            i += 6;
                            continue;
                        }
                    }
                }
            }
            if bytes[i + 1] == b'x' && i + 4 <= bytes.len() {
                let hex = &raw[i + 2..i + 4];
                if hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    if let Ok(cp) = u32::from_str_radix(hex, 16) {
                        if let Some(ch) = char::from_u32(cp) {
                            push_mapped_char(&mut out, &mut map, ch, i, i + 4);
                            i += 4;
                            continue;
                        }
                    }
                }
            }
            if bytes[i + 1].is_ascii_hexdigit() {
                let mut digits_end = i + 1;
                while digits_end < bytes.len()
                    && digits_end < i + 7
                    && bytes[digits_end].is_ascii_hexdigit()
                {
                    digits_end += 1;
                }
                let mut raw_end = digits_end;
                if raw_end < bytes.len() {
                    if bytes[raw_end] == b'\r'
                        && raw_end + 1 < bytes.len()
                        && bytes[raw_end + 1] == b'\n'
                    {
                        raw_end += 2;
                    } else if bytes[raw_end].is_ascii_whitespace() {
                        raw_end += 1;
                    }
                }
                if let Ok(cp) = u32::from_str_radix(&raw[i + 1..digits_end], 16) {
                    let ch = if cp == 0 || cp > 0x10ffff {
                        '\u{fffd}'
                    } else {
                        char::from_u32(cp).unwrap_or('\u{fffd}')
                    };
                    push_mapped_char(&mut out, &mut map, ch, i, raw_end);
                    i = raw_end;
                    continue;
                }
            }
            let next = raw[i + 1..].chars().next().unwrap();
            if !matches!(next, '\n' | '\r') {
                let len = next.len_utf8();
                push_mapped_char(&mut out, &mut map, next, i, i + 1 + len);
                i += 1 + len;
                continue;
            }
        }
        let ch = raw[i..].chars().next().unwrap();
        let len = ch.len_utf8();
        push_mapped_char(&mut out, &mut map, ch, i, i + len);
        i += len;
    }
    (out, map)
}

fn decode_percent_once_with_map(raw: &str) -> Option<(String, Vec<ByteSpanRef>)> {
    let bytes = raw.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut byte_map: Vec<ByteSpanRef> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                out.push((high << 4) | low);
                byte_map.push(ByteSpanRef {
                    start: i,
                    end: i + 3,
                    synthetic_slash: false,
                });
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        byte_map.push(ByteSpanRef {
            start: i,
            end: i + 1,
            synthetic_slash: false,
        });
        i += 1;
    }
    if std::str::from_utf8(&out).is_ok() {
        let text = String::from_utf8(out).expect("valid utf8");
        return Some((text, byte_map));
    }
    let mut text = String::with_capacity(out.len());
    let mut map: Vec<ByteSpanRef> = Vec::with_capacity(out.len());
    let mut cursor = 0usize;
    while cursor < out.len() {
        match std::str::from_utf8(&out[cursor..]) {
            Ok(valid) => {
                let mut offset = cursor;
                for ch in valid.chars() {
                    let len = ch.len_utf8();
                    let raw_span = ByteSpanRef {
                        start: byte_map[offset].start,
                        end: byte_map[offset + len - 1].end,
                        synthetic_slash: false,
                    };
                    let before = text.len();
                    text.push(ch);
                    let after = text.len();
                    for _ in before..after {
                        map.push(raw_span);
                    }
                    offset += len;
                }
                cursor = out.len();
            }
            Err(err) => {
                let valid_len = err.valid_up_to();
                if valid_len > 0 {
                    let valid = std::str::from_utf8(&out[cursor..cursor + valid_len])
                        .expect("valid utf8 prefix");
                    let mut offset = cursor;
                    for ch in valid.chars() {
                        let len = ch.len_utf8();
                        let raw_span = ByteSpanRef {
                            start: byte_map[offset].start,
                            end: byte_map[offset + len - 1].end,
                            synthetic_slash: false,
                        };
                        let before = text.len();
                        text.push(ch);
                        let after = text.len();
                        for _ in before..after {
                            map.push(raw_span);
                        }
                        offset += len;
                    }
                    cursor += valid_len;
                    continue;
                }
                let invalid_len = err.error_len().unwrap_or(out.len() - cursor).max(1);
                let raw_span = ByteSpanRef {
                    start: byte_map[cursor].start,
                    end: byte_map[(cursor + invalid_len - 1).min(out.len() - 1)].end,
                    synthetic_slash: false,
                };
                let before = text.len();
                text.push('\u{fffd}');
                let after = text.len();
                for _ in before..after {
                    map.push(raw_span);
                }
                cursor += invalid_len;
            }
        }
    }
    let _ = map.len();
    Some((text, map))
}

fn apply_raw_spans(raw: &str, mut spans: Vec<(usize, usize)>) -> String {
    if spans.is_empty() {
        return raw.to_string();
    }
    spans.sort_unstable();
    let len = raw.len();
    let mut out = String::with_capacity(len);
    let mut cursor = 0usize;
    for (start, end) in spans {
        let start = start.min(len);
        let end = end.min(len);
        if start >= end || end <= cursor {
            continue;
        }
        let start = start.max(cursor);
        if start > cursor {
            out.push_str(&raw[cursor..start]);
        }
        cursor = end;
    }
    if cursor < len {
        out.push_str(&raw[cursor..]);
    }
    out
}

fn control_css_escape_at(raw: &str, i: usize) -> Option<(char, usize)> {
    let bytes = raw.as_bytes();
    let b = *bytes.get(i)?;
    let mut digits = String::new();
    if b == 0 {
        digits.push('0');
    } else if (1..=9).contains(&b) {
        digits.push((b'0' + b) as char);
    } else if (0x10..=0x1f).contains(&b) {
        let mut v = b;
        let mut tmp = [0u8; 4];
        let mut n = 0usize;
        while v > 0 {
            tmp[n] = b'0' + (v % 8);
            n += 1;
            v /= 8;
        }
        for k in (0..n).rev() {
            digits.push(tmp[k] as char);
        }
    } else {
        return None;
    }
    let mut j = i + 1;
    while j < bytes.len() && digits.len() < 6 {
        let ch = bytes[j];
        if ch.is_ascii_hexdigit() {
            digits.push(ch as char);
            j += 1;
        } else {
            break;
        }
    }
    if digits.len() < 2 {
        return None;
    }
    let cp = u32::from_str_radix(&digits, 16).ok()?;
    let ch = char::from_u32(cp)?;
    if !ch.is_ascii_graphic() {
        return None;
    }
    let mut end = j;
    if end < bytes.len() {
        if bytes[end] == b'\r' && end + 1 < bytes.len() && bytes[end + 1] == b'\n' {
            end += 2;
        } else if bytes[end].is_ascii_whitespace() {
            end += 1;
        }
    }
    Some((ch, end))
}

fn has_control_css_escape(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if control_css_escape_at(raw, i).is_some() {
            return true;
        }
        i += 1;
    }
    false
}

fn collect_decoded_candidate_view_spans(
    view: &LayerView,
    start: usize,
    end: usize,
    depth: usize,
    budget: &mut ScanBudget,
    out: &mut Vec<(usize, usize)>,
) {
    if depth > MAX_SCAN_DEPTH || start >= end || end > view.text.len() {
        return;
    }
    let candidate_view = view_slice(view, start, end);
    if let Some(mut spans) = clean_view_candidate(&candidate_view, depth + 1, true, budget) {
        out.append(&mut spans);
    }
}

fn collect_decoded_view_redactions(
    view: &LayerView,
    depth: usize,
    budget: &mut ScanBudget,
    out: &mut Vec<(usize, usize)>,
) {
    if view.text.is_empty() || depth > MAX_SCAN_DEPTH || budget.is_exhausted() {
        return;
    }
    if !budget.charge(view.text.len().saturating_mul(2), 1) {
        return;
    }
    let decoded = view.text.as_str();
    let bytes = decoded.as_bytes();
    let lower = decoded.to_ascii_lowercase();
    let lower_bytes = lower.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if budget.is_exhausted() {
            return;
        }
        let mut start = None;
        if i + 7 <= bytes.len()
            && &lower_bytes[i..i + 7] == b"http://"
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            start = Some(i);
        } else if i + 8 <= bytes.len()
            && &lower_bytes[i..i + 8] == b"https://"
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            start = Some(i);
        } else if i + 7 <= bytes.len()
            && &lower_bytes[i..i + 7] == b"https:/"
            && !(i + 8 <= bytes.len() && &lower_bytes[i..i + 8] == b"https://")
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            start = Some(i);
        } else if i + 6 <= bytes.len()
            && &lower_bytes[i..i + 6] == b"http:/"
            && !(i + 7 <= bytes.len() && &lower_bytes[i..i + 7] == b"http://")
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            start = Some(i);
        } else if i + 2 < bytes.len()
            && bytes[i] == b'/'
            && bytes[i + 1] == b'/'
            && bytes[i + 2] != b'/'
        {
            start = Some(i);
        } else if i + 1 < bytes.len()
            && bytes[i] == b'/'
            && bytes[i + 1] != b'/'
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            start = Some(i);
        }
        if let Some(st) = start {
            let quote = quote_terminator_before(decoded, st);
            let (suffix_start, _) = scan_url_end(decoded, st, quote, budget);
            let candidate_end = suffix_start.max(st + 1).min(bytes.len());
            collect_decoded_candidate_view_spans(
                view,
                st,
                candidate_end,
                depth,
                budget,
                out,
            );
            i = candidate_end.max(st + 1);
            continue;
        }
        i += 1;
    }
    if budget.is_exhausted() {
        return;
    }
    let normalized = normalize_detection_view(view, budget);
    if !normalized.complete || budget.is_exhausted() {
        return;
    }
    let norm = &normalized.view;
    let lower_norm = norm.text.to_ascii_lowercase();
    let norm_bytes = norm.text.as_bytes();
    let needle = "xiaohongshu.com";
    let mut search = 0usize;
    while search + needle.len() <= lower_norm.len() {
        if budget.is_exhausted() {
            return;
        }
        let Some(rel) = lower_norm[search..].find(needle) else {
            break;
        };
        let at = search + rel;
        let host_end = at + needle.len();
        let mut host_start = at;
        while host_start > 0 {
            let prev_idx = host_start - 1;
            let prev = norm_bytes[prev_idx];
            if prev.is_ascii_alphanumeric() || matches!(prev, b'.' | b'-' | b'_' | b'%') {
                host_start -= 1;
                continue;
            }
            if prev == b'/'
                && norm
                    .map
                    .get(prev_idx)
                    .is_some_and(|span| span.synthetic_slash)
            {
                host_start -= 1;
                continue;
            }
            break;
        }
        let host_has_synth = norm
            .map
            .get(host_start..host_end.min(norm.map.len()))
            .is_some_and(|slice| slice.iter().any(|span| span.synthetic_slash));
        let mut valid_boundary = true;
        if host_start > 0 {
            let prev = norm_bytes[host_start - 1];
            if prev.is_ascii_alphanumeric()
                || matches!(prev, b'.' | b'-' | b'_' | b'%')
                || (matches!(prev, b'/' | b':') && !(host_has_synth && prev == b'/'))
            {
                valid_boundary = false;
            }
        }
        if valid_boundary {
            let quote = quote_terminator_before(&norm.text, host_start);
            let (suffix_start, _) = scan_url_end(&norm.text, host_start, quote, budget);
            if suffix_start > host_start {
                collect_decoded_candidate_view_spans(
                    norm,
                    host_start,
                    suffix_start,
                    depth,
                    budget,
                    out,
                );
            }
        }
        search = at + needle.len();
    }
}

fn scrub_escaped_urls(raw: &str, depth: usize, budget: &mut ScanBudget) -> String {
    if (!raw.contains('\\') && !has_control_css_escape(raw)) || depth > MAX_SCAN_DEPTH {
        return raw.to_string();
    }
    if !budget.charge(raw.len().saturating_mul(4), 2) {
        return String::new();
    }
    let (decoded, map) = decode_escapes_with_map(raw);
    if decoded == raw {
        return raw.to_string();
    }
    let decoded_view = LayerView {
        text: decoded,
        map,
    };
    let mut raw_spans: Vec<(usize, usize)> = Vec::new();
    collect_decoded_view_redactions(&decoded_view, depth + 1, budget, &mut raw_spans);
    if budget.is_exhausted() {
        return String::new();
    }
    apply_raw_spans(raw, raw_spans)
}

fn is_encoded_candidate_boundary(raw: &str, pos: usize) -> bool {
    if pos == 0 {
        return true;
    }
    let prev = raw.as_bytes()[pos - 1];
    !(prev.is_ascii_alphanumeric() || prev == b'%' || prev == b'.')
}

fn prefix_cleanable_candidate(text: &str, budget: &mut ScanBudget) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("http:/")
        || lower.starts_with("https:/")
        || text.starts_with("//")
    {
        return true;
    }
    let rest = text.strip_prefix('/').unwrap_or(text);
    let end = rest
        .find(['/', '?', '#', '\\', ' ', '"', '\'', '<', '>', '`', '|'])
        .unwrap_or(rest.len());
    if end == 0 {
        return false;
    }
    let authority = &rest[..end];
    if authority.contains('%') {
        return false;
    }
    classify_host_budgeted(extract_host_raw(authority), budget) == HostClass::Xhs
}

fn decoded_prefix_cleanable(raw: &str, start: usize, budget: &mut ScanBudget) -> bool {
    let mut end = (start + 512).min(raw.len());
    while end > start && !raw.is_char_boundary(end) {
        end -= 1;
    }
    let mut current = raw[start..end].to_string();
    loop {
        if prefix_cleanable_candidate(&current, budget) {
            return true;
        }
        let mapped = map_host_unicode(&current);
        let entities = decode_html_entities(&mapped);
        let next = percent_decode_once(&entities);
        if !budget.charge(current.len().saturating_add(next.len()), 1) {
            return true;
        }
        if next == current {
            break;
        }
        current = next;
    }
    false
}

fn percent_marker_len_at(raw: &str, pos: usize) -> Option<usize> {
    let bytes = raw.as_bytes();
    if bytes.get(pos) == Some(&b'%') {
        return Some(1);
    }
    let ch = raw.get(pos..)?.chars().next()?;
    if ch == '％' || ch == '﹪' {
        Some(ch.len_utf8())
    } else {
        None
    }
}

fn scrub_encoded_candidates_top(raw: &str, depth: usize, budget: &mut ScanBudget) -> String {
    if raw.len() < 5
        || !(raw.contains('%') || raw.contains('％') || raw.contains('﹪'))
        || depth > MAX_SCAN_DEPTH
    {
        return raw.to_string();
    }
    let bytes = raw.as_bytes();
    let mut out = String::new();
    let mut changed = false;
    let mut cursor = 0usize;
    let mut i = 0usize;
    let mut failed_prefix_start: Option<usize> = None;
    while i < bytes.len() {
        let Some(marker_len) = percent_marker_len_at(raw, i) else {
            i += 1;
            continue;
        };
        if i + marker_len + 2 > bytes.len()
            || hex_nibble(bytes[i + marker_len]).is_none()
            || hex_nibble(bytes[i + marker_len + 1]).is_none()
        {
            i += marker_len;
            continue;
        }
        let mut start = i;
        if !is_encoded_candidate_boundary(raw, i) {
            let mut j = i;
            while j > 0 {
                let prev = bytes[j - 1];
                if prev.is_ascii_alphanumeric() || matches!(prev, b'.' | b'-' | b'_' | b'%') {
                    j -= 1;
                } else {
                    break;
                }
            }
            if j == i {
                i += 1;
                continue;
            }
            if j > 0 {
                let before = bytes[j - 1];
                if before.is_ascii_alphanumeric()
                    || matches!(before, b'.' | b'-' | b'_' | b'%')
                {
                    i += 1;
                    continue;
                }
            }
            if failed_prefix_start == Some(j) || !decoded_prefix_cleanable(raw, j, budget) {
                failed_prefix_start = Some(j);
                i += 1;
                continue;
            }
            start = j;
        }
        let quote = quote_terminator_before(raw, start);
        let (suffix_start, raw_end) = scan_url_end(raw, start, quote, budget);
        if suffix_start <= start {
            i += 1;
            continue;
        }
        let candidate = &raw[start..suffix_start];
        let suffix = &raw[suffix_start..raw_end];
        let split_outer = start > 0 && raw.as_bytes()[start - 1] == b'=';
        if split_outer && !decoded_prefix_cleanable(raw, start, budget) {
            failed_prefix_start = Some(start);
            i = suffix_start.max(i + 1);
            continue;
        }
        let value = match if split_outer {
            clean_top_encoded_candidate(candidate, depth + 1, budget)
        } else {
            clean_candidate_with_layers(candidate, depth + 1, budget)
        } {
            Some(value) => value,
            None => {
                failed_prefix_start = Some(start);
                i = suffix_start.max(i + 1);
                continue;
            }
        };
        if value != candidate {
            if !changed {
                changed = true;
                out.reserve(raw.len());
            }
            out.push_str(&raw[cursor..start]);
            out.push_str(&value);
            out.push_str(suffix);
            cursor = raw_end;
            i = raw_end;
            continue;
        }
        failed_prefix_start = Some(start);
        i = suffix_start.max(i + 1);
    }
    if !changed {
        return raw.to_string();
    }
    out.push_str(&raw[cursor..]);
    out
}

fn matches_ascii_ignore_case(hay: &[u8], needle: &[u8]) -> bool {
    hay.len() == needle.len()
        && hay
            .iter()
            .zip(needle.iter())
            .all(|(left, right)| left.eq_ignore_ascii_case(right))
}

fn raw_host_start_guess(raw: &str, normalized: Option<&LayerView>, host_start: usize) -> Option<usize> {
    if let Some(view) = normalized {
        view.map.get(host_start).map(|span| span.start)
    } else if host_start < raw.len() {
        Some(host_start)
    } else {
        None
    }
}
fn scrub_bare_hosts_scan(
    raw: &str,
    scan: &str,
    normalized: Option<&LayerView>,
    depth: usize,
    budget: &mut ScanBudget,
) -> String {
    const HOST_PREFIX: &[u8] = b"xiaohongshu";
    let scan_bytes = scan.as_bytes();
    let mut out = String::new();
    let mut changed = false;
    let mut cursor = 0usize;
    let mut i = 0usize;
    while i + HOST_PREFIX.len() <= scan_bytes.len() {
        if !matches_ascii_ignore_case(&scan_bytes[i..i + HOST_PREFIX.len()], HOST_PREFIX) {
            i += 1;
            continue;
        }
        let mut host_end = i + HOST_PREFIX.len();
        let dot_start = host_end;
        while host_end < scan_bytes.len() && scan_bytes[host_end] == b'.' {
            host_end += 1;
        }
        if host_end == dot_start
            || host_end + 3 > scan_bytes.len()
            || !matches_ascii_ignore_case(&scan_bytes[host_end..host_end + 3], b"com")
        {
            i += HOST_PREFIX.len();
            continue;
        }
        host_end += 3;
        while host_end < scan_bytes.len() && scan_bytes[host_end] == b'.' {
            host_end += 1;
        }
        let mut host_start = i;
        while host_start > 0 {
            let prev_idx = host_start - 1;
            let prev = scan_bytes[prev_idx];
            if prev.is_ascii_alphanumeric() || matches!(prev, b'.' | b'-' | b'_' | b'%') {
                if prev == b'.'
                    && normalized.is_some_and(|view| {
                        view.map.get(prev_idx).is_some_and(|span| {
                            raw.get(span.start..span.end).is_some_and(|value| {
                                value.chars().any(|c| matches!(c, '。' | '．' | '｡'))
                            })
                        })
                    })
                {
                    break;
                }
                host_start -= 1;
                continue;
            }
            if prev == b'/'
                && normalized.is_some_and(|view| {
                    view.map
                        .get(prev_idx)
                        .is_some_and(|span| span.synthetic_slash)
                })
            {
                host_start -= 1;
                continue;
            }
            break;
        }
        let host_has_synthetic_slash = normalized.is_some_and(|view| {
            host_start < view.map.len()
                && view
                    .map
                    .get(host_start..host_end.min(view.map.len()))
                    .is_some_and(|slice| slice.iter().any(|span| span.synthetic_slash))
        });
        let raw_prev_encoded_sep = match normalized {
            Some(view) => view
                .map
                .get(host_start)
                .map(|span| {
                    span.start > 0
                        && (!raw.as_bytes()[span.start - 1].is_ascii()
                            || matches!(raw.as_bytes()[span.start - 1], b';' | b'%'))
                })
                .unwrap_or(false),
            None => false,
        };
        let mut allow_encoded_scheme_prefix = false;
        if host_start >= 2
            && scan_bytes[host_start - 1] == b'/'
            && scan_bytes[host_start - 2] == b'/'
        {
            let pair_start = host_start - 2;
            let mut scheme_start = pair_start;
            let mut scheme_ok = false;
            if pair_start > 0 && scan_bytes[pair_start - 1] == b':' {
                let scheme_end = pair_start - 1;
                let mut p = scheme_end;
                while p > 0
                    && (scan_bytes[p - 1].is_ascii_alphanumeric()
                        || matches!(scan_bytes[p - 1], b'+' | b'-' | b'.'))
                {
                    p -= 1;
                }
                if p < scheme_end && valid_structural_scheme(&scan[p..scheme_end]) {
                    scheme_start = p;
                    scheme_ok = true;
                }
            }
            if !scheme_ok
                && (pair_start == 0
                    || is_protocol_relative_boundary(scan_bytes[pair_start - 1]))
            {
                scheme_start = pair_start;
                scheme_ok = true;
            }
            if scheme_ok && let Some(view) = normalized {
                let raw_prefix_start = view
                    .map
                    .get(scheme_start)
                    .map(|span| span.start)
                    .unwrap_or(raw.len());
                let raw_host_guess = view
                    .map
                    .get(host_start)
                    .map(|span| span.start)
                    .unwrap_or(raw.len());
                allow_encoded_scheme_prefix = raw
                    .get(raw_prefix_start..raw_host_guess)
                    .is_some_and(|prefix| prefix.as_bytes() != scan[scheme_start..host_start].as_bytes());
            }
        }
        let raw_prev_continuation = raw_host_start_guess(raw, normalized, host_start)
            .is_some_and(|start| {
                start > 0
                    && (raw.as_bytes()[start - 1].is_ascii_alphanumeric()
                        || matches!(raw.as_bytes()[start - 1], b'.' | b'-' | b'_' | b'%'))
            });
        let prev_synthetic_slash = normalized
            .and_then(|view| view.map.get(host_start.saturating_sub(1)))
            .is_some_and(|span| span.synthetic_slash);
        let prev_sentence_dot = host_start > 0
            && scan_bytes[host_start - 1] == b'.'
            && normalized.is_some_and(|view| {
                view.map
                    .get(host_start - 1)
                    .and_then(|span| raw.get(span.start..span.end))
                    .is_some_and(|value| value.chars().any(|c| matches!(c, '。' | '．' | '｡')))
            });
        if host_start > 0 {
            let prev = scan_bytes[host_start - 1];
            let blocked = raw_prev_continuation
                || prev.is_ascii_alphanumeric()
                || (matches!(prev, b'.' | b'-' | b'_' | b'%') && !prev_sentence_dot)
                || (matches!(prev, b'/' | b':')
                    && !raw_prev_encoded_sep
                    && !allow_encoded_scheme_prefix
                    && !prev_synthetic_slash
                    && !(host_has_synthetic_slash && prev == b'/'));
            if blocked {
                i += HOST_PREFIX.len();
                continue;
            }
        }
        if host_end < scan_bytes.len() && scan_bytes[host_end] == b':' {
            let mut port_end = host_end + 1;
            while port_end < scan_bytes.len() && scan_bytes[port_end].is_ascii_digit() {
                port_end += 1;
            }
            if port_end > host_end + 1 {
                host_end = port_end;
            }
        }
        let host = &scan[host_start..host_end];
        let host_class = classify_host_budgeted(extract_host_raw(host), budget);
        if host_class == HostClass::Other {
            i += HOST_PREFIX.len();
            continue;
        }
        if host_end >= scan_bytes.len()
            || !matches!(scan_bytes[host_end], b'/' | b'?' | b'#')
        {
            i += HOST_PREFIX.len();
            continue;
        }
        let raw_url_start = match normalized {
            Some(view) => view
                .map
                .get(host_start)
                .map(|span| span.start)
                .unwrap_or(raw.len()),
            None => host_start,
        };
        if raw_url_start >= raw.len() {
            i += HOST_PREFIX.len();
            continue;
        }
        let quote = quote_terminator_before(raw, raw_url_start);
        let (suffix_start, raw_end) = scan_url_end(raw, raw_url_start, quote, budget);
        if suffix_start <= raw_url_start {
            i += HOST_PREFIX.len();
            continue;
        }
        let candidate = &raw[raw_url_start..suffix_start];
        let suffix = &raw[suffix_start..raw_end];
        let with_scheme = format!("https://{candidate}");
        let Some(cleaned) = clean_candidate_with_layers(&with_scheme, depth + 1, budget) else {
            let resume = match normalized {
                Some(view) => view
                    .map
                    .iter()
                    .position(|span| span.start >= suffix_start)
                    .unwrap_or(view.map.len()),
                None => suffix_start,
            };
            i = resume.max(i + HOST_PREFIX.len());
            continue;
        };
        let final_cleaned = cleaned
            .strip_prefix("https://")
            .or_else(|| cleaned.strip_prefix("http://"))
            .unwrap_or(&cleaned);
        if final_cleaned != candidate {
            if !changed {
                changed = true;
                out.reserve(raw.len());
            }
            out.push_str(&raw[cursor..raw_url_start]);
            out.push_str(final_cleaned);
            out.push_str(suffix);
            cursor = raw_end;
            let resume = match normalized {
                Some(view) => view
                    .map
                    .iter()
                    .position(|span| span.start >= raw_end)
                    .unwrap_or(view.map.len()),
                None => raw_end,
            };
            i = resume;
            continue;
        }
        let resume = match normalized {
            Some(view) => view
                .map
                .iter()
                .position(|span| span.start >= suffix_start)
                .unwrap_or(view.map.len()),
            None => suffix_start,
        };
        i = resume.max(i + HOST_PREFIX.len());
    }
    if !changed {
        return raw.to_string();
    }
    out.push_str(&raw[cursor..]);
    out
}

fn scrub_bare_xhs_fail_closed_chunks(raw: &str, depth: usize, budget: &mut ScanBudget) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut start = 0usize;
    for (idx, ch) in raw.char_indices() {
        if ch.is_whitespace() {
            if start < idx {
                let chunk = &raw[start..idx];
                let normalized = normalize_detection_view(&root_view(chunk), budget);
                if normalized.complete {
                    out.push_str(&scrub_bare_hosts_scan(
                        chunk,
                        &normalized.view.text,
                        Some(&normalized.view),
                        depth,
                        budget,
                    ));
                }
            }
            out.push(ch);
            start = idx + ch.len_utf8();
        }
    }
    if start < raw.len() {
        let chunk = &raw[start..];
        let normalized = normalize_detection_view(&root_view(chunk), budget);
        if normalized.complete {
            out.push_str(&scrub_bare_hosts_scan(
                chunk,
                &normalized.view.text,
                Some(&normalized.view),
                depth,
                budget,
            ));
        }
    }
    out
}

fn scrub_bare_xhs_hosts_top(raw: &str, depth: usize, budget: &mut ScanBudget) -> String {
    if raw.len() < 25 || depth > MAX_SCAN_DEPTH {
        return raw.to_string();
    }
    if raw.is_ascii() && !raw.contains('&') {
        return scrub_bare_hosts_scan(raw, raw, None, depth, budget);
    }
    let normalized = normalize_detection_view(&root_view(raw), budget);
    if !normalized.complete {
        return scrub_bare_xhs_fail_closed_chunks(raw, depth, budget);
    }
    scrub_bare_hosts_scan(
        raw,
        &normalized.view.text,
        Some(&normalized.view),
        depth,
        budget,
    )
}

/// 清洗单个 URL 候选：接受任意 scheme（含 IDN/非 HTTP 外层以递归清洗内部嵌套）；
/// 规范识别尾点/百分号/Unicode/大小写 XHS host；路径/query/fragment 全递归清洗；
/// 未发生更改返回 `None`。
fn candidate_parses_as_url(raw_candidate: &str) -> bool {
    let decoded = decode_html_entities(raw_candidate);
    let lower = decoded.to_ascii_lowercase();
    if decoded.starts_with("//")
        || lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("http:/")
        || lower.starts_with("https:/")
        || lower.starts_with("http%3a//")
        || lower.starts_with("https%3a//")
    {
        return true;
    }
    let mut current = decoded;
    for _ in 0..12 {
        let next = percent_decode_once(&current);
        if next == current {
            break;
        }
        current = next;
        let lower_current = current.to_ascii_lowercase();
        if lower_current.starts_with("http://") || lower_current.starts_with("https://") {
            return true;
        }
    }
    false
}

#[derive(Clone)]
struct LayerView {
    text: String,
    map: Vec<ByteSpanRef>,
}

fn root_view(raw: &str) -> LayerView {
    LayerView {
        text: raw.to_string(),
        map: (0..raw.len())
            .map(|i| ByteSpanRef { start: i, end: i + 1, synthetic_slash: false })
            .collect(),
    }
}

fn compose_local_map(local: &[ByteSpanRef], parent: &[ByteSpanRef]) -> Vec<ByteSpanRef> {
    local
        .iter()
        .map(|span| {
            let start = parent.get(span.start).map(|p| p.start).unwrap_or(0);
            let end = if span.end > span.start {
                parent
                    .get(span.end - 1)
                    .map(|p| p.end)
                    .unwrap_or(start)
            } else {
                start
            };
            let parent_synthetic_slash = parent
                .get(span.start)
                .is_some_and(|parent_span| parent_span.synthetic_slash);
            ByteSpanRef {
                start,
                end,
                synthetic_slash: span.synthetic_slash || parent_synthetic_slash,
            }
        })
        .collect()
}

fn view_slice(view: &LayerView, start: usize, end: usize) -> LayerView {
    let start = start.min(view.text.len());
    let end = end.min(view.text.len()).max(start);
    if start == end {
        return LayerView {
            text: String::new(),
            map: Vec::new(),
        };
    }
    LayerView {
        text: view.text[start..end].to_string(),
        map: view.map[start..end].to_vec(),
    }
}

fn view_raw_span(view: &LayerView, start: usize, end: usize) -> Option<(usize, usize)> {
    if start >= end || end > view.map.len() {
        return None;
    }
    let a = view.map[start].start;
    let b = view.map[end - 1].end;
    if a < b { Some((a, b)) } else { None }
}

fn view_entity_once(view: &LayerView) -> Option<LayerView> {
    let (text, local) = decode_entities_once_with_map(&view.text)?;
    let map = compose_local_map(&local, &view.map);
    Some(LayerView { text, map })
}

fn view_nfkc(view: &LayerView) -> LayerView {
    if view.text.is_ascii() {
        return view.clone();
    }
    let mut out = String::with_capacity(view.text.len());
    let mut map: Vec<ByteSpanRef> = Vec::with_capacity(view.text.len());
    for (idx, ch) in view.text.char_indices() {
        if idx >= view.map.len() {
            break;
        }
        let raw_start = view.map[idx].start;
        let raw_end = view
            .map
            .get(idx + ch.len_utf8() - 1)
            .map(|s| s.end)
            .unwrap_or(raw_start);
        let parent_synthetic_slash = view
            .map
            .get(idx)
            .is_some_and(|span| span.synthetic_slash);
        let mut mapped = String::new();
        push_nfkc_url_char(&mut mapped, ch);
        let synthetic_slash = mapped.len() > 1 && mapped.contains('/') && ch != '/';
        for mch in mapped.chars() {
            push_mapped_char_flag(
                &mut out,
                &mut map,
                mch,
                raw_start,
                raw_end,
                mch == '/' && (synthetic_slash || parent_synthetic_slash),
            );
        }
    }
    LayerView { text: out, map }
}

struct NormalizeResult {
    view: LayerView,
    complete: bool,
}

fn normalize_structure_view(view: &LayerView, budget: &mut ScanBudget) -> NormalizeResult {
    if view.text.is_ascii() && !view.text.contains('&') {
        return NormalizeResult {
            view: view.clone(),
            complete: true,
        };
    }
    let mut current = view.clone();
    loop {
        let before = current.text.clone();
        let mut next = view_nfkc(&current);
        if next.text.contains('&')
            && let Some(entity) = view_entity_once(&next)
        {
            next = entity;
        }
        if !budget.charge(current.text.len().saturating_add(next.text.len()), 1) {
            return NormalizeResult {
                view: current,
                complete: false,
            };
        }
        if next.text == before {
            return NormalizeResult {
                view: next,
                complete: true,
            };
        }
        current = next;
    }
}

fn normalize_detection_view(view: &LayerView, budget: &mut ScanBudget) -> NormalizeResult {
    if view.text.is_ascii() && !view.text.contains('&') && !view.text.contains('%') {
        return NormalizeResult {
            view: view.clone(),
            complete: true,
        };
    }
    let mut current = view.clone();
    loop {
        let before = current.text.clone();
        let mut next = view_nfkc(&current);
        if next.text.contains('&')
            && let Some(entity) = view_entity_once(&next)
        {
            next = entity;
        }
        if next.text.contains('%')
            && let Some(percent) = view_percent_child(&next)
        {
            next = percent;
        }
        if !budget.charge(current.text.len().saturating_add(next.text.len()), 1) {
            return NormalizeResult {
                view: current,
                complete: false,
            };
        }
        if next.text == before {
            return NormalizeResult {
                view: next,
                complete: true,
            };
        }
        current = next;
    }
}

fn view_percent_child(view: &LayerView) -> Option<LayerView> {
    if !view.text.contains('%') {
        return None;
    }
    let (text, local) = decode_percent_once_with_map(&view.text)?;
    if text == view.text {
        return None;
    }
    let map = compose_local_map(&local, &view.map);
    Some(LayerView { text, map })
}

fn effective_nested_mode(mode: ParamDropMode) -> ParamDropMode {
    mode
}

fn encoded_syntax_nested_mode(mode: ParamDropMode, xhs_context: bool) -> ParamDropMode {
    if mode == ParamDropMode::None && xhs_context {
        ParamDropMode::Sensitive
    } else {
        mode
    }
}

fn is_fully_percent_encoded_ascii(input: &str) -> bool {
    let bytes = input.as_bytes();
    if bytes.len() < 3 || bytes.len() % 3 != 0 {
        return false;
    }
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'%'
            || hex_nibble(bytes[i + 1]).is_none()
            || hex_nibble(bytes[i + 2]).is_none()
        {
            return false;
        }
        i += 3;
    }
    true
}

fn decode_fully_percent_ascii(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    if bytes.len() % 3 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 3);
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'%' {
            return None;
        }
        let high = hex_nibble(bytes[i + 1])?;
        let low = hex_nibble(bytes[i + 2])?;
        out.push((high << 4) | low);
        i += 3;
    }
    String::from_utf8(out).ok()
}

fn clean_fully_percent_encoded_candidate(
    raw: &str,
    depth: usize,
    budget: &mut ScanBudget,
) -> Option<String> {
    if depth > MAX_SCAN_DEPTH || !is_fully_percent_encoded_ascii(raw) {
        return None;
    }
    if budget.is_exhausted() {
        return Some(String::new());
    }
    let mut layers: Vec<String> = Vec::new();
    let mut current = raw.to_string();
    let mut steps = 0usize;
    while is_fully_percent_encoded_ascii(&current) {
        if !budget.charge(current.len(), 1) {
            return Some(String::new());
        }
        let Some(next) = decode_fully_percent_ascii(&current) else {
            return Some(String::new());
        };
        if next == current {
            break;
        }
        layers.push(current);
        current = next;
        steps += 1;
    }
    if layers.is_empty() {
        return None;
    }
    let leaf = normalize_structure_view(&root_view(&current), budget);
    if !leaf.complete || budget.is_exhausted() {
        return Some(String::new());
    }
    let leaf_spans = scan_embedded_urls_in_view(&leaf.view, depth + 1, budget);
    if budget.is_exhausted() {
        return Some(String::new());
    }
    if leaf_spans.is_empty() {
        return None;
    }
    let mut mapped = leaf_spans;
    for _ in 0..steps {
        let mut next = Vec::with_capacity(mapped.len());
        for (start, end) in mapped {
            if start < end {
                let Some(a) = start.checked_mul(3) else {
                    return Some(String::new());
                };
                let Some(b) = end.checked_mul(3) else {
                    return Some(String::new());
                };
                next.push((a, b));
            }
        }
        mapped = next;
    }
    let out = apply_raw_spans(raw, mapped);
    if out != raw { Some(out) } else { None }
}

fn valid_structural_scheme(scheme: &str) -> bool {
    let bytes = scheme.as_bytes();
    if bytes.is_empty() || bytes.len() > 32 || !bytes[0].is_ascii_alphabetic() {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

fn find_embedded_url_start(text: &str, from: usize) -> Option<(usize, bool)> {
    let bytes = text.as_bytes();
    let lower = text.to_ascii_lowercase();
    let lower_bytes = lower.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        let prev_is_alnum = i > 0 && bytes[i - 1].is_ascii_alphanumeric();
        if !prev_is_alnum {
            for scheme in ["https://", "http://", "https:/", "http:/"] {
                if lower_bytes[i..].starts_with(scheme.as_bytes()) {
                    return Some((i, false));
                }
            }
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            let prev = if i == 0 { 0u8 } else { bytes[i - 1] };
            if !(prev.is_ascii_alphanumeric()
                || matches!(prev, b'.' | b'-' | b'_' | b'%' | 92u8))
            {
                let mut scheme_start = i;
                while scheme_start > 0
                    && (bytes[scheme_start - 1].is_ascii_alphanumeric()
                        || matches!(bytes[scheme_start - 1], b'+' | b'-' | b'.'))
                {
                    scheme_start -= 1;
                }
                if scheme_start > 0
                    && bytes[scheme_start - 1] == b':'
                    && valid_structural_scheme(&text[scheme_start..i])
                {
                    return Some((scheme_start, false));
                }
                return Some((i, false));
            }
        }
        const BARE_XHS_HOST: &[u8] = b"xiaohongshu.com";
        if i + BARE_XHS_HOST.len() <= bytes.len()
            && lower_bytes[i..i + BARE_XHS_HOST.len()] == *BARE_XHS_HOST
        {
            let mut host_start = i;
            while host_start > 0 {
                let prev = bytes[host_start - 1];
                if prev.is_ascii_alphanumeric() || matches!(prev, b'.' | b'-' | b'_' | b'%') {
                    host_start -= 1;
                } else {
                    break;
                }
            }
            if host_start == 0
                || !(bytes[host_start - 1].is_ascii_alphanumeric()
                    || matches!(bytes[host_start - 1], b'.' | b'-' | b'_' | b'%' | b'@'))
            {
                return Some((host_start, true));
            }
        }
        i += 1;
    }
    None
}

fn find_embedded_url_start_for_view(view: &LayerView, from: usize) -> Option<(usize, bool)> {
    let (mut start, bare) = find_embedded_url_start(&view.text, from)?;
    if bare {
        let bytes = view.text.as_bytes();
        while start > 0 {
            let prev = start - 1;
            let b = bytes[prev];
            if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'%') {
                start -= 1;
                continue;
            }
            if b == b'/' && view.map.get(prev).is_some_and(|span| span.synthetic_slash) {
                start -= 1;
                continue;
            }
            break;
        }
    }
    Some((start, bare))
}

fn scan_embedded_urls_in_view(
    view: &LayerView,
    depth: usize,
    budget: &mut ScanBudget,
) -> Vec<(usize, usize)> {
    if depth > MAX_SCAN_DEPTH || view.text.is_empty() || budget.is_exhausted() {
        return Vec::new();
    }
    if !budget.charge(view.text.len(), 1) {
        return Vec::new();
    }
    let mut spans = Vec::new();
    let mut cursor = 0usize;
    while cursor < view.text.len() {
        let Some((start, bare)) = find_embedded_url_start_for_view(view, cursor) else {
            break;
        };
        if start >= view.text.len() {
            break;
        }
        let quote = quote_terminator_before(&view.text, start);
        let (suffix_start, raw_end) = scan_url_end(&view.text, start, quote, budget);
        if suffix_start <= start {
            cursor = start + 1;
            continue;
        }
        let candidate = view_slice(view, start, suffix_start);
        if let Some(mut found) = clean_view_candidate(&candidate, depth + 1, bare, budget) {
            spans.append(&mut found);
        }
        if budget.is_exhausted() {
            break;
        }
        cursor = raw_end.max(start + 1);
    }
    spans
}

fn clean_small_value_view(
    view: &LayerView,
    mode: ParamDropMode,
    depth: usize,
    budget: &mut ScanBudget,
) -> Vec<(usize, usize)> {
    if depth > MAX_SCAN_DEPTH || view.text.is_empty() {
        return Vec::new();
    }
    let fail_closed = || {
        view_raw_span(view, 0, view.text.len())
            .into_iter()
            .collect::<Vec<_>>()
    };
    if budget.is_exhausted() {
        return fail_closed();
    }
    let mut current = view.clone();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    loop {
        let normalized = normalize_structure_view(&current, budget);
        if !normalized.complete || budget.is_exhausted() {
            return fail_closed();
        }
        current = normalized.view;
        if !budget.charge(current.text.len(), 1) {
            return fail_closed();
        }
        let mut direct = scan_embedded_urls_in_view(&current, depth, budget);
        spans.append(&mut direct);
        if budget.is_exhausted() {
            return fail_closed();
        }
        let leading = current.text.len().saturating_sub(current.text.trim_start().len());
        let starts_with_url = find_embedded_url_start_for_view(&current, 0)
            .is_some_and(|(start, _)| start == leading);
        if !starts_with_url {
            let (mut syntax, _) =
                clean_value_syntax_view(&current, mode, depth + 1, false, budget);
            spans.append(&mut syntax);
        }
        if budget.is_exhausted() {
            return fail_closed();
        }
        let Some(child) = view_percent_child(&current) else {
            return spans;
        };
        current = child;
    }
}

fn clean_params_view(
    view: &LayerView,
    mode: ParamDropMode,
    depth: usize,
    allow_percent_descend: bool,
    budget: &mut ScanBudget,
) -> (Vec<(usize, usize)>, bool) {
    if depth > MAX_SCAN_DEPTH || view.text.is_empty() {
        return (Vec::new(), false);
    }
    if budget.is_exhausted() {
        return (Vec::new(), true);
    }
    let text = &view.text;
    let bytes = text.as_bytes();
    let mut tokens: Vec<(usize, usize, Option<usize>)> = Vec::new();
    let mut token_start = 0usize;
    let mut pending_sep: Option<usize> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if mode != ParamDropMode::None
            && i > token_start
            && matches!(b, b'x' | b'X')
            && !matches!(bytes.get(i.wrapping_sub(1)), Some(b'?' | b'#'))
            && text[token_start..i]
                .chars()
                .any(|c| matches!(c, '.' | '!' | ')' | ',' | '。' | '！' | '）' | '，'))
            && tail_starts_xsec_param(&text[i..])
        {
            tokens.push((token_start, i, pending_sep));
            pending_sep = None;
            token_start = i;
        }
        if b == b'&' || b == b';' {
            if i > token_start {
                tokens.push((token_start, i, pending_sep));
            }
            pending_sep = Some(i);
            token_start = i + 1;
            i += 1;
            continue;
        }
        if (b == b':' || b == b',') && tail_starts_xsec_param(&text[i + 1..]) {
            if i > token_start {
                tokens.push((token_start, i, pending_sep));
            }
            pending_sep = None;
            token_start = i + 1;
            i += 1;
            continue;
        }
        if matches!(b, b' ' | b'\t') {
            let mut j = i + 1;
            while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
                j += 1;
            }
            if j < bytes.len() && tail_starts_xsec_param(&text[j..]) {
                if i > token_start {
                    tokens.push((token_start, i, pending_sep));
                }
                pending_sep = None;
                token_start = j;
                i = j;
                continue;
            }
        }
        if b >= 0x80 {
            let ch = text[i..].chars().next().unwrap();
            if is_fullwidth_url_punct(ch) || (ch == '：' && tail_starts_xsec_param(&text[i + ch.len_utf8()..])) {
                if i > token_start {
                    tokens.push((token_start, i, pending_sep));
                }
                pending_sep = None;
                token_start = i + ch.len_utf8();
                i = token_start;
                continue;
            }
            i += ch.len_utf8();
            continue;
        }
        i += 1;
    }
    if token_start < bytes.len() {
        tokens.push((token_start, bytes.len(), pending_sep));
    }
    if tokens.is_empty() {
        return (Vec::new(), false);
    }
    let mut dropped_flags = vec![false; tokens.len()];
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut any_kept = false;
    let mut query_has_xhs: Option<bool> = None;
    for (idx, &(ts, te, _sep)) in tokens.iter().enumerate() {
        if budget.is_exhausted() {
            return (Vec::new(), true);
        }
        let token_text = &text[ts..te];
        let token_view = view_slice(view, ts, te);
        let eq_rel = token_text.find('=');
        let key_has_percent = match eq_rel {
            Some(eq_pos) => token_text[..eq_pos].contains('%'),
            None => token_text.contains('%'),
        };
        let defer_percent_token = !allow_percent_descend
            && token_text.contains('%')
            && view_percent_child(&token_view).is_some();
        let (key_decoded, has_eq) = if let Some(eq_pos) = eq_rel {
            let key_view = view_slice(view, ts, ts + eq_pos);
            let key = if !allow_percent_descend && key_has_percent {
                key_view.text
            } else {
                match decode_key_for_match_budgeted(&key_view.text, budget) {
                    Some(value) => value,
                    None if !allow_percent_descend => key_view.text,
                    None => return (Vec::new(), true),
                }
            };
            (key, true)
        } else {
            let full = if !allow_percent_descend && key_has_percent {
                token_text.to_string()
            } else {
                match decode_key_for_match_budgeted(token_text, budget) {
                    Some(value) => value,
                    None if !allow_percent_descend => token_text.to_string(),
                    None => return (Vec::new(), true),
                }
            };
            match full.split_once('=') {
                Some((key, _)) => (key.to_string(), true),
                None => (full, false),
            }
        };
        let is_xsec = is_sensitive_xsec_param(&key_decoded);
        let should_drop = mode != ParamDropMode::None
            && should_drop_param_key(&key_decoded, mode)
            && !(is_xsec && !has_eq);
        if should_drop {
            dropped_flags[idx] = true;
            continue;
        }
        if mode != ParamDropMode::None
            && has_eq
            && let Some((_, key_tail)) = key_decoded.rsplit_once('/')
            && should_drop_param_key(key_tail, mode)
        {
            let key_end_rel = eq_rel.unwrap_or(token_text.len()).min(token_text.len());
            if let Some(slash_rel) = token_text[..key_end_rel].rfind('/') {
                if let Some(rs) = view_raw_span(view, ts + slash_rel + 1, te) {
                    spans.push(rs);
                }
                any_kept = true;
                continue;
            }
        }
        any_kept = true;
        if defer_percent_token {
            continue;
        }
        let qmark = token_text.find('?');
        let hash = token_text.find('#');
        let syntax_before_eq = |pos: Option<usize>| {
            pos.is_some_and(|p| eq_rel.is_none_or(|eq| p < eq))
        };
        let starts_with_url = find_embedded_url_start_for_view(&token_view, 0)
            .is_some_and(|(start, _)| start == 0);
        if starts_with_url {
            let mut found = clean_small_value_view(
                &token_view,
                effective_nested_mode(mode),
                depth + 1,
                budget,
            );
            spans.append(&mut found);
        } else if syntax_before_eq(qmark) || syntax_before_eq(hash) {
            let (mut found, _) = clean_value_syntax_view(
                &token_view,
                effective_nested_mode(mode),
                depth + 1,
                allow_percent_descend,
                budget,
            );
            spans.append(&mut found);
        } else if let Some(eq_pos) = eq_rel {
            let value_view = view_slice(view, ts + eq_pos + 1, te);
            let mut found = clean_small_value_view(
                &value_view,
                effective_nested_mode(mode),
                depth + 1,
                budget,
            );
            spans.append(&mut found);
        } else if allow_percent_descend
            && token_text.contains('%')
            && let Some(child) = view_percent_child(&token_view)
        {
            let child_norm = normalize_structure_view(&child, budget);
            if !child_norm.complete || budget.is_exhausted() {
                return (Vec::new(), true);
            }
            let xhs_context = mode == ParamDropMode::None
                && *query_has_xhs
                    .get_or_insert_with(|| text_mentions_xhs_url_budgeted(&view.text, budget));
            let nested_mode = encoded_syntax_nested_mode(mode, xhs_context);
            let mut found = clean_small_value_view(
                &child_norm.view,
                nested_mode,
                depth + 1,
                budget,
            );
            spans.append(&mut found);
        }
        if budget.is_exhausted() {
            return (Vec::new(), true);
        }
    }
    if budget.is_exhausted() {
        return (Vec::new(), true);
    }
    if !any_kept {
        return (spans, true);
    }
    let mut idx = 0usize;
    while idx < tokens.len() {
        if !dropped_flags[idx] {
            idx += 1;
            continue;
        }
        let run_start = idx;
        while idx < tokens.len() && dropped_flags[idx] {
            idx += 1;
        }
        let run_end = idx;
        if run_start == 0 {
            if run_end < tokens.len() {
                let view_start = tokens[run_start].0;
                let view_end = tokens[run_end].0;
                if let Some(rs) = view_raw_span(view, view_start, view_end) {
                    spans.push(rs);
                }
            }
        } else {
            let first = tokens[run_start];
            let last = tokens[run_end - 1];
            let view_start = first.2.unwrap_or(first.0);
            let view_end = last.1;
            if let Some(rs) = view_raw_span(view, view_start, view_end) {
                spans.push(rs);
            }
        }
    }
    (spans, false)
}

fn clean_fragment_at_layer(
    view: &LayerView,
    mode: ParamDropMode,
    depth: usize,
    budget: &mut ScanBudget,
) -> (Vec<(usize, usize)>, bool) {
    if depth > MAX_SCAN_DEPTH || view.text.is_empty() {
        return (Vec::new(), true);
    }
    if budget.is_exhausted() {
        return (Vec::new(), true);
    }
    if let Some(qpos) = view.text.find('?') {
        let head = view_slice(view, 0, qpos);
        let query = view_slice(view, qpos + 1, view.text.len());
        let (mut spans, head_all) = clean_params_view(&head, mode, depth + 1, false, budget);
        let (mut query_spans, query_all) =
            clean_params_view(&query, mode, depth + 1, false, budget);
        spans.append(&mut query_spans);
        if head_all
            && !head.text.is_empty()
            && let Some(rs) = view_raw_span(view, 0, qpos)
        {
            spans.push(rs);
        }
        if query_all
            && !query.text.is_empty()
            && let Some(rs) = view_raw_span(view, qpos, view.text.len())
        {
            spans.push(rs);
        }
        let head_removed = head.text.is_empty() || head_all;
        let query_removed = query.text.is_empty() || query_all;
        (spans, head_removed && query_removed)
    } else {
        clean_params_view(view, mode, depth + 1, false, budget)
    }
}

fn clean_fragment_value_view(
    view: &LayerView,
    mode: ParamDropMode,
    depth: usize,
    budget: &mut ScanBudget,
) -> (Vec<(usize, usize)>, bool) {
    if depth > MAX_SCAN_DEPTH || view.text.is_empty() {
        return (Vec::new(), true);
    }
    let fail_closed = || {
        let spans = view_raw_span(view, 0, view.text.len())
            .into_iter()
            .collect();
        (spans, true)
    };
    if budget.is_exhausted() {
        return fail_closed();
    }
    let normalized = normalize_structure_view(view, budget);
    if !normalized.complete || budget.is_exhausted() {
        return fail_closed();
    }
    let (mut spans, all_removed) =
        clean_fragment_at_layer(&normalized.view, mode, depth, budget);
    let mut current = normalized.view;
    loop {
        if budget.is_exhausted() {
            return fail_closed();
        }
        let Some(child) = view_percent_child(&current) else {
            return (spans, all_removed);
        };
        let child_norm = normalize_structure_view(&child, budget);
        if !child_norm.complete || budget.is_exhausted() {
            return fail_closed();
        }
        current = child_norm.view;
        if !budget.charge(current.text.len(), 1) {
            return fail_closed();
        }
        let (mut nested, nested_all) = clean_fragment_at_layer(
            &current,
            effective_nested_mode(mode),
            depth,
            budget,
        );
        spans.append(&mut nested);
        if nested_all {
            return (spans, true);
        }
    }
}

fn clean_value_syntax_view(
    view: &LayerView,
    mode: ParamDropMode,
    depth: usize,
    allow_percent_descend: bool,
    budget: &mut ScanBudget,
) -> (Vec<(usize, usize)>, bool) {
    if depth > MAX_SCAN_DEPTH || view.text.is_empty() {
        return (Vec::new(), true);
    }
    if budget.is_exhausted() {
        return (Vec::new(), true);
    }
    let text = &view.text;
    let hash_pos = text.find('#');
    let before_frag_end = hash_pos.unwrap_or(text.len());
    let query_pos = text[..before_frag_end].find('?');
    let head_end = query_pos.unwrap_or(before_frag_end);
    let head = view_slice(view, 0, head_end);
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let (mut head_spans, head_all) =
        clean_params_view(&head, mode, depth + 1, allow_percent_descend, budget);
    spans.append(&mut head_spans);
    if head_all
        && !head.text.is_empty()
        && let Some(rs) = view_raw_span(view, 0, head_end)
    {
        spans.push(rs);
    }
    let mut query_removed = true;
    if let Some(qpos) = query_pos {
        let query = view_slice(view, qpos + 1, before_frag_end);
        let (mut query_spans, query_all) =
            clean_params_view(&query, mode, depth + 1, allow_percent_descend, budget);
        spans.append(&mut query_spans);
        if query_all
            && !query.text.is_empty()
            && let Some(rs) = view_raw_span(view, qpos, before_frag_end)
        {
            spans.push(rs);
        }
        query_removed = query.text.is_empty() || query_all;
    }
    let head_removed = head.text.is_empty() || head_all;
    let before_frag_removed = head_removed && query_removed;
    let mut fragment_removed = true;
    if let Some(fpos) = hash_pos {
        let fragment = view_slice(view, fpos + 1, text.len());
        if fragment.text.is_empty() {
            fragment_removed = true;
        } else {
            let (mut frag_spans, frag_all) =
                clean_fragment_value_view(&fragment, mode, depth + 1, budget);
            spans.append(&mut frag_spans);
            if frag_all
                && let Some(rs) = view_raw_span(view, fpos, text.len())
            {
                spans.push(rs);
            }
            fragment_removed = frag_all;
        }
    }
    (spans, before_frag_removed && (hash_pos.is_none() || fragment_removed))
}

fn find_structural_delimiter(
    view: &LayerView,
    start: usize,
    end: usize,
    delims: &[char],
) -> Option<usize> {
    let end = end.min(view.text.len()).max(start);
    for (rel, ch) in view.text[start..end].char_indices() {
        let idx = start + rel;
        if delims.contains(&ch) {
            if ch == '/' && view.map.get(idx).is_some_and(|span| span.synthetic_slash) {
                continue;
            }
            return Some(idx);
        }
    }
    None
}

fn view_text_without_synthetic_slash(view: &LayerView, start: usize, end: usize) -> String {
    let end = end.min(view.text.len()).max(start);
    let mut out = String::with_capacity(end - start);
    for (rel, ch) in view.text[start..end].char_indices() {
        let idx = start + rel;
        if ch == '/' && view.map.get(idx).is_some_and(|span| span.synthetic_slash) {
            continue;
        }
        out.push(ch);
    }
    out
}

fn text_has_embedded_url_marker(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("http://")
        || lower.contains("https://")
        || lower.contains("http:/")
        || lower.contains("https:/")
        || lower.contains("www.")
        || lower.contains("//")
}

fn parse_url_view(
    view: &LayerView,
    depth: usize,
    allow_bare: bool,
    budget: &mut ScanBudget,
) -> Option<Vec<(usize, usize)>> {
    if depth > MAX_SCAN_DEPTH || view.text.is_empty() || budget.is_exhausted() {
        return None;
    }
    let text = &view.text;
    let lower = text.to_ascii_lowercase();
    let (mut rest_start, is_bare, is_single) = if lower.starts_with("https://") {
        (8usize, false, false)
    } else if lower.starts_with("http://") {
        (7usize, false, false)
    } else if lower.starts_with("https:/") {
        (7usize, false, false)
    } else if lower.starts_with("http:/") {
        (6usize, false, false)
    } else if lower.starts_with("//") {
        (2usize, false, false)
    } else if text.starts_with('/') {
        (1usize, false, true)
    } else if let Some(pos) = lower.find("://") {
        if pos > 0 && valid_structural_scheme(&lower[..pos]) {
            (pos + 3, false, false)
        } else if allow_bare {
            (0usize, true, false)
        } else {
            return None;
        }
    } else if let Some(pos) = lower.find(":/") {
        if pos > 0 && valid_structural_scheme(&lower[..pos]) {
            (pos + 2, false, false)
        } else if allow_bare {
            (0usize, true, false)
        } else {
            return None;
        }
    } else if allow_bare {
        (0usize, true, false)
    } else {
        return None;
    };
    while text.as_bytes().get(rest_start) == Some(&b'/') {
        rest_start += 1;
    }
    let after_start = rest_start;
    let authority_end = find_structural_delimiter(
        view,
        after_start,
        text.len(),
        &['/', '?', '#', (92 as char)],
    )
    .unwrap_or(text.len());
    if authority_end <= after_start {
        return None;
    }
    let authority = view_text_without_synthetic_slash(view, after_start, authority_end);
    if is_bare && authority.contains('%') {
        return None;
    }
    let host_class = classify_host_budgeted(extract_host_raw(&authority), budget);
    if budget.is_exhausted() {
        return None;
    }
    if (is_bare || is_single) && host_class != HostClass::Xhs {
        return None;
    }
    let frag_pos = text[authority_end..].find('#').map(|rel| authority_end + rel);
    let before_frag_end = frag_pos.unwrap_or(text.len());
    let query_pos = text[authority_end..before_frag_end]
        .find('?')
        .map(|rel| authority_end + rel);
    let path_end = query_pos.unwrap_or(before_frag_end);
    let path_view = view_slice(view, authority_end, path_end);
    let is_xhs = host_class == HostClass::Xhs;
    let path_mentions = !path_view.text.is_empty()
        && (text_mentions_xhs_url_budgeted(&path_view.text, budget)
            || text_has_embedded_url_marker(&path_view.text));
    if budget.is_exhausted() {
        return None;
    }
    let query_mentions = query_pos.is_some_and(|qpos| {
        text_has_embedded_url_marker(&view.text[qpos + 1..before_frag_end])
    });
    let path_mode = if is_xhs {
        if path_mentions {
            ParamDropMode::Sensitive
        } else {
            ParamDropMode::Tracking
        }
    } else if host_class == HostClass::Uncertain {
        ParamDropMode::Sensitive
    } else {
        ParamDropMode::None
    };
    let query_mode = if is_xhs {
        if path_mentions || query_mentions {
            ParamDropMode::Sensitive
        } else {
            ParamDropMode::Tracking
        }
    } else if host_class == HostClass::Uncertain {
        ParamDropMode::Sensitive
    } else if path_mentions {
        ParamDropMode::Sensitive
    } else {
        ParamDropMode::None
    };
    let mut spans: Vec<(usize, usize)> = Vec::new();
    if !path_view.text.is_empty() {
        let mut path_spans = clean_small_value_view(&path_view, path_mode, depth + 1, budget);
        spans.append(&mut path_spans);
    }
    if let Some(qpos) = query_pos {
        let query_view = view_slice(view, qpos + 1, before_frag_end);
        if !query_view.text.is_empty() {
            let (mut query_spans, query_all) =
                clean_params_view(&query_view, query_mode, depth + 1, true, budget);
            spans.append(&mut query_spans);
            if query_all
                && let Some(rs) = view_raw_span(view, qpos, before_frag_end)
            {
                spans.push(rs);
            }
        }
    }
    if let Some(fpos) = frag_pos {
        let fragment_view = view_slice(view, fpos + 1, text.len());
        if !fragment_view.text.is_empty() {
            let (mut frag_spans, frag_all) =
                clean_fragment_value_view(&fragment_view, query_mode, depth + 1, budget);
            spans.append(&mut frag_spans);
            if frag_all
                && let Some(rs) = view_raw_span(view, fpos, text.len())
            {
                spans.push(rs);
            }
        }
    }
    if budget.is_exhausted() {
        return None;
    }
    Some(spans)
}

fn clean_view_candidate(
    view: &LayerView,
    depth: usize,
    allow_bare: bool,
    budget: &mut ScanBudget,
) -> Option<Vec<(usize, usize)>> {
    if depth > MAX_SCAN_DEPTH || view.text.is_empty() {
        return None;
    }
    let fail_closed = || {
        view_raw_span(view, 0, view.text.len())
            .into_iter()
            .collect::<Vec<_>>()
    };
    if budget.is_exhausted() {
        return Some(fail_closed());
    }
    let mut current = view.clone();
    loop {
        let normalized = normalize_structure_view(&current, budget);
        if !normalized.complete || budget.is_exhausted() {
            return Some(fail_closed());
        }
        current = normalized.view;
        if !budget.charge(current.text.len(), 1) {
            return Some(fail_closed());
        }
        if let Some(spans) = parse_url_view(&current, depth, allow_bare, budget) {
            if budget.is_exhausted() {
                return Some(fail_closed());
            }
            return Some(spans);
        }
        if budget.is_exhausted() {
            return Some(fail_closed());
        }
        let Some(child) = view_percent_child(&current) else {
            return None;
        };
        current = child;
    }
}

fn clean_top_encoded_candidate(
    candidate: &str,
    depth: usize,
    budget: &mut ScanBudget,
) -> Option<String> {
    if budget.is_exhausted() {
        return Some(String::new());
    }
    let mut segments: Vec<(usize, usize)> = Vec::new();
    let bytes = candidate.as_bytes();
    let mut seg_start = 0usize;
    let mut i = 0usize;
    let mut has_sep = false;
    while i < bytes.len() {
        if bytes[i] == b'&'
            && let Some((ch, len)) = html_entity_at(candidate, i)
        {
            let is_sep = ch == ';'
                || (ch == '&' && bytes.get(i + len) != Some(&b'#'));
            if is_sep {
                has_sep = true;
                if i > seg_start {
                    segments.push((seg_start, i));
                }
                i += len;
                seg_start = i;
                continue;
            }
            i += len;
            continue;
        }
        if bytes[i] == b'&' || bytes[i] == b';' {
            has_sep = true;
            if i > seg_start {
                segments.push((seg_start, i));
            }
            seg_start = i + 1;
        }
        i += 1;
    }
    if seg_start < candidate.len() {
        segments.push((seg_start, candidate.len()));
    }
    if !has_sep {
        return clean_candidate_with_layers(candidate, depth, budget);
    }
    let mut out = String::with_capacity(candidate.len());
    let mut changed = false;
    let mut cursor = 0usize;
    for (start, end) in segments {
        if budget.is_exhausted() {
            return Some(String::new());
        }
        if start > cursor {
            out.push_str(&candidate[cursor..start]);
        }
        let segment = &candidate[start..end];
        let cleaned = clean_candidate_with_layers(segment, depth, budget).or_else(|| {
            let root = normalize_structure_view(&root_view(segment), budget);
            if !root.complete || budget.is_exhausted() {
                return Some(String::new());
            }
            let spans = clean_small_value_view(&root.view, ParamDropMode::None, depth + 1, budget);
            if budget.is_exhausted() {
                return Some(String::new());
            }
            if spans.is_empty() {
                None
            } else {
                let next = apply_raw_spans(segment, spans);
                if next != segment { Some(next) } else { None }
            }
        });
        if let Some(next) = cleaned {
            changed = true;
            out.push_str(&next);
        } else {
            out.push_str(segment);
        }
        cursor = end;
    }
    if cursor < candidate.len() {
        out.push_str(&candidate[cursor..]);
    }
    if budget.is_exhausted() {
        return Some(String::new());
    }
    if changed && out != candidate { Some(out) } else { None }
}

fn clean_candidate_with_layers(
    candidate_raw: &str,
    depth: usize,
    budget: &mut ScanBudget,
) -> Option<String> {
    if candidate_raw.trim().is_empty() || depth > MAX_SCAN_DEPTH || budget.is_exhausted() {
        return if candidate_raw.trim().is_empty() || depth > MAX_SCAN_DEPTH {
            None
        } else {
            Some(String::new())
        };
    }
    if candidate_raw.len() >= 4096
        && is_fully_percent_encoded_ascii(candidate_raw)
        && let Some(out) = clean_fully_percent_encoded_candidate(candidate_raw, depth, budget)
    {
        return Some(out);
    }
    let normalized = normalize_structure_view(&root_view(candidate_raw), budget);
    if !normalized.complete || budget.is_exhausted() {
        return Some(String::new());
    }
    let spans = clean_view_candidate(&normalized.view, depth + 1, true, budget)?;
    if budget.is_exhausted() {
        return Some(String::new());
    }
    if spans.is_empty() {
        return None;
    }
    let out = apply_raw_spans(candidate_raw, spans);
    if out != candidate_raw { Some(out) } else { None }
}

fn find_next_http(lower: &str, from: usize) -> Option<usize> {
    let mut pos = from;
    while pos < lower.len() {
        let rel = lower[pos..].find("http")?;
        let index = pos + rel;
        let prev_ok = index == 0 || !lower.as_bytes()[index - 1].is_ascii_alphanumeric();
        let mut scheme_end = index + 4;
        if lower.as_bytes().get(scheme_end) == Some(&b's') {
            scheme_end += 1;
        }
        let next_ok = lower
            .as_bytes()
            .get(scheme_end)
            .map(|byte| !byte.is_ascii_alphanumeric())
            .unwrap_or(true);
        if prev_ok && next_ok {
            return Some(index);
        }
        pos = index + 1;
    }
    None
}

fn scheme_word_end(raw: &str, start: usize) -> usize {
    let mut end = start + 4;
    if raw.as_bytes().get(end) == Some(&b's') {
        end += 1;
    }
    end.min(raw.len())
}

fn scrub_share_token_urls_in_text_depth(
    raw: &str,
    depth: usize,
    budget: &mut ScanBudget,
) -> String {
    if raw.is_empty() || depth > MAX_SCAN_DEPTH {
        return raw.to_string();
    }
    let lower = raw.to_ascii_lowercase();
    let mut out = String::with_capacity(raw.len());
    let mut cursor = 0usize;
    while cursor < raw.len() {
        let rest_lower = &lower[cursor..];
        let next_slashes = rest_lower.find("//").map(|rel| cursor + rel);
        let next_http = find_next_http(&lower, cursor);
        let next = match (next_http, next_slashes) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let Some(next) = next else {
            break;
        };
        if next_http == Some(next) {
            let start = next;
            let scheme_end = scheme_word_end(raw, start);
            let after = &lower[scheme_end.min(lower.len())..];
            let plausible_scheme = after.starts_with(':')
                || after.starts_with("&colon;")
                || after.starts_with("&#58")
                || after.starts_with("&#x3a")
                || after.starts_with('%')
                || after.starts_with('％')
                || after.starts_with('﹪')
                || after.starts_with('：')
                || after.starts_with('﹕');
            if !plausible_scheme {
                out.push_str(&raw[cursor..scheme_end]);
                cursor = scheme_end;
                continue;
            }
            let quote = quote_terminator_before(raw, start);
            let (suffix_start, raw_end) = scan_url_end(raw, start, quote, budget);
            let candidate = &raw[start..suffix_start];
            let suffix = &raw[suffix_start..raw_end];
            if let Some(cleaned) = clean_candidate_with_layers(candidate, depth + 1, budget) {
                out.push_str(&raw[cursor..start]);
                out.push_str(&cleaned);
                out.push_str(suffix);
                cursor = raw_end;
                continue;
            }
            if candidate_parses_as_url(candidate) {
                out.push_str(&raw[cursor..raw_end]);
                cursor = raw_end;
                continue;
            }
            out.push_str(&raw[cursor..scheme_end]);
            cursor = scheme_end;
            continue;
        }
        let slash_pos = next;
        let Some(start) = candidate_start_before_slashes(raw, slash_pos) else {
            let advance = (slash_pos + 1).min(raw.len());
            out.push_str(&raw[cursor..advance]);
            cursor = advance;
            continue;
        };
        let quote = quote_terminator_before(raw, start);
        let (suffix_start, raw_end) = scan_url_end(raw, start, quote, budget);
        let candidate = &raw[start..suffix_start];
        let suffix = &raw[suffix_start..raw_end];
        if let Some(cleaned) = clean_candidate_with_layers(candidate, depth + 1, budget) {
            out.push_str(&raw[cursor..start]);
            out.push_str(&cleaned);
            out.push_str(suffix);
            cursor = raw_end;
            continue;
        }
        if candidate_parses_as_url(candidate) {
            out.push_str(&raw[cursor..raw_end]);
            cursor = raw_end;
            continue;
        }
        let advance = (slash_pos + 1).min(raw.len());
        out.push_str(&raw[cursor..advance]);
        cursor = advance;
    }
    if cursor < raw.len() {
        out.push_str(&raw[cursor..]);
    }
    out
}

fn fallback_region_looks_xhs(region: &str) -> bool {
    if region.to_ascii_lowercase().contains("xiaohongshu") {
        return true;
    }
    let tail: String = {
        let mut chars: Vec<char> = region.chars().rev().take(2048).collect();
        chars.reverse();
        chars.into_iter().collect()
    };
    if tail.is_empty() {
        return false;
    }
    let mut small = ScanBudget::new(tail.len().max(64));
    decode_match_fixpoint_budgeted(&tail, &mut small)
        .is_some_and(|value| value.to_ascii_lowercase().contains("xiaohongshu"))
}

fn fallback_decode_key(raw_key: &str) -> String {
    let trimmed = raw_key.trim();
    if trimmed.len() > 512 {
        return trimmed.to_string();
    }
    let mut small = ScanBudget::new((trimmed.len().saturating_mul(4)).max(64));
    decode_key_for_match_budgeted(trimmed, &mut small)
        .unwrap_or_else(|| trimmed.to_string())
}

fn fallback_token_should_drop(token: &str) -> bool {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return false;
    }
    let mut eq_idx: Option<usize> = None;
    for marker in ["=", "＝", "%3D", "%3d"] {
        if let Some(pos) = trimmed.find(marker)
            && eq_idx.is_none_or(|best| pos < best)
        {
            eq_idx = Some(pos);
        }
    }
    let (raw_key, has_eq) = match eq_idx {
        Some(eq) => (&trimmed[..eq], true),
        None => (trimmed, false),
    };
    if raw_key.len() > 512 {
        let nested = raw_key.matches("%25").count() >= 8;
        let percent_heavy = raw_key.bytes().filter(|b| *b == b'%').count() > raw_key.len() / 2;
        return has_eq && (nested || percent_heavy);
    }
    let key = fallback_decode_key(raw_key);
    is_sensitive_xsec_param(&key) || should_drop_param_key(&key, ParamDropMode::Tracking)
}

fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let hay = haystack.as_bytes();
    let nd = needle.as_bytes();
    if nd.is_empty() {
        return true;
    }
    if hay.len() < nd.len() {
        return false;
    }
    hay.windows(nd.len()).any(|w| w.eq_ignore_ascii_case(nd))
}

fn fallback_normalize_chunk(
    chunk: &LayerView,
    max_iters: usize,
    budget: &mut ScanBudget,
) -> (LayerView, bool) {
    let mut current = chunk.clone();
    for _ in 0..max_iters {
        let before = current.text.clone();
        if current.text.contains('\\') || has_control_css_escape(&current.text) {
            let (text, local) = decode_escapes_with_map(&current.text);
            if text != current.text {
                let map = compose_local_map(&local, &current.map);
                current = LayerView { text, map };
            }
        }
        if !current.text.is_ascii() {
            current = view_nfkc(&current);
        }
        if current.text.contains('&')
            && let Some(view) = view_entity_once(&current)
        {
            current = view;
        }
        if current.text.contains('%')
            && let Some(child) = view_percent_child(&current)
        {
            current = child;
        }
        if !budget.charge(current.text.len().saturating_add(before.len()), 1) {
            return (current, false);
        }
        if current.text == before {
            return (current, true);
        }
    }
    (current, false)
}

fn fallback_normalize_view(
    raw: &str,
    budget: &mut ScanBudget,
) -> (LayerView, Vec<(usize, usize)>) {
    let mut base = root_view(raw);
    if base.text.contains('\\') || has_control_css_escape(&base.text) {
        let (text, local) = decode_escapes_with_map(&base.text);
        if text != base.text {
            let map = compose_local_map(&local, &base.map);
            base = LayerView { text, map };
        }
    }
    let mut out_text = String::with_capacity(base.text.len());
    let mut out_map: Vec<ByteSpanRef> = Vec::with_capacity(base.map.len());
    let mut incomplete_spans: Vec<(usize, usize)> = Vec::new();
    let mut pos = 0usize;
    while pos < base.text.len() {
        let ch = base.text[pos..].chars().next().unwrap();
        let clen = ch.len_utf8();
        if ch.is_whitespace() {
            let end = pos + clen;
            out_text.push_str(&base.text[pos..end]);
            out_map.extend_from_slice(&base.map[pos..end]);
            pos = end;
            continue;
        }
        let start = pos;
        while pos < base.text.len() {
            let c = base.text[pos..].chars().next().unwrap();
            if c.is_whitespace() {
                break;
            }
            pos += c.len_utf8();
        }
        let chunk = view_slice(&base, start, pos);
        let max_iters = if chunk.text.len() > 32768 { 12 } else { 128 };
        let (norm, complete) = fallback_normalize_chunk(&chunk, max_iters, budget);
        if !complete {
            if let Some(span) = view_raw_span(&chunk, 0, chunk.text.len()) {
                incomplete_spans.push(span);
            }
        }
        out_text.push_str(&norm.text);
        out_map.extend_from_slice(&norm.map);
    }
    (LayerView { text: out_text, map: out_map }, incomplete_spans)
}

fn fallback_is_token_delim(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '?' | '&' | ';' | '#' | '<' | '>' | '`' | '|' | '"' | '\'' | '(' | ')'
                | '[' | ']' | '{' | '}' | ',' | '!' | '、' | '，' | '。' | '．' | '！'
                | '？' | '：' | '）' | '】' | '》' | '；' | '＆' | '＝'
        )
}

fn fallback_scheme_at(text: &str, i: usize) -> bool {
    let bytes = text.as_bytes();
    if i >= bytes.len() {
        return false;
    }
    if i > 0 && bytes[i - 1].is_ascii_alphanumeric() {
        return false;
    }
    let rest = &bytes[i..];
    if rest.starts_with(b"//") {
        return true;
    }
    if rest.len() >= 8 && rest[..8].eq_ignore_ascii_case(b"https://") {
        return true;
    }
    if rest.len() >= 7 && rest[..7].eq_ignore_ascii_case(b"http://") {
        return true;
    }
    false
}

fn fallback_raw_span_is_ascii(raw: &str, map: &[ByteSpanRef], idx: usize) -> bool {
    map.get(idx)
        .and_then(|span| raw.get(span.start..span.end))
        .is_some_and(|value| value.is_ascii())
}

fn fallback_raw_span_has_sentence_dot(raw: &str, map: &[ByteSpanRef], idx: usize) -> bool {
    map.get(idx)
        .and_then(|span| raw.get(span.start..span.end))
        .is_some_and(|value| {
            value
                .chars()
                .any(|c| matches!(c, '。' | '．' | '｡' | '！' | '!' | '，' | '；' | '？' | '、'))
        })
}

struct FallbackToken {
    start: usize,
    end: usize,
    group: usize,
    drop: bool,
    sep: Option<(usize, usize)>,
}

fn fallback_dot_in_authority(text: &str, context_start: usize, i: usize) -> bool {
    let start = context_start.min(i).min(text.len());
    let slice = &text[start..i.min(text.len())];
    let after_scheme = slice.find("://").map(|pos| pos + 3).unwrap_or(0);
    !slice[after_scheme..].contains('/')
}

fn fallback_suffix_sensitive_before_boundary(text: &str, from: usize) -> bool {
    let bytes = text.as_bytes();
    let start = from.min(bytes.len());
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            if matches!(b, b'\n' | b'\r') {
                break;
            }
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len()
                && (fallback_scheme_at(text, j)
                    || detect_url_start(text, j) != UrlStartKind::None)
            {
                break;
            }
            i += 1;
            continue;
        }
        if matches!(b, b'<' | b'>' | b'`' | b'|' | b'"' | b'\'') {
            break;
        }
        if b >= 0x80 {
            let ch = text[i..].chars().next().unwrap();
            i += ch.len_utf8();
        } else {
            i += 1;
        }
    }
    let segment = &text[start..i];
    contains_ignore_ascii_case(segment, "xsec_token")
        || contains_ignore_ascii_case(segment, "xsec_source")
}

fn percent_decode_collapsed(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let mut j = i + 1;
            let mut folded = false;
            while j + 1 < bytes.len() && bytes[j] == b'2' && bytes[j + 1] == b'5' {
                j += 2;
                folded = true;
            }
            if j + 1 < bytes.len()
                && let (Some(high), Some(low)) = (hex_nibble(bytes[j]), hex_nibble(bytes[j + 1]))
            {
                out.push((high << 4) | low);
                i = j + 2;
                continue;
            }
            if folded {
                out.push(b'%');
                i = j;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn decode_entities_collapsed(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut changed = false;
    while i < input.len() {
        if input.as_bytes()[i] == b'&' {
            let mut j = i + 1;
            let mut folded = false;
            while input[j..].starts_with("amp;") {
                j += 4;
                folded = true;
            }
            if folded {
                let tail_end = input.len().min(j.saturating_add(64));
                let tail = &input[j..tail_end];
                let mut synthetic = String::with_capacity(1 + tail.len());
                synthetic.push('&');
                synthetic.push_str(tail);
                if let Some((ch, consumed)) = html_entity_at(&synthetic, 0) {
                    out.push(ch);
                    i = j + (consumed - 1);
                    changed = true;
                    continue;
                }
                out.push('&');
                i = j;
                changed = true;
                continue;
            }
            if let Some((ch, consumed)) = html_entity_at(input, i) {
                out.push(ch);
                i += consumed;
                changed = true;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    if changed { out } else { input.to_string() }
}

fn fallback_decoded_residual_sensitive(text: &str) -> bool {
    let has_key = contains_ignore_ascii_case(text, "xsec_token")
        || contains_ignore_ascii_case(text, "xsec_source");
    if !has_key {
        return false;
    }
    if contains_ignore_ascii_case(text, "xiaohongshu") {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    if lower.contains("http://") || lower.contains("https://") || lower.contains("//") {
        return false;
    }
    true
}

fn fallback_residual_looks_sensitive(residual: &str) -> bool {
    let mut current = residual.to_string();
    let mut budget = ScanBudget::new(residual.len().max(64));
    let bslash = 92u8 as char;
    let mut complete = false;
    for _ in 0..4096 {
        let before = current.clone();
        if current.contains(bslash) || has_control_css_escape(&current) {
            let (text, _) = decode_escapes_with_map(&current);
            if text != current {
                current = text;
            }
        }
        if !current.is_ascii() {
            current = map_host_unicode(&current);
        }
        if current.contains('&') {
            current = decode_entities_collapsed(&current);
        }
        if current.contains('%') {
            let next = percent_decode_collapsed(&current);
            if next != current {
                current = next;
            }
        }
        if !budget.charge(current.len().saturating_add(before.len()), 1) {
            break;
        }
        if current == before {
            complete = true;
            break;
        }
    }
    if fallback_decoded_residual_sensitive(&current) {
        return true;
    }
    if !complete
        && (current.contains('%')
            || current.contains('&')
            || current.contains(bslash)
            || !current.is_ascii())
    {
        return true;
    }
    false
}

fn raw_window_after_spans(
    raw: &str,
    start: usize,
    end: usize,
    spans: &[(usize, usize)],
) -> String {
    let Some(slice) = raw.get(start..end) else {
        return String::new();
    };
    let local: Vec<(usize, usize)> = spans
        .iter()
        .filter_map(|&(s, e)| {
            let a = s.max(start);
            let b = e.min(end);
            if a < b {
                Some((a - start, b - start))
            } else {
                None
            }
        })
        .collect();
    apply_raw_spans(slice, local)
}

fn scrub_sensitive_tokens_fallback(raw: &str) -> String {
    let mut local_budget = ScanBudget::new(raw.len());
    let (norm, incomplete_spans) = fallback_normalize_view(raw, &mut local_budget);
    let text = norm.text.as_str();
    if text.is_empty() {
        return raw.to_string();
    }
    let bytes = text.as_bytes();
    let mut tokens: Vec<FallbackToken> = Vec::new();
    let mut groups: Vec<Option<(usize, usize)>> = vec![None];
    let mut group = 0usize;
    let mut context_start = 0usize;
    let mut query_active = false;
    let mut pending_sep: Option<(usize, usize)> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let ch = text[i..].chars().next().unwrap();
        let clen = ch.len_utf8();
        let next = i + clen;
        if fallback_scheme_at(text, i) {
            context_start = i;
            query_active = false;
            pending_sep = None;
        }
        if fallback_raw_span_has_sentence_dot(raw, &norm.map, i)
            && !fallback_dot_in_authority(text, context_start, i)
        {
            let mut j = next;
            while j < bytes.len() {
                let c = text[j..].chars().next().unwrap();
                if !c.is_whitespace() {
                    break;
                }
                j += c.len_utf8();
            }
            let suffix_starts_url = j < bytes.len()
                && (fallback_scheme_at(text, j)
                    || detect_url_start(text, j) != UrlStartKind::None);
            let keep_context = !suffix_starts_url
                && fallback_suffix_sensitive_before_boundary(text, next);
            if suffix_starts_url || !keep_context {
                pending_sep = None;
                context_start = next;
                query_active = false;
                groups.push(None);
                group = groups.len() - 1;
                i = next;
                continue;
            }
            if ch == '.' {
                pending_sep = None;
                groups.push(None);
                group = groups.len() - 1;
                i = next;
                continue;
            }
        }
        if ch.is_whitespace() {
            let mut j = next;
            while j < bytes.len() {
                let c = text[j..].chars().next().unwrap();
                if !c.is_whitespace() {
                    break;
                }
                j += c.len_utf8();
            }
            let newline = ch == '\n' || ch == '\r';
            let lookahead_url = j < bytes.len()
                && (fallback_scheme_at(text, j)
                    || detect_url_start(text, j) != UrlStartKind::None);
            if newline || !query_active || lookahead_url {
                context_start = j;
                query_active = false;
                pending_sep = None;
            } else {
                pending_sep = None;
            }
            i = j;
            continue;
        }
        if matches!(ch, '<' | '>' | '`' | '|' | '"' | '\'') {
            context_start = next;
            query_active = false;
            pending_sep = None;
            groups.push(None);
            group = groups.len() - 1;
            i = next;
            continue;
        }
        if ch == '?' || ch == '#' {
            groups.push(Some((i, next)));
            group = groups.len() - 1;
            query_active = true;
            pending_sep = None;
            i = next;
            continue;
        }
        if ch == '&' || ch == ';' {
            if fallback_raw_span_is_ascii(raw, &norm.map, i) {
                pending_sep = Some((i, next));
            } else {
                pending_sep = None;
            }
            i = next;
            continue;
        }
        if ch == ':' && tail_starts_xsec_param(&text[next..]) {
            pending_sep = None;
            i = next;
            continue;
        }
        if fallback_is_token_delim(ch) {
            pending_sep = None;
            if !matches!(ch, ':' | '=') {
                groups.push(None);
                group = groups.len() - 1;
            }
            i = next;
            continue;
        }
        let mut j = next;
        while j < bytes.len() {
            let c = text[j..].chars().next().unwrap();
            if fallback_is_token_delim(c)
                || (c == '.'
                    && fallback_raw_span_has_sentence_dot(raw, &norm.map, j)
                    && !fallback_dot_in_authority(text, context_start, j))
                || (c == ':' && tail_starts_xsec_param(&text[j + c.len_utf8()..]))
                || (j > i
                    && matches!(c, 'x' | 'X')
                    && tail_starts_xsec_param(&text[j..]))
            {
                break;
            }
            j += c.len_utf8();
        }
        let token_text = &text[i..j];
        let ctx = &text[context_start.min(i)..i];
        let looks_xhs = fallback_region_looks_xhs(ctx);
        let drop = looks_xhs && fallback_token_should_drop(token_text);
        tokens.push(FallbackToken {
            start: i,
            end: j,
            group,
            drop,
            sep: pending_sep.take(),
        });
        i = j;
    }
    let mut norm_spans: Vec<(usize, usize)> = Vec::new();
    for (g, start_sep) in groups.iter().enumerate() {
        let idxs: Vec<usize> = tokens
            .iter()
            .enumerate()
            .filter_map(|(idx, token)| (token.group == g).then_some(idx))
            .collect();
        if idxs.is_empty() {
            continue;
        }
        let any_kept = idxs.iter().any(|&idx| !tokens[idx].drop);
        if !any_kept {
            let start = start_sep
                .map(|sep| sep.0)
                .unwrap_or(tokens[idxs[0]].start);
            let end = tokens[*idxs.last().unwrap()].end;
            if start < end {
                norm_spans.push((start, end));
            }
            continue;
        }
        let mut pos = 0usize;
        while pos < idxs.len() {
            if !tokens[idxs[pos]].drop {
                pos += 1;
                continue;
            }
            let run_start = pos;
            while pos < idxs.len() && tokens[idxs[pos]].drop {
                pos += 1;
            }
            let run_end = pos;
            let first = &tokens[idxs[run_start]];
            let last = &tokens[idxs[run_end - 1]];
            if run_start == 0 {
                let start = first.start;
                let mut end = last.end;
                if run_end < idxs.len() {
                    let next_tok = &tokens[idxs[run_end]];
                    if next_tok.sep.is_some() {
                        end = next_tok.start;
                    }
                }
                if start < end {
                    norm_spans.push((start, end));
                }
            } else {
                let start = first.sep.map(|sep| sep.0).unwrap_or(first.start);
                if start < last.end {
                    norm_spans.push((start, last.end));
                }
            }
        }
    }
    let mut raw_spans: Vec<(usize, usize)> = Vec::new();
    for (start, end) in norm_spans {
        if start >= end || end > norm.map.len() {
            continue;
        }
        let a = norm.map[start].start;
        let b = norm.map[end - 1].end;
        if a < b {
            raw_spans.push((a, b));
        }
    }
    for (start, end) in incomplete_spans {
        let residual = raw_window_after_spans(raw, start, end, &raw_spans);
        if fallback_residual_looks_sensitive(&residual) {
            raw_spans.push((start, end));
        }
    }
    apply_raw_spans(raw, raw_spans)
}

/// 扫描字符串中的所有 URL（含协议相对、实体/百分号编码 scheme、嵌套 URL、Markdown/HTML/CSS
/// 属性与可见文本），仅替换小红书敏感参数与嵌套 URL 中的敏感参数；未命中内容逐字保留。
pub(crate) fn scrub_share_token_urls_in_text(raw: &str) -> String {
    project_public_text(raw).into_safe_text()
}

/// 对公开读取/展示/复制/快照应答的文本做统一公开投影（不写回磁盘原文件）。
pub fn project_public_text_checked(raw: &str) -> PublicText {
    project_public_text(raw)
}

/// 旧调用兼容入口：返回安全清洗文本；隔离时返回空串（绝不返回原文）。
pub fn sanitize_public_text(raw: &str) -> String {
    project_public_text(raw).into_safe_text()
}

/// 对旧 snapshot.html 在内存中应用统一公开投影（不写回旧文件）。
pub fn project_public_snapshot_html(html: &str) -> PublicText {
    project_public_text(html)
}

/// 旧调用兼容入口：返回安全快照 HTML；隔离时返回空串（绝不返回原文）。
pub fn sanitize_public_snapshot_html(html: &str) -> String {
    project_public_snapshot_html(html).into_safe_text()
}

/// 清洗带小红书分享 token/追踪参数的公开 URL 属性/链接；纯 URL 保持原行为，
/// 非纯 URL（CSS `url(...)`、`style`、`srcset` 等）扫描其中所有 URL；其它内容原样返回。
pub(crate) fn scrub_share_token_url(raw: &str) -> String {
    scrub_share_token_urls_in_text(raw)
}

/// 写入 `item.source_url` 的展示清洗：去 fragment/追踪参数并规范化 X 详情链接，
/// 保留原有路径尾斜杠与查询参数顺序（去重仍走 `normalize_url`）。
pub(crate) fn clean_source_url(raw: &str) -> String {
    let value = raw.trim();
    if value.is_empty() {
        return String::new();
    }
    match Url::parse(value) {
        Ok(mut url) => {
            if let Some(canonical) = normalize_x_url(&url) {
                return canonical;
            }
            let host = url.host_str().unwrap_or("").to_ascii_lowercase();
            let xhs = host == "xiaohongshu.com" || host.ends_with(".xiaohongshu.com");
            url.set_fragment(None);
            let pairs: Vec<(String, String)> = url
                .query_pairs()
                .filter(|(key, _)| !is_tracking_param(key))
                .map(|(key, value)| (key.into_owned(), value.into_owned()))
                .collect();
            if xhs
                && (url.path().starts_with("/explore/")
                    || url.path().starts_with("/discovery/item/"))
            {
                url.set_query(None);
            } else if pairs.is_empty() {
                url.set_query(None);
            } else {
                let mut query = url.query_pairs_mut();
                query.clear();
                for (key, value) in pairs {
                    query.append_pair(&key, &value);
                }
            }
            url.to_string()
        }
        Err(_) => value.to_string(),
    }
}

/// 规范化 URL：去 fragment、去追踪/分享参数、去末尾斜杠、host/scheme 小写；
/// X 详情与小红书笔记按站内规范收敛，保证同内容不同分享链接只产生一条记录。
pub(crate) fn normalize_url(value: Option<&str>) -> String {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return String::new();
    };
    match Url::parse(value) {
        Ok(mut url) => {
            if let Some(canonical) = normalize_x_url(&url) {
                return canonical;
            }
            let host = url.host_str().unwrap_or("").to_ascii_lowercase();
            let xhs = host == "xiaohongshu.com" || host.ends_with(".xiaohongshu.com");
            url.set_fragment(None);
            let pairs: Vec<(String, String)> = url
                .query_pairs()
                .filter(|(key, _)| !is_tracking_param(key))
                .map(|(key, value)| (key.into_owned(), value.into_owned()))
                .collect();
            if xhs && (url.path().starts_with("/explore/") || url.path().starts_with("/discovery/item/")) {
                url.set_query(None);
            } else if pairs.is_empty() {
                url.set_query(None);
            } else {
                let mut sorted = pairs;
                sorted.sort();
                let mut query = url.query_pairs_mut();
                query.clear();
                for (key, value) in sorted {
                    query.append_pair(&key, &value);
                }
            }
            if url.path().len() > 1 {
                let trimmed = url.path().trim_end_matches('/').to_string();
                if trimmed.is_empty() {
                    url.set_path("/");
                } else {
                    url.set_path(&trimmed);
                }
            }
            let mut text = url.to_string();
            while text.ends_with('/') {
                text.pop();
            }
            text
        }
        Err(_) => value.to_string(),
    }
}

/// 微信图床同一张图在封面与正文里会带不同尺寸段和追踪参数
/// （封面 `/0?wx_fmt=jpeg`、正文 `/640?wx_fmt=jpeg&wxfrom=5&wx_lazy=1#imgIndex=0`）。
/// 归一化成「主机 + 去掉末尾纯数字尺寸段的路径主干」，用于兜底匹配同一张图。
fn wechat_image_stem(value: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    if host != "mmbiz.qpic.cn" && host != "mmbiz.qlogo.cn" {
        return None;
    }
    let mut path = url.path().trim_end_matches('/');
    if let Some((head, tail)) = path.rsplit_once('/') {
        if !tail.is_empty() && tail.bytes().all(|byte| byte.is_ascii_digit()) {
            path = head;
        }
    }
    if path.is_empty() {
        return None;
    }
    Some(format!("{host}{path}"))
}

/// 在下载映射里查图片的本地路径。
///
/// 除原样命中外，还兜底三种等价形式：
/// - 反斜杠路径与 `files/` 相对前缀；
/// - 去掉 fragment / 末尾斜杠后的规范 URL；
/// - 微信图床同一张图的尺寸/追踪参数变体（`/0` 与 `/640?wxfrom=5#imgIndex=0`）。
pub(crate) fn lookup_local_image(
    dest: &str,
    mapping: &HashMap<String, String>,
) -> Option<String> {
    if mapping.is_empty() {
        return None;
    }
    if let Some(local) = mapping.get(dest) {
        return Some(local.clone());
    }
    let normalized = dest.replace('\\', "/");
    if let Some(local) = mapping.get(&normalized) {
        return Some(local.clone());
    }
    if let Some(local) = normalized
        .strip_prefix("files/")
        .and_then(|rel| mapping.get(rel))
    {
        return Some(local.clone());
    }
    let canonical = normalize_url(Some(dest));
    if !canonical.is_empty() {
        if let Some(local) = mapping.get(&canonical) {
            return Some(local.clone());
        }
    }
    let stem = wechat_image_stem(dest)?;
    mapping.iter().find_map(|(remote, local)| {
        (wechat_image_stem(remote).as_deref() == Some(stem.as_str())).then(|| local.clone())
    })
}

/// 相对 URL 按来源页解析；失败时原样返回。
pub(crate) fn resolve_url(base: &str, value: &str) -> String {
    if let Ok(url) = Url::parse(value) {
        return url.to_string();
    }
    if let Ok(base) = Url::parse(base) {
        if let Ok(url) = base.join(value) {
            return url.to_string();
        }
    }
    value.to_string()
}

/// Markdown 转纯文本；标题/段落/列表项之间保留换行。
pub(crate) fn plain_text(markdown: &str) -> String {
    let mut out = String::new();
    let mut in_image = false;
    for event in Parser::new_ext(markdown, Options::all()) {
        match event {
            Event::Start(Tag::Image { .. }) => in_image = true,
            Event::End(TagEnd::Image) => in_image = false,
            Event::Text(text) | Event::Code(text) if !in_image => out.push_str(&text),
            Event::InlineMath(text) | Event::DisplayMath(text) => out.push_str(&text),
            Event::SoftBreak if !in_image => out.push(' '),
            Event::HardBreak => out.push('\n'),
            Event::End(TagEnd::Paragraph)
            | Event::End(TagEnd::Heading(_))
            | Event::End(TagEnd::Item)
            | Event::End(TagEnd::CodeBlock) => out.push('\n'),
            _ => {}
        }
    }
    out.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 截断到索引上限，且不切断 UTF-8 字符。
pub(crate) fn truncate_utf8(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_string()
}

/// 正文进索引的文本，最多 200KB。
pub(crate) fn index_text(markdown: &str) -> String {
    truncate_utf8(&plain_text(markdown), ARTICLE_TEXT_LIMIT)
}

/// 第一个非空标题。
pub(crate) fn first_heading(markdown: &str) -> Option<String> {
    let mut in_heading = false;
    let mut text = String::new();
    for event in Parser::new_ext(markdown, Options::all()) {
        match event {
            Event::Start(Tag::Heading { .. }) => {
                in_heading = true;
                text.clear();
            }
            Event::Text(value) if in_heading => text.push_str(&value),
            Event::End(TagEnd::Heading(_)) if in_heading => {
                let title = text.trim();
                if !title.is_empty() {
                    return Some(title.to_string());
                }
                in_heading = false;
            }
            _ => {}
        }
    }
    None
}

/// 把 Markdown 里**图片**的远程地址替换成本地相对路径。
///
/// 只改 `![alt](dest)` 的目标，不碰普通超链接、HTML 属性与代码块里的示例，
/// 避免把正文里的 `https://…` 文字或代码示例一起改掉。
pub(crate) fn rewrite_markdown_urls(markdown: &str, mapping: &HashMap<String, String>) -> String {
    if mapping.is_empty() {
        return markdown.to_string();
    }
    let mut lines: Vec<String> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for raw_line in markdown.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some((fch, flen)) = fence {
            lines.push(line.to_string());
            if is_closing_fence(line, fch, flen) {
                fence = None;
            }
            continue;
        }
        if let Some(opened) = opening_fence(line) {
            fence = Some(opened);
            lines.push(line.to_string());
            continue;
        }
        lines.push(rewrite_image_dests(line, &mapping));
    }
    let mut out = lines.join("\n");
    if markdown.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// 把 `<video data-ff-id="<id>" …>` 的 `poster` 属性改写成本地相对路径。
///
/// 只改带匹配 `data-ff-id` 的标签；原本没有 `poster` 时补上，其它属性原样保留。
pub(crate) fn rewrite_video_poster(markdown: &str, video_id: &str, poster: &str) -> String {
    if video_id.is_empty() || poster.is_empty() {
        return markdown.to_string();
    }
    // 逐行处理并跳过围栏代码块：示例代码里的 <video> 标签绝不能改。
    let mut lines: Vec<String> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for raw_line in markdown.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some((fch, flen)) = fence {
            lines.push(line.to_string());
            if is_closing_fence(line, fch, flen) {
                fence = None;
            }
            continue;
        }
        if let Some(opened) = opening_fence(line) {
            fence = Some(opened);
            lines.push(line.to_string());
            continue;
        }
        lines.push(rewrite_video_tags_in_line(line, video_id, poster));
    }
    let mut out = lines.join("\n");
    if markdown.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// 按映射一次性改写正文里 `<video data-ff-id="…">` 的编号（跳过围栏代码块）。
/// 支持交换编号（v1↔v2）：每个标签只按原始值查一次映射，不做链式替换。
pub(crate) fn rewrite_video_ids(
    markdown: &str,
    mapping: &HashMap<String, String>,
) -> String {
    if mapping.is_empty() {
        return markdown.to_string();
    }
    let mut lines: Vec<String> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for raw_line in markdown.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some((fch, flen)) = fence {
            lines.push(line.to_string());
            if is_closing_fence(line, fch, flen) {
                fence = None;
            }
            continue;
        }
        if let Some(opened) = opening_fence(line) {
            fence = Some(opened);
            lines.push(line.to_string());
            continue;
        }
        lines.push(rewrite_video_ids_in_line(line, mapping));
    }
    let mut out = lines.join("\n");
    if markdown.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn rewrite_video_ids_in_line(line: &str, mapping: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(line.len() + 16);
    let mut rest = line;
    while let Some(start) = find_video_tag(rest) {
        out.push_str(&rest[..start]);
        let body = &rest[start..];
        let Some(end) = body.find('>') else {
            out.push_str(body);
            return out;
        };
        out.push_str(&rewrite_tag_id(&body[..=end], mapping));
        rest = &body[end + 1..];
    }
    out.push_str(rest);
    out
}

fn rewrite_tag_id(tag: &str, mapping: &HashMap<String, String>) -> String {
    let Some((start, end, _quote)) = attr_span(tag, "data-ff-id") else {
        return tag.to_string();
    };
    let Some(replacement) = mapping.get(&tag[start..end]) else {
        return tag.to_string();
    };
    if replacement == &tag[start..end] {
        return tag.to_string();
    }
    let mut out = String::with_capacity(tag.len() + replacement.len());
    out.push_str(&tag[..start]);
    out.push_str(replacement);
    out.push_str(&tag[end..]);
    out
}

fn rewrite_video_tags_in_line(line: &str, video_id: &str, poster: &str) -> String {
    let mut out = String::with_capacity(line.len() + 32);
    let mut rest = line;
    while let Some(start) = find_video_tag(rest) {
        out.push_str(&rest[..start]);
        let body = &rest[start..];
        let Some(end) = body.find('>') else {
            out.push_str(body);
            return out;
        };
        out.push_str(&rewrite_tag_poster(&body[..=end], video_id, poster));
        rest = &body[end + 1..];
    }
    out.push_str(rest);
    out
}

/// 找 `<video` 起始位置（大小写不敏感，且后面必须是空白 / `>` / `/`）。
fn find_video_tag(text: &str) -> Option<usize> {
    let lower = text.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(index) = lower[from..].find("<video") {
        let start = from + index;
        let after = start + "<video".len();
        match lower[after..].chars().next() {
            None => return Some(start),
            Some(ch) if ch.is_whitespace() || ch == '>' || ch == '/' => return Some(start),
            Some(_) => from = after,
        }
    }
    None
}

fn rewrite_tag_poster(tag: &str, video_id: &str, poster: &str) -> String {
    let Some(id) = attr_value(tag, "data-ff-id") else {
        return tag.to_string();
    };
    if id != video_id {
        return tag.to_string();
    }
    if let Some((start, end, quote)) = attr_span(tag, "poster") {
        // 保留原有引号状态：双引号 / 单引号 / 无引号各自原样替换。
        let value = match quote {
            '"' => poster.replace('"', "%22"),
            '\'' => poster.replace('\'', "%27"),
            _ => poster.to_string(),
        };
        let mut out = String::with_capacity(tag.len() + 32);
        out.push_str(&tag[..start]);
        out.push_str(&value);
        out.push_str(&tag[end..]);
        return out;
    }
    let insert = if tag.ends_with("/>") {
        tag.len() - 2
    } else {
        tag.len() - 1
    };
    let mut out = String::with_capacity(tag.len() + 32);
    out.push_str(&tag[..insert]);
    out.push_str(&format!(" poster=\"{}\"", poster.replace('"', "%22")));
    out.push_str(&tag[insert..]);
    out
}

fn attr_value<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let (start, end, _quote) = attr_span(tag, name)?;
    Some(&tag[start..end])
}

/// 属性值的字节范围与引号（`'\\0'` 表示无引号）；属性名大小写不敏感，必须整词匹配。
fn attr_span(tag: &str, name: &str) -> Option<(usize, usize, char)> {
    let lower = tag.to_ascii_lowercase();
    let needle = name.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut from = 0usize;
    while let Some(index) = lower[from..].find(&needle) {
        let start = from + index;
        let before_ok = start == 0
            || bytes[start - 1].is_ascii_whitespace()
            || bytes[start - 1] == b'<';
        let mut cursor = start + needle.len();
        let after_ok = cursor >= bytes.len()
            || bytes[cursor].is_ascii_whitespace()
            || bytes[cursor] == b'=';
        if !(before_ok && after_ok) {
            from = start + needle.len();
            continue;
        }
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b'=' {
            from = start + needle.len();
            continue;
        }
        cursor += 1;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let first = *bytes.get(cursor)?;
        if first == b'"' || first == b'\'' {
            let quote = first as char;
            let value_start = cursor + 1;
            let value_end = lower[value_start..].find(quote)? + value_start;
            return Some((value_start, value_end, quote));
        }
        // 无引号属性值：到空白或标签结束为止（URL 里的 `/` 不能当终止符）。
        let value_start = cursor;
        let mut value_end = bytes[value_start..]
            .iter()
            .position(|byte| byte.is_ascii_whitespace() || *byte == b'>')
            .map(|offset| value_start + offset)
            .unwrap_or(bytes.len());
        // `<video poster=x/>`：末尾 `/` 属于自闭合标记，不属于属性值。
        if value_end > value_start
            && bytes[value_end - 1] == b'/'
            && bytes.get(value_end) == Some(&b'>')
        {
            value_end -= 1;
        }
        return Some((value_start, value_end, '\0'));
    }
    None
}

fn rewrite_image_dests(line: &str, mapping: &HashMap<String, String>) -> String {
    let code = quiet_md::code_ranges(line);
    let mut out = String::with_capacity(line.len());
    let mut i = 0usize;
    while i < line.len() {
        if let Some(range) = code.iter().find(|range| range.contains(&i)) {
            out.push_str(&line[i..range.end]);
            i = range.end;
            continue;
        }
        // `\![…]` 是转义后的字面量，不是图片。
        let escaped = i > 0 && line.as_bytes()[i - 1] == b'\\';
        if !escaped && line[i..].starts_with("![") {
            if let Some((alt, dest, end)) = parse_markdown_image(line, i) {
                if let Some(local) = lookup_local(&dest, mapping) {
                    out.push_str(&format!("![{alt}]({local})"));
                    i = end;
                    continue;
                }
            }
        }
        let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
        out.push_str(&line[i..i + ch_len]);
        i += ch_len;
    }
    out
}

fn lookup_local(dest: &str, mapping: &HashMap<String, String>) -> Option<String> {
    lookup_local_image(dest, mapping)
}

/// 删除 Markdown 中指向给定远程图片的图片引用。
///
/// 全透明占位图落库时被拒（`capture::DownloadedImage::fully_transparent`），
/// 正文里对应的 `![...](url)` 也要一并清掉，避免留下空框。
/// 匹配口径与 `lookup_local_image` 一致：原样、反斜杠归一、去 fragment/末尾斜杠；
/// 只做全等匹配（不做子串/前缀），代码块与行内代码原样保留。
pub(crate) fn strip_markdown_image_urls(markdown: &str, urls: &HashSet<String>) -> String {
    if urls.is_empty() {
        return markdown.to_string();
    }
    let mut lines: Vec<String> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut removed = false;
    for raw_line in markdown.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some((fch, flen)) = fence {
            lines.push(line.to_string());
            if is_closing_fence(line, fch, flen) {
                fence = None;
            }
            continue;
        }
        if let Some(opened) = opening_fence(line) {
            fence = Some(opened);
            lines.push(line.to_string());
            continue;
        }
        let stripped = strip_image_dests(line, urls);
        if stripped != line {
            removed = true;
            if stripped.trim().is_empty() {
                continue;
            }
        }
        lines.push(stripped);
    }
    let mut out = lines.join("\n");
    if markdown.ends_with('\n') {
        out.push('\n');
    }
    if removed {
        out = collapse_extra_blank_lines(&out);
    }
    out
}

fn strip_image_dests(line: &str, urls: &HashSet<String>) -> String {
    let code = quiet_md::code_ranges(line);
    let mut out = String::with_capacity(line.len());
    let mut i = 0usize;
    while i < line.len() {
        if let Some(range) = code.iter().find(|range| range.contains(&i)) {
            out.push_str(&line[i..range.end]);
            i = range.end;
            continue;
        }
        // `\![…]` 是转义后的字面量，不是图片。
        let escaped = i > 0 && line.as_bytes()[i - 1] == b'\\';
        if !escaped && line[i..].starts_with("![") {
            if let Some((_alt, dest, end)) = parse_markdown_image(line, i) {
                if image_url_rejected(&dest, urls) {
                    i = end;
                    continue;
                }
            }
        }
        let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
        out.push_str(&line[i..i + ch_len]);
        i += ch_len;
    }
    out
}

fn image_url_rejected(dest: &str, urls: &HashSet<String>) -> bool {
    if urls.contains(dest) {
        return true;
    }
    let normalized = dest.replace('\\', "/");
    if urls.contains(&normalized) {
        return true;
    }
    let canonical = normalize_url(Some(dest));
    !canonical.is_empty() && urls.contains(&canonical)
}

fn collapse_extra_blank_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut newlines = 0usize;
    for ch in text.chars() {
        if ch == '\n' {
            newlines += 1;
            if newlines > 2 {
                continue;
            }
        } else {
            newlines = 0;
        }
        out.push(ch);
    }
    out
}

/// 快照文件位于条目的 `files/` 目录内，`img src` 必须相对它解析，
/// 因此去掉本地相对路径的 `files/` 前缀，避免浏览器解析成 `files/files/...`。
pub(crate) fn snapshot_relative(local: &str) -> &str {
    local.strip_prefix("files/").unwrap_or(local)
}

/// 用 ammonia 清洗整页 HTML，并把已下载图片的 src 重写成本地相对路径。
pub(crate) fn sanitize_html(
    source_html: &str,
    source_url: &str,
    mapping: &HashMap<String, String>,
) -> String {
    let map = mapping.clone();
    let base = source_url.to_string();
    let mut builder = Builder::default();
    builder
        .add_generic_attributes(["style", "class"])
        .attribute_filter(move |element, attribute, value| {
            if element == "img" {
                if attribute == "src" {
                    let resolved = resolve_url(&base, value);
                    let local = lookup_local_image(value, &map)
                        .or_else(|| lookup_local_image(&resolved, &map));
                    if let Some(local) = local {
                        return Some(Cow::Owned(snapshot_relative(&local).to_string()));
                    }
                } else if attribute == "srcset" || attribute == "sizes" {
                    return None;
                }
            }
            let scrubbed = crate::article::scrub_share_token_url(value);
            if scrubbed != value {
                return Some(Cow::Owned(scrubbed));
            }
            Some(Cow::Borrowed(value))
        });
    let cleaned = builder.clean(source_html).to_string();
    crate::article::scrub_share_token_urls_in_text(&cleaned)
}


/// 生成 Quiet DocxXML 片段与需要复制的资源文件。
///
/// 产出遵循 Quiet 自己的 `docxml.rs` 读写规则：公式用 `<latex>`、代码块带
/// `<pre lang="…">`、任务列表用 `<checkbox done="…">`、来源用可点击 `<a href>`，
/// 图片一律作块级元素（不嵌在 `<p>` 里），并附带高亮批注。
/// Fullfold 的 8 种划词色 → Quiet DocxXML 行内背景色名。
fn quiet_highlight_color(color: &str) -> &'static str {
    crate::highlight::quiet_color(color)
}

#[derive(Clone, Copy)]
struct HlSpan {
    index: usize,
    start: usize,
    end: usize,
    color: &'static str,
}

/// 把划词换算成源码字节区间；越界/空区间丢弃，重叠时先出现者优先。
fn quiet_highlight_spans(highlights: &[crate::api::Highlight], len: usize) -> Vec<HlSpan> {
    let mut out: Vec<HlSpan> = Vec::new();
    for (index, hl) in highlights.iter().enumerate() {
        let start = hl.start.min(len);
        let end = hl.end.min(len);
        if start >= end {
            continue;
        }
        out.push(HlSpan {
            index,
            start,
            end,
            color: quiet_highlight_color(&hl.color),
        });
    }
    out.sort_by_key(|s| (s.start, s.end));
    out
}

fn hl_color_at(spans: &[HlSpan], pos: usize) -> Option<(&'static str, usize)> {
    spans
        .iter()
        .find(|s| s.start <= pos && pos < s.end)
        .map(|s| (s.color, s.index))
}

/// 打开/切换/关闭原位高亮 span；颜色不变时什么都不做。
fn set_hl_span(out: &mut String, state: &mut Option<&'static str>, color: Option<&'static str>) {
    if *state == color {
        return;
    }
    if state.take().is_some() {
        out.push_str("</span>");
    }
    if let Some(color) = color {
        out.push_str(&format!("<span background-color=\"{color}\">"));
        *state = Some(color);
    }
}

/// 纯表情/换行等无需高亮的文本：确保 span 关闭。
fn close_hl_span(out: &mut String, state: &mut Option<&'static str>) {
    if state.take().is_some() {
        out.push_str("</span>");
    }
}

/// DocxXML 中一个可被 Quiet `blocks` 识别的正文块（用于批注定位）。
///
/// 定义在 `api` 里，保证只依赖契约类型的网页构建也能引用。
pub use crate::api::QuietXmlBlock;

/// XML 导出结果：正文、资源、块信息与未能原位高亮的划词下标。
pub(crate) struct QuietXmlExport {
    pub xml: String,
    pub assets: Vec<PathBuf>,
    /// 与 `assets` 一一对应的 `.assets/` 文件名（可能因重名加哈希前缀）。
    pub asset_names: Vec<String>,
    pub blocks: Vec<QuietXmlBlock>,
    pub unplaced: Vec<usize>,
}

/// Quiet DocxXML 图片标签：图片块一律居中（Quiet 原生 `align="center"`），
/// 有用户调整过的宽度比例且知道像素尺寸时透传 `width`（px）。
fn quiet_xml_image_tag(src: &str, width_px: Option<u32>) -> String {
    let mut out = format!("<img src=\"{}\"", escape_attr(src));
    if let Some(width) = width_px {
        out.push_str(&format!(" width=\"{width}\""));
    }
    out.push_str(" align=\"center\"/>");
    out
}

/// 导出到 Quiet 时按比例换算的图片宽度像素（100% 或尺寸缺失时返回 `None`）。
pub(crate) fn quiet_image_width_px(natural_w: u32, pct: u8) -> Option<u32> {
    let pct = crate::config::typography::clamp_image_width_pct_u8(pct);
    if natural_w == 0 || pct >= crate::config::typography::IMAGE_WIDTH_PCT_MAX {
        return None;
    }
    let base = (natural_w as f32).min(crate::config::typography::QUIET_IMAGE_BASE_WIDTH);
    Some((base * pct as f32 / 100.0).round().max(1.0) as u32)
}

fn quiet_image_width_px_for(
    dest: &str,
    image_widths: &BTreeMap<String, u8>,
    image_dims: &HashMap<String, (u32, u32)>,
) -> Option<u32> {
    let key = dest.trim();
    let (w, _) = image_dims.get(key)?;
    let pct = *image_widths.get(key)?;
    quiet_image_width_px(*w, pct)
}

/// Quiet Markdown 单行图片：块级段落由 Quiet 默认居中；带比例时用其原生
/// `![alt|宽度px](src)` 语法透传宽度。
fn quiet_markdown_image_block(
    alt: &str,
    dest: &str,
    image_widths: &BTreeMap<String, u8>,
    image_dims: &HashMap<String, (u32, u32)>,
) -> String {
    let clean_alt = sanitize_image_alt(alt);
    match quiet_image_width_px_for(dest, image_widths, image_dims) {
        Some(width) => {
            let base_alt = strip_obsidian_size_suffix(&clean_alt);
            format!("![{base_alt}|{width}]({dest})")
        }
        None => format!("![{clean_alt}]({dest})"),
    }
}

fn strip_obsidian_size_suffix(alt: &str) -> &str {
    let Some((head, size)) = alt.rsplit_once('|') else {
        return alt;
    };
    let width = size.split_once('x').map_or(size, |(w, _)| w);
    let valid = !width.is_empty()
        && width.bytes().all(|b| b.is_ascii_digit())
        && size
            .split_once('x')
            .is_none_or(|(_, h)| !h.is_empty() && h.bytes().all(|b| b.is_ascii_digit()));
    if valid {
        head.trim_end()
    } else {
        alt
    }
}

/// 带「未原位」报告的 XML 导出；旧调用方仍用上面的二元组包装。
#[allow(clippy::too_many_arguments)]
pub(crate) fn quiet_export_report(
    item_dir: &Path,
    title: &str,
    markdown: &str,
    image_widths: &BTreeMap<String, u8>,
    image_dims: &HashMap<String, (u32, u32)>,
    source_url: Option<&str>,
    author: Option<&str>,
    published_at: Option<&str>,
    tags: &[String],
    added_at: Option<&str>,
    note: &str,
    cover: Option<&str>,
    highlights: &[crate::api::Highlight],
    excerpt: Option<&str>,
) -> QuietXmlExport {
    let mut assets: Vec<PathBuf> = Vec::new();
    let mut asset_names: Vec<String> = Vec::new();
    let mut asset_map: HashMap<String, String> = HashMap::new();

    if let Some(cover) = cover {
        let key = cover.replace('\\', "/");
        // PNG 封面复用 `files/inline/<sha8>.png` 时与下方内联目录扫描是同一文件，只收一次。
        if !key.starts_with("files/inline/") {
            let path = item_dir.join(cover);
            if path.is_file() {
                if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                    let name = unique_asset_name(&asset_map, name, &key);
                    asset_map.insert(key, name.clone());
                    assets.push(path);
                    asset_names.push(name);
                }
            }
        }
    }
    let inline_dir = item_dir.join("files").join("inline");
    if let Ok(entries) = fs::read_dir(&inline_dir) {
        let mut files: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        files.sort();
        for path in files {
            if !path.is_file() {
                continue;
            }
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                let relative = format!("files/inline/{name}");
                let name = unique_asset_name(&asset_map, name, &relative);
                asset_map.insert(relative, name.clone());
                assets.push(path);
                asset_names.push(name);
            }
        }
    }

    let referenced: HashSet<String> = image_destinations(markdown).into_iter().collect();
    let mut out = String::new();
    out.push_str("<title>");
    out.push_str(&escape_xml(title));
    out.push_str("</title>");
    let mut blocks: Vec<QuietXmlBlock> = Vec::new();
    let mut synthetic = |text: &str| {
        if !text.trim().is_empty() {
            blocks.push(QuietXmlBlock {
                text: text.trim().to_string(),
                start: 0,
                end: 0,
                commentable: false,
                source_text: String::new(),
            });
        }
    };
    // 元信息引用块：作者 / 日期 / 剪藏日期 / 标签 / 原文链接。
    let mut meta_parts: Vec<String> = Vec::new();
    if let Some(author) = author.map(str::trim).filter(|s| !s.is_empty()) {
        meta_parts.push(format!("作者：{}", one_line(author)));
    }
    if let Some(date) = published_at.map(str::trim).filter(|s| !s.is_empty()) {
        meta_parts.push(format!("日期：{}", one_line(date)));
    }
    if let Some(date) = capture_date(added_at) {
        meta_parts.push(format!("剪藏：{date}"));
    }
    if !tags.is_empty() {
        meta_parts.push(format!("标签：{}", tags.join("、")));
    }
    let source_url = source_url.map(str::trim).filter(|s| !s.is_empty());
    if !meta_parts.is_empty() || source_url.is_some() {
        out.push_str("<blockquote>");
        if !meta_parts.is_empty() {
            out.push_str("<p>");
            out.push_str(&escape_xml(&meta_parts.join(" · ")));
            out.push_str("</p>");
        }
        if let Some(url) = source_url {
            out.push_str("<p><a href=\"");
            out.push_str(&escape_attr(url));
            out.push_str("\">原文：");
            out.push_str(&escape_xml(url));
            out.push_str("</a></p>");
        }
        out.push_str("</blockquote>");
    }

    // 文章备注：与 Markdown 导出一致，放在正文之前。
    let has_note = !note.trim().is_empty();
    if has_note {
        out.push_str("<h2>备注</h2>");
        for para in note.split('\n') {
            if para.trim().is_empty() {
                continue;
            }
            out.push_str("<p>");
            out.push_str(&escape_xml(para.trim_end()));
            out.push_str("</p>");
        }
    }

    // 与 Quiet blocks 对齐：跳过 <title>，把元信息与备注按 XML 产出顺序登记。
    if !meta_parts.is_empty() {
        synthetic(&meta_parts.join(" · "));
    }
    if let Some(url) = source_url {
        synthetic(&format!("原文：{url}"));
    }
    if has_note {
        synthetic("备注");
        for para in note.split('\n') {
            if !para.trim().is_empty() {
                synthetic(para.trim_end());
            }
        }
    }

    if let Some(cover) = cover {
        if !referenced.contains(cover) {
            if let Some(name) = asset_map.get(&cover.replace('\\', "/")) {
                out.push_str(&quiet_xml_image_tag(
                    &format!(".assets/{name}"),
                    quiet_image_width_px_for(cover, image_widths, image_dims),
                ));
            }
        }
    }

    // 与标题重复的首个一级标题不进入正文（保留字节长度，划词偏移不漂移）。
    let source = mask_duplicate_title(markdown, title);
    let mut in_image = false;
    let mut in_table_head = false;
    let mut table_body_open = false;
    // 段落延迟打开：只含图片的段落要退化成块级图片。
    let mut p_pending = false;
    let mut p_open = false;
    // 只有真正的段落才允许补 `<p>`：标题/列表项/表格单元格里不能出现 `<p>`。
    let mut in_paragraph = false;
    let mut task_stack: Vec<bool> = Vec::new();
    let mut task_open = 0usize;
    // 链接与行内样式都延迟打开，并严格后开先闭：块级图片不能被 `<a>`/`<strong>` 包住。
    let mut inline: Vec<InlineEl> = Vec::new();
    // 任何行内事件到来前先补齐 `<p>` 开头并打开待定的行内标签。
    let ensure_p = |out: &mut String, pending: &mut bool, open: &mut bool| {
        if *pending && !*open {
            out.push_str("<p>");
            *open = true;
            *pending = false;
        }
    };
    let open_inline = |out: &mut String, inline: &mut Vec<InlineEl>| {
        for el in inline.iter_mut() {
            if !matches!(el.state, InlineState::Open) {
                out.push_str(&el.open_tag());
                el.state = InlineState::Open;
            }
        }
    };
    // 图片前把已打开的行内标签逆序关掉，并记住它们以便图片后重开。
    let suspend_inline = |out: &mut String, inline: &mut Vec<InlineEl>, hl: &mut Option<&'static str>| {
        close_hl_span(out, hl);
        for el in inline.iter_mut().rev() {
            if matches!(el.state, InlineState::Open) {
                out.push_str(el.close_tag());
                el.state = InlineState::Suspended;
            }
        }
    };
    let hl_spans = quiet_highlight_spans(highlights, markdown.len());
    let mut placed: std::collections::HashSet<usize> = std::collections::HashSet::new();
    let mut hl_state: Option<&'static str> = None;
    let mut in_code_block = false;
    let mut saw_text = false;
    let mut open_blocks: Vec<(BlockKind, String, usize)> = Vec::new();
    let mut options = Options::all();
    options.remove(Options::ENABLE_SMART_PUNCTUATION);
    for (event, range) in Parser::new_ext(&source, options).into_offset_iter() {
        let is_block_html = matches!(event, Event::Html(_));
        match event {
            Event::Start(Tag::Paragraph) => {
                close_hl_span(&mut out, &mut hl_state);
                p_pending = true;
                in_paragraph = true;
                // 列表项里的段落不再单独开块，避免文本重复。
                if !open_blocks.iter().any(|(kind, _, _)| *kind == BlockKind::Item) {
                    open_blocks.push((BlockKind::Paragraph, String::new(), range.start));
                }
            }
            Event::End(TagEnd::Paragraph) => {
                close_hl_span(&mut out, &mut hl_state);
                suspend_inline(&mut out, &mut inline, &mut hl_state);
                in_paragraph = false;
                if p_open {
                    out.push_str("</p>");
                }
                p_pending = false;
                p_open = false;
                inline.clear();
                finish_block(&mut open_blocks, &mut blocks, BlockKind::Paragraph, range.end);
            }
            Event::Start(Tag::Heading { level, .. }) => {
                close_hl_span(&mut out, &mut hl_state);
                let level = effective_heading_level(level, has_note);
                out.push_str(&format!("<{level}>"));
                p_pending = false;
                open_blocks.push((BlockKind::Heading, String::new(), range.start));
            }
            Event::End(TagEnd::Heading(level)) => {
                close_hl_span(&mut out, &mut hl_state);
                suspend_inline(&mut out, &mut inline, &mut hl_state);
                let level = effective_heading_level(level, has_note);
                out.push_str(&format!("</{level}>"));
                inline.clear();
                finish_block(&mut open_blocks, &mut blocks, BlockKind::Heading, range.end);
            }
            Event::Start(Tag::BlockQuote(_)) => {
                close_hl_span(&mut out, &mut hl_state);
                out.push_str("<blockquote>");
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                close_hl_span(&mut out, &mut hl_state);
                suspend_inline(&mut out, &mut inline, &mut hl_state);
                if p_open {
                    out.push_str("</p>");
                    p_open = false;
                }
                p_pending = false;
                inline.clear();
                out.push_str("</blockquote>");
            }
            Event::Start(Tag::List(ordered)) => {
                close_hl_span(&mut out, &mut hl_state);
                if ordered.is_some() {
                    out.push_str("<ol>");
                } else {
                    out.push_str("<ul>");
                }
            }
            Event::End(TagEnd::List(ordered)) => {
                close_hl_span(&mut out, &mut hl_state);
                if ordered {
                    out.push_str("</ol>");
                } else {
                    out.push_str("</ul>");
                }
            }
            Event::Start(Tag::Item) => {
                out.push_str("<li>");
                task_stack.push(false);
                open_blocks.push((BlockKind::Item, String::new(), range.start));
            }
            Event::End(TagEnd::Item) => {
                close_hl_span(&mut out, &mut hl_state);
                suspend_inline(&mut out, &mut inline, &mut hl_state);
                inline.clear();
                if task_stack.pop().unwrap_or(false) {
                    out.push_str("</checkbox>");
                    task_open = task_open.saturating_sub(1);
                }
                out.push_str("</li>");
                finish_block(&mut open_blocks, &mut blocks, BlockKind::Item, range.end);
            }
            Event::TaskListMarker(done) => {
                out.push_str(if done {
                    "<checkbox done=\"true\">"
                } else {
                    "<checkbox done=\"false\">"
                });
                if let Some(last) = task_stack.last_mut() {
                    *last = true;
                }
                task_open += 1;
            }
            Event::Start(Tag::Table(_)) => {
                close_hl_span(&mut out, &mut hl_state);
                table_body_open = false;
                out.push_str("<table>");
            }
            Event::End(TagEnd::Table) => {
                close_hl_span(&mut out, &mut hl_state);
                if table_body_open {
                    out.push_str("</tbody>");
                    table_body_open = false;
                }
                out.push_str("</table>");
            }
            Event::Start(Tag::TableHead) => {
                in_table_head = true;
                out.push_str("<thead><tr>");
            }
            Event::End(TagEnd::TableHead) => {
                in_table_head = false;
                table_body_open = true;
                out.push_str("</tr></thead><tbody>");
            }
            Event::Start(Tag::TableRow) => out.push_str("<tr>"),
            Event::End(TagEnd::TableRow) => out.push_str("</tr>"),
            Event::Start(Tag::TableCell) => {
                out.push_str(if in_table_head { "<th>" } else { "<td>" });
                open_blocks.push((BlockKind::Cell, String::new(), range.start));
            }
            Event::End(TagEnd::TableCell) => {
                close_hl_span(&mut out, &mut hl_state);
                suspend_inline(&mut out, &mut inline, &mut hl_state);
                inline.clear();
                out.push_str(if in_table_head { "</th>" } else { "</td>" });
                finish_block(&mut open_blocks, &mut blocks, BlockKind::Cell, range.end);
            }
            Event::Start(Tag::Strong) => {
                close_hl_span(&mut out, &mut hl_state);
                inline.push(InlineEl::style(InlineStyle::Strong));
            }
            Event::End(TagEnd::Strong) => close_inline(&mut out, &mut inline, &mut hl_state),
            Event::Start(Tag::Emphasis) => {
                close_hl_span(&mut out, &mut hl_state);
                inline.push(InlineEl::style(InlineStyle::Emphasis));
            }
            Event::End(TagEnd::Emphasis) => close_inline(&mut out, &mut inline, &mut hl_state),
            Event::Start(Tag::Strikethrough) => {
                close_hl_span(&mut out, &mut hl_state);
                inline.push(InlineEl::style(InlineStyle::Strikethrough));
            }
            Event::End(TagEnd::Strikethrough) => close_inline(&mut out, &mut inline, &mut hl_state),
            Event::Start(Tag::CodeBlock(kind)) => {
                close_hl_span(&mut out, &mut hl_state);
                suspend_inline(&mut out, &mut inline, &mut hl_state);
                if p_open {
                    out.push_str("</p>");
                    p_open = false;
                }
                p_pending = in_paragraph;
                let lang = match kind {
                    pulldown_cmark::CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '+' && c != '#')
                        .to_string(),
                    pulldown_cmark::CodeBlockKind::Indented => String::new(),
                };
                in_code_block = true;
                open_blocks.push((BlockKind::Code, String::new(), range.start));
                if lang.is_empty() {
                    out.push_str("<pre><code>");
                } else {
                    out.push_str(&format!("<pre lang=\"{}\"><code>", escape_attr(&lang)));
                }
            }
            Event::End(TagEnd::CodeBlock) => {
                close_hl_span(&mut out, &mut hl_state);
                in_code_block = false;
                out.push_str("</code></pre>");
                finish_block(&mut open_blocks, &mut blocks, BlockKind::Code, range.end);
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                // 等真正有行内文字时再吐 `<a>`，避免把块级图片包进链接。
                close_hl_span(&mut out, &mut hl_state);
                inline.push(InlineEl::link(dest_url.to_string()));
            }
            Event::End(TagEnd::Link) => close_inline(&mut out, &mut inline, &mut hl_state),
            Event::Start(Tag::Image { dest_url, .. }) => {
                close_hl_span(&mut out, &mut hl_state);
                in_image = true;
                let src = image_src(&dest_url, &asset_map);
                let img = quiet_xml_image_tag(
                    &src,
                    quiet_image_width_px_for(dest_url.trim(), image_widths, image_dims),
                );
                // 图片一律作块级元素：先逆序关掉已打开的行内标签，再关段落，
                // 绝不产生 `<p><a><strong>…</p><img/></a></strong>` 这种交叉标签。
                suspend_inline(&mut out, &mut inline, &mut hl_state);
                if p_open {
                    out.push_str("</p>");
                    p_open = false;
                }
                out.push_str(&img);
                // 同一段落里图片后面还有文字时，下一个行内事件会重开 `<p>` 与这些标签。
                // 标题/列表项/表格单元格里没有 `<p>` 可开，不能补。
                p_pending = in_paragraph;
            }
            Event::End(TagEnd::Image) => in_image = false,
            Event::Text(text) if !in_image => {
                ensure_p(&mut out, &mut p_pending, &mut p_open);
                open_inline(&mut out, &mut inline);
                append_block_text(&mut open_blocks, &text);
                let intersects = hl_spans
                    .iter()
                    .any(|span| span.start < range.end && range.start < span.end);
                if in_code_block || hl_spans.is_empty() || !intersects {
                    close_hl_span(&mut out, &mut hl_state);
                    out.push_str(&escape_xml(&text));
                    if !text.trim().is_empty() {
                        saw_text = true;
                    }
                } else {
                    let raw = source.get(range.clone()).unwrap_or("");
                    let map = SourceTextMap::new(raw, &text);
                    let mut cur = range.start;
                    while cur < range.end {
                        let hit = hl_color_at(&hl_spans, cur);
                        let color = hit.map(|(color, _)| color);
                        let mut next = range.end;
                        if let Some(span) = hl_spans.iter().find(|s| s.start <= cur && cur < s.end) {
                            next = next.min(span.end);
                        }
                        if let Some(span) = hl_spans.iter().find(|s| s.start > cur) {
                            next = next.min(span.start);
                        }
                        if next <= cur {
                            break;
                        }
                        let a = map.index(cur - range.start);
                        let b = map.index(next - range.start);
                        set_hl_span(&mut out, &mut hl_state, color);
                        if b > a {
                            if let Some((_, index)) = hit {
                                placed.insert(index);
                            }
                            out.push_str(&escape_xml(&text[a..b]));
                            if !text[a..b].trim().is_empty() {
                                saw_text = true;
                            }
                        }
                        cur = next;
                    }
                }
            }
            Event::Code(code) if !in_image => {
                ensure_p(&mut out, &mut p_pending, &mut p_open);
                open_inline(&mut out, &mut inline);
                close_hl_span(&mut out, &mut hl_state);
                append_block_text(&mut open_blocks, &code);
                out.push_str("<code>");
                out.push_str(&escape_xml(&code));
                out.push_str("</code>");
            }
            Event::InlineMath(math) if !in_image => {
                ensure_p(&mut out, &mut p_pending, &mut p_open);
                open_inline(&mut out, &mut inline);
                close_hl_span(&mut out, &mut hl_state);
                out.push_str(&format!(
                    "<latex>{}</latex>",
                    escape_xml(&math.replace("\r\n", "\n"))
                ));
            }
            Event::DisplayMath(math) if !in_image => {
                close_hl_span(&mut out, &mut hl_state);
                suspend_inline(&mut out, &mut inline, &mut hl_state);
                if p_open {
                    out.push_str("</p>");
                    p_open = false;
                }
                p_pending = in_paragraph;
                out.push_str(&format!(
                    "<p align=\"center\"><latex>{}</latex></p>",
                    escape_xml(&math.replace("\r\n", "\n"))
                ));
            }
            Event::SoftBreak if !in_image => {
                append_block_text(&mut open_blocks, " ");
                out.push(' ');
            }
            Event::HardBreak if !in_image => {
                close_hl_span(&mut out, &mut hl_state);
                ensure_p(&mut out, &mut p_pending, &mut p_open);
                open_inline(&mut out, &mut inline);
                append_block_text(&mut open_blocks, " ");
                out.push_str("<br/>");
            }
            Event::Rule => {
                close_hl_span(&mut out, &mut hl_state);
                suspend_inline(&mut out, &mut inline, &mut hl_state);
                if p_open {
                    out.push_str("</p>");
                    p_open = false;
                }
                p_pending = false;
                out.push_str("<hr/>");
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                let plain = quiet_md::prepare_html_fragment(&html);
                let plain = plain.trim();
                if plain.is_empty() {
                    continue;
                }
                if is_block_html {
                    close_hl_span(&mut out, &mut hl_state);
                    suspend_inline(&mut out, &mut inline, &mut hl_state);
                    if p_open {
                        out.push_str("</p>");
                        p_open = false;
                    }
                    p_pending = in_paragraph;
                    for line in plain.lines().filter(|line| !line.trim().is_empty()) {
                        out.push_str("<p>");
                        out.push_str(&escape_xml(line.trim()));
                        out.push_str("</p>");
                        saw_text = true;
                    }
                } else {
                    ensure_p(&mut out, &mut p_pending, &mut p_open);
                    open_inline(&mut out, &mut inline);
                    close_hl_span(&mut out, &mut hl_state);
                    append_block_text(&mut open_blocks, plain);
                    out.push_str(&escape_xml(plain));
                    saw_text = true;
                }
            }
            _ => {}
        }
    }
    let _ = task_open;
    close_hl_span(&mut out, &mut hl_state);
    suspend_inline(&mut out, &mut inline, &mut hl_state);
    if p_open {
        out.push_str("</p>");
    }
    while let Some((kind, text, start)) = open_blocks.pop() {
        finalize_block(kind, text, start, source.len(), &mut blocks);
    }
    for block in &mut blocks {
        block.source_text = source
            .get(block.start..block.end)
            .unwrap_or("")
            .to_string();
    }

    if !saw_text {
        out.push_str("<p>（网页正文未提取到文字内容，已保留封面与来源）</p>");
        if let Some(ex) = excerpt.map(str::trim).filter(|s| !s.is_empty()) {
            out.push_str("<blockquote><p>摘要：");
            out.push_str(&escape_xml(&one_line(ex)));
            out.push_str("</p></blockquote>");
        }
    }

    let unplaced = highlights
        .iter()
        .enumerate()
        .filter(|(index, hl)| {
            hl.start < hl.end
                && hl.start < markdown.len()
                && !placed.contains(index)
        })
        .map(|(index, _)| index)
        .collect();
    QuietXmlExport {
        xml: scrub_share_token_urls_in_text(&out),
        assets,
        asset_names,
        blocks,
        unplaced,
    }
}

fn effective_heading_level(level: HeadingLevel, has_note: bool) -> HeadingLevel {
    if has_note && level == HeadingLevel::H1 {
        HeadingLevel::H2
    } else {
        level
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Paragraph,
    Heading,
    Item,
    Cell,
    Code,
}

fn append_block_text(open: &mut [(BlockKind, String, usize)], text: &str) {
    if let Some((_, buffer, _)) = open.last_mut() {
        buffer.push_str(text);
    }
}

fn finish_block(
    open: &mut Vec<(BlockKind, String, usize)>,
    blocks: &mut Vec<QuietXmlBlock>,
    kind: BlockKind,
    end: usize,
) {
    if let Some(pos) = open.iter().rposition(|(k, _, _)| *k == kind) {
        while open.len() > pos {
            let (kind, text, start) = open.pop().expect("block exists");
            finalize_block(kind, text, start, end, blocks);
        }
    }
}

fn finalize_block(
    kind: BlockKind,
    text: String,
    start: usize,
    end: usize,
    blocks: &mut Vec<QuietXmlBlock>,
) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    blocks.push(QuietXmlBlock {
        text: text.to_string(),
        start,
        end,
        commentable: matches!(kind, BlockKind::Paragraph | BlockKind::Item),
        source_text: String::new(),
    });
}

/// 把与文档标题重复的首个一级标题行替换成等长空格，保留源码偏移。
fn mask_duplicate_title(markdown: &str, title: &str) -> String {
    let want = one_line(title);
    let mut out = String::with_capacity(markdown.len());
    let mut fence: Option<(char, usize)> = None;
    let mut masked = false;
    for line in markdown.split_inclusive('\n') {
        let body = line.strip_suffix('\n').unwrap_or(line);
        if let Some((ch, len)) = fence {
            out.push_str(line);
            if is_closing_fence(body, ch, len) {
                fence = None;
            }
            continue;
        }
        if let Some(opened) = opening_fence(body) {
            fence = Some(opened);
            out.push_str(line);
            continue;
        }
        if !masked {
            if let Some((1, text)) = quiet_md::heading_level(body) {
                if one_line(&text) != want {
                    out.push_str(line);
                    continue;
                }
                out.push_str(&" ".repeat(body.len()));
                if line.ends_with('\n') {
                    out.push('\n');
                }
                masked = true;
                continue;
            }
        }
        out.push_str(line);
    }
    out
}

/// 源码切片到渲染文本下标的映射：处理反斜杠转义与 HTML 实体，绝不切碎 UTF-8。
struct SourceTextMap<'a> {
    raw_len: usize,
    text: &'a str,
    boundaries: Vec<(usize, usize)>,
}

impl<'a> SourceTextMap<'a> {
    fn new(raw: &str, text: &'a str) -> Self {
        // 绝大多数 Text 事件源码与渲染文本完全一致，直接一一对应。
        if raw == text {
            return Self {
                raw_len: raw.len(),
                text,
                boundaries: (0..=raw.len()).map(|i| (i, i)).collect(),
            };
        }
        let mut boundaries = vec![(0usize, 0usize)];
        let mut ri = 0usize;
        let mut ti = 0usize;
        while ri < raw.len() {
            let ch = raw[ri..].chars().next().unwrap_or(' ');
            if ch == '\\' {
                // Markdown 只把反斜杠当作 ASCII 标点的转义；`C:\\Users` 的反斜杠原样保留。
                let escaped = raw[ri + 1..].chars().next().filter(|c| c.is_ascii_punctuation());
                if let Some(next) = escaped {
                    ri += 1 + next.len_utf8();
                    ti = (ti + next.len_utf8()).min(text.len());
                } else {
                    ri += ch.len_utf8();
                    ti = (ti + ch.len_utf8()).min(text.len());
                }
            } else if ch == '&' {
                if let Some((decoded, used)) = quiet_md::decode_entity_at(&raw[ri..]) {
                    ri += used;
                    ti = (ti + decoded.len_utf8()).min(text.len());
                } else {
                    ri += ch.len_utf8();
                    ti = (ti + ch.len_utf8()).min(text.len());
                }
            } else {
                ri += ch.len_utf8();
                ti = (ti + ch.len_utf8()).min(text.len());
            }
            boundaries.push((ri, ti));
        }
        Self {
            raw_len: raw.len(),
            text,
            boundaries,
        }
    }

    fn index(&self, off: usize) -> usize {
        if off >= self.raw_len {
            return self.text.len();
        }
        let mut out = self
            .boundaries
            .iter()
            .rev()
            .find(|(raw, _)| *raw <= off)
            .map(|(_, text)| *text)
            .unwrap_or(0)
            .min(self.text.len());
        while out > 0 && !self.text.is_char_boundary(out) {
            out -= 1;
        }
        out
    }
}


#[derive(Clone, Copy, PartialEq, Eq)]
enum InlineState {
    /// 还没吐开标签：等有行内内容时再开。
    Pending,
    /// 已吐开标签，需要对应闭标签。
    Open,
    /// 被块级图片临时关掉，图片后若有文字要原序重开。
    Suspended,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InlineStyle {
    Strong,
    Emphasis,
    Strikethrough,
}

struct InlineEl {
    style: Option<InlineStyle>,
    href: Option<String>,
    state: InlineState,
}

impl InlineEl {
    fn style(style: InlineStyle) -> Self {
        Self {
            style: Some(style),
            href: None,
            state: InlineState::Pending,
        }
    }
    fn link(href: String) -> Self {
        Self {
            style: None,
            href: Some(href),
            state: InlineState::Pending,
        }
    }
    fn open_tag(&self) -> String {
        match (&self.style, &self.href) {
            (Some(InlineStyle::Strong), _) => "<strong>".to_string(),
            (Some(InlineStyle::Emphasis), _) => "<em>".to_string(),
            (Some(InlineStyle::Strikethrough), _) => "<s>".to_string(),
            (None, Some(href)) => format!("<a href=\"{}\">", escape_xml(href)),
            _ => String::new(),
        }
    }
    fn close_tag(&self) -> &'static str {
        match (&self.style, &self.href) {
            (Some(InlineStyle::Strong), _) => "</strong>",
            (Some(InlineStyle::Emphasis), _) => "</em>",
            (Some(InlineStyle::Strikethrough), _) => "</s>",
            (None, Some(_)) => "</a>",
            _ => "",
        }
    }
}

/// 关掉栈顶的行内标签；从未打开过的（纯图片包裹）什么都不吐。
fn close_inline(out: &mut String, inline: &mut Vec<InlineEl>, hl: &mut Option<&'static str>) {
    close_hl_span(out, hl);
    match inline.pop() {
        Some(el) if matches!(el.state, InlineState::Open) => out.push_str(el.close_tag()),
        // Suspended：图片后面没有文字，标签已经关过，不再重开也不再补闭标签。
        _ => {}
    }
}


/// 生成面向 `quiet import` 的 Markdown 文本与同级图片资源列表。
///
/// 输出前会把正文交给 `quiet_md` 做面向 Quiet 的清洗：中和 `[[…]]`、修块级公式、
/// 保护表格与代码块、展开 HTML 残留，并按需补标签/日期/来源。
#[allow(clippy::too_many_arguments)]
pub(crate) fn quiet_markdown_article(
    item_dir: &Path,
    title: &str,
    markdown: &str,
    image_widths: &BTreeMap<String, u8>,
    image_dims: &HashMap<String, (u32, u32)>,
    source_url: Option<&str>,
    author: Option<&str>,
    published_at: Option<&str>,
    tags: &[String],
    added_at: Option<&str>,
    excerpt: Option<&str>,
    cover: Option<&str>,
    note: &str,
    highlights: &[crate::api::Highlight],
    include_highlights: bool,
) -> (String, Vec<PathBuf>) {
    let mut assets: Vec<PathBuf> = Vec::new();
    let mut mapping: HashMap<String, String> = HashMap::new();

    if let Some(cover) = cover {
        let key = cover.replace('\\', "/");
        // PNG 封面复用 `files/inline/<sha8>.png` 时与下方内联目录扫描是同一文件，只收一次。
        if !key.starts_with("files/inline/") {
            let path = item_dir.join(cover);
            if path.is_file() {
                let abs = path.to_string_lossy().replace('\\', "/");
                mapping.insert(key, abs);
                assets.push(path);
            }
        }
    }
    let inline_dir = item_dir.join("files").join("inline");
    if let Ok(entries) = fs::read_dir(&inline_dir) {
        let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        files.sort();
        for path in files {
            if !path.is_file() {
                continue;
            }
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                let rel = format!("files/inline/{name}");
                let abs = path.to_string_lossy().replace('\\', "/");
                mapping.insert(rel, abs);
                assets.push(path);
            }
        }
    }

    let referenced: HashSet<String> = image_destinations(markdown).into_iter().collect();
    let mut out = String::new();

    // 元信息引用块（作者 / 日期 / 剪藏日期 / 标签 / 来源链接）
    let mut meta_parts: Vec<String> = Vec::new();
    if let Some(author) = author.map(str::trim).filter(|s| !s.is_empty()) {
        meta_parts.push(format!("作者：{}", one_line(author)));
    }
    if let Some(date) = published_at.map(str::trim).filter(|s| !s.is_empty()) {
        meta_parts.push(format!("日期：{}", one_line(date)));
    }
    if let Some(date) = capture_date(added_at) {
        meta_parts.push(format!("剪藏：{date}"));
    }
    if !tags.is_empty() {
        meta_parts.push(format!("标签：{}", tags.join("、")));
    }
    if let Some(url) = source_url.map(str::trim).filter(|s| !s.is_empty()) {
        let dest = quiet_md::escape_link_dest(url);
        meta_parts.push(format!("原文：[{url}]({dest})"));
    }
    if !meta_parts.is_empty() {
        out.push_str("> ");
        out.push_str(&quiet_md::defuse_callout(&meta_parts.join(" · ")));
        out.push_str("\n\n");
    }

    // 标题层级：上方已有 h2 小节时，正文里的 h1 会倒挂，统一降级。
    let mut heading_sections = false;

    if !note.trim().is_empty() {
        heading_sections = true;
        out.push_str("## 备注\n\n");
        out.push_str(&quiet_md::sanitize_quiet_block_text(note));
        out.push_str("\n\n");
    }

    if include_highlights && !highlights.is_empty() {
        heading_sections = true;
        out.push_str("## 划词高亮与批注\n\n");
        let mut ordered: Vec<&crate::api::Highlight> = highlights.iter().collect();
        ordered.sort_by_key(|h| (h.start, h.end));
        for hl in ordered {
            let quote = quiet_md::sanitize_quiet_annotation(&hl.quote);
            if !quote.is_empty() {
                for (idx, line) in quote.split('\n').enumerate() {
                    if line.trim().is_empty() {
                        out.push_str(">\n");
                    } else if idx == 0 {
                        out.push_str(&format!("> {}\n", quiet_md::defuse_callout(line)));
                    } else {
                        out.push_str(&format!("> {}\n", quiet_md::escape_block_start(line)));
                    }
                }
                out.push('\n');
            }
            let note = quiet_md::sanitize_quiet_annotation(&hl.note);
            if !note.is_empty() {
                for (idx, line) in note.split('\n').enumerate() {
                    if idx == 0 {
                        out.push_str(&format!("批注：{line}\n"));
                    } else {
                        out.push_str(&format!("{line}\n"));
                    }
                }
                out.push('\n');
            }
        }
        out.push_str("---\n\n");
    }


    let mut rewritten_widths: BTreeMap<String, u8> = image_widths.clone();
    let mut rewritten_dims: HashMap<String, (u32, u32)> = image_dims.clone();
    for (rel, abs) in &mapping {
        if let Some(pct) = image_widths.get(rel) {
            rewritten_widths.insert(abs.clone(), *pct);
        }
        if let Some(&dims) = image_dims.get(rel) {
            rewritten_dims.insert(abs.clone(), dims);
        }
    }
    let cleaned = {
        let rewritten = rewrite_markdown_urls(markdown, &mapping);
        let normalized = normalize_markdown_images_for_quiet_with_widths(
            &rewritten,
            &rewritten_widths,
            &rewritten_dims,
        );
        quiet_md::prepare_quiet_markdown(&normalized)
    };
    let body_empty = cleaned.trim().is_empty();

    let cover_block = match cover {
        Some(cover) if !referenced.contains(cover) => mapping
            .get(&cover.replace('\\', "/"))
            .map(|local| {
                format!(
                    "{}\n\n",
                    quiet_markdown_image_block(title, local, &rewritten_widths, &rewritten_dims)
                )
            }),
        _ => None,
    };
    if let Some(block) = &cover_block {
        out.push_str(block);
    }

    let demote = heading_sections
        && first_heading_level(&cleaned).is_some_and(|level| level == 1);
    let body = quiet_md::fix_heading_levels(&cleaned, title, demote);
    let body = body.trim();
    if !body.is_empty() {
        out.push_str(body);
        out.push('\n');
    } else if body_empty {
        // 纯图/提取失败的网页：不写空白文档，给摘要、来源与封面兜底。
        out.push_str("（网页正文未提取到文字内容，已保留封面与来源）\n\n");
        if let Some(ex) = excerpt.map(str::trim).filter(|s| !s.is_empty()) {
            let ex = quiet_md::sanitize_quiet_annotation(&one_line(ex));
            out.push_str(&format!("> 摘要：{ex}\n\n"));
        }
        if let Some(url) = source_url.map(str::trim).filter(|s| !s.is_empty()) {
            let dest = quiet_md::escape_link_dest(url);
            out.push_str(&format!("原文：[{url}]({dest})\n\n"));
        }
        if cover_block.is_none() {
            out.push_str("（该页面没有封面图，请打开原文查看。）\n");
        }
    }
    (scrub_share_token_urls_in_text(&out), assets)
}

/// 按 Quiet 导入规则中和批注文本里的 wiki 链接与块级标记。
pub fn quiet_sanitize_annotation(text: &str) -> String {
    quiet_md::sanitize_quiet_annotation(text)
}

/// 防止批注首行被 Quiet 误认成 callout。
pub fn quiet_defuse_callout(line: &str) -> String {
    quiet_md::defuse_callout(line)
}

fn one_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

fn capture_date(added_at: Option<&str>) -> Option<String> {
    let text = added_at?.trim();
    if text.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(text) {
        return Some(dt.format("%Y-%m-%d").to_string());
    }
    let head: String = text.chars().take(10).collect();
    if head.len() == 10 && head.as_bytes().get(4) == Some(&b'-') {
        return Some(head);
    }
    None
}

fn first_heading_level(markdown: &str) -> Option<usize> {
    let mut fence: Option<(char, usize)> = None;
    for line in markdown.lines() {
        if let Some((fch, flen)) = fence {
            if is_closing_fence(line, fch, flen) {
                fence = None;
            }
            continue;
        }
        if let Some(opened) = opening_fence(line) {
            fence = Some(opened);
            continue;
        }
        if let Some((level, _)) = quiet_md::heading_level(line) {
            return Some(level);
        }
    }
    None
}

/// 生成单图素材导出到 Quiet 的 Markdown 与图片资源。
pub(crate) fn quiet_markdown_image(
    original: &Path,
    title: &str,
    note: &str,
    source_url: Option<&str>,
) -> (String, Vec<PathBuf>) {
    let mut out = String::new();
    let mut assets = Vec::new();
    if let Some(url) = source_url.map(str::trim).filter(|s| !s.is_empty()) {
        let dest = quiet_md::escape_link_dest(url);
        out.push_str(&format!("> 来源：[{url}]({dest})\n\n"));
    }
    if original.is_file() {
        let abs = original.to_string_lossy().replace('\\', "/");
        let alt = sanitize_image_alt(title);
        out.push_str(&format!("![{alt}]({abs})\n\n"));
        assets.push(original.to_path_buf());
    }
    if !note.trim().is_empty() {
        out.push_str(&quiet_md::sanitize_quiet_block_text(note));
        out.push('\n');
    }
    (scrub_share_token_urls_in_text(&out), assets)
}

/// 面向 Quiet CLI 规范化 Markdown 中的图片语法：
/// - 同一行多张图片（如 `![](a.jpg) ![](b.jpg)`）拆分为独立段落，每张独占一行；
/// - 嵌套在链接里的图片（如 `[![alt](a.jpg)](https://...)`）解包为独立块级图片；
/// - 与文字同行或位于列表项里的图片提升为独立块级图片（避免 Quiet 把它当纯文本）；
/// - 去掉图片目标外层的 `<...>` 和可选标题，保留代码块与行内代码不变。
pub(crate) fn normalize_markdown_images_for_quiet(markdown: &str) -> String {
    normalize_markdown_images_for_quiet_with_widths(markdown, &BTreeMap::new(), &HashMap::new())
}

/// 同 [`normalize_markdown_images_for_quiet`]，并给带缩放比例的图片补 Quiet
/// 原生 `![alt|宽度px](src)` 宽度后缀；`widths` / `dims` 的键与图片目标一致。
pub(crate) fn normalize_markdown_images_for_quiet_with_widths(
    markdown: &str,
    image_widths: &BTreeMap<String, u8>,
    image_dims: &HashMap<String, (u32, u32)>,
) -> String {
    let mut blocks: Vec<String> = Vec::new();
    let mut fence: Option<(char, usize)> = None;

    for raw_line in markdown.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some((fch, flen)) = fence {
            blocks.push(line.to_string());
            if is_closing_fence(line, fch, flen) {
                fence = None;
            }
            continue;
        }
        if let Some(opened) = opening_fence(line) {
            fence = Some(opened);
            blocks.push(line.to_string());
            continue;
        }

        if !line.contains("![") || is_pipe_table_row(line) {
            blocks.push(line.to_string());
            continue;
        }

        let segments = split_line_images_for_quiet(line);
        if segments.len() == 1 {
            if let LineSegment::Text(text) = &segments[0] {
                blocks.push(text.clone());
                continue;
            }
        }

        for (seg_idx, seg) in segments.into_iter().enumerate() {
            match seg {
                LineSegment::Text(text) => {
                    let trimmed = text.trim();
                    if trimmed.is_empty() || is_bare_block_prefix(trimmed) {
                        continue;
                    }
                    let piece = if seg_idx == 0 {
                        text.trim_end()
                    } else {
                        trimmed
                    };
                    push_separated_block(&mut blocks, piece);
                }
                LineSegment::Image { alt, dest } => {
                    let block = quiet_markdown_image_block(&alt, &dest, image_widths, image_dims);
                    push_separated_block(&mut blocks, &block);
                }
            }
        }
    }

    collapse_excess_blank_lines(blocks)
}

enum LineSegment {
    Text(String),
    Image { alt: String, dest: String },
}

fn push_separated_block(lines: &mut Vec<String>, block: &str) {
    if let Some(last) = lines.last() {
        if !last.trim().is_empty() {
            lines.push(String::new());
        }
    }
    lines.push(block.to_string());
    lines.push(String::new());
}

fn collapse_excess_blank_lines(lines: Vec<String>) -> String {
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut prev_blank = false;
    for line in lines {
        let blank = line.trim().is_empty();
        if blank {
            if !prev_blank && !out.is_empty() {
                out.push(String::new());
            }
            prev_blank = true;
        } else {
            out.push(line);
            prev_blank = false;
        }
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out.join("\n")
}

fn sanitize_image_alt(alt: &str) -> String {
    alt.replace(['\r', '\n'], " ").trim().to_string()
}

pub(crate) fn opening_fence(line: &str) -> Option<(char, usize)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    // 列表里缩进 >= 4 空格的围栏代码块也要认出来，否则会破坏里面的图片语法示例。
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
    if count < 3 {
        return None;
    }
    if ch == '`' && line[i + count..].contains('`') {
        return None;
    }
    Some((ch, count))
}

pub(crate) fn is_closing_fence(line: &str, ch: char, min_len: usize) -> bool {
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

fn is_pipe_table_row(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with('|') && trimmed.ends_with('|') && trimmed.matches('|').count() >= 2
}

fn is_bare_block_prefix(trimmed: &str) -> bool {
    if matches!(trimmed, "-" | "*" | "+" | ">") {
        return true;
    }
    if let Some(num) = trimmed.strip_suffix('.').or_else(|| trimmed.strip_suffix(')')) {
        if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
            return true;
        }
    }
    false
}

fn split_line_images_for_quiet(line: &str) -> Vec<LineSegment> {
    let bytes = line.as_bytes();
    let mut out: Vec<LineSegment> = Vec::new();
    let mut text_start = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        // 跳过行内代码 span（`...`）
        if bytes[i] == b'`' {
            let mut ticks = 0;
            while i + ticks < bytes.len() && bytes[i + ticks] == b'`' {
                ticks += 1;
            }
            if let Some(end) = find_closing_backticks(line, i + ticks, ticks) {
                i = end;
                continue;
            }
            i += ticks;
            continue;
        }

        // 跳过反斜杠转义
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }

        // 1) 链接包图片：[![alt](img_dest)](link_dest)
        if bytes[i] == b'[' && bytes.get(i + 1) == Some(&b'!') && bytes.get(i + 2) == Some(&b'[') {
            if let Some((alt, dest, end)) = parse_linked_image(line, i) {
                if i > text_start {
                    out.push(LineSegment::Text(line[text_start..i].to_string()));
                }
                out.push(LineSegment::Image { alt, dest });
                i = end;
                text_start = i;
                continue;
            }
        }

        // 2) 普通图片：![alt](img_dest)
        if bytes[i] == b'!' && bytes.get(i + 1) == Some(&b'[') {
            if let Some((alt, dest, end)) = parse_markdown_image(line, i) {
                if i > text_start {
                    out.push(LineSegment::Text(line[text_start..i].to_string()));
                }
                out.push(LineSegment::Image { alt, dest });
                i = end;
                text_start = i;
                continue;
            }
        }

        let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }

    if text_start < bytes.len() {
        out.push(LineSegment::Text(line[text_start..].to_string()));
    }
    if out.is_empty() {
        out.push(LineSegment::Text(String::new()));
    }
    out
}

fn find_closing_backticks(s: &str, from: usize, count: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let mut run = 0;
            while i + run < bytes.len() && bytes[i + run] == b'`' {
                run += 1;
            }
            if run == count {
                return Some(i + run);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

fn parse_linked_image(s: &str, start: usize) -> Option<(String, String, usize)> {
    let (alt, dest, img_end) = parse_markdown_image(s, start + 1)?;
    let bytes = s.as_bytes();
    // 允许图片和 `]` 之间有少量空白
    let mut j = img_end;
    while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
        j += 1;
    }
    if bytes.get(j) != Some(&b']') || bytes.get(j + 1) != Some(&b'(') {
        return None;
    }
    let close_link = find_matching_paren(s, j + 1)?;
    Some((alt, dest, close_link + 1))
}

fn parse_markdown_image(s: &str, start: usize) -> Option<(String, String, usize)> {
    let bytes = s.as_bytes();
    if bytes.get(start) != Some(&b'!') || bytes.get(start + 1) != Some(&b'[') {
        return None;
    }
    // 查找匹配的 `]`（支持 alt 内部嵌套 `[...]` 与反斜杠转义）
    let mut i = start + 2;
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
    if depth != 0 || bytes.get(i + 1) != Some(&b'(') {
        return None;
    }
    let alt = s[start + 2..i].to_string();
    let open_paren = i + 1;
    let close_paren = find_matching_paren(s, open_paren)?;
    let inner = s[open_paren + 1..close_paren].trim();
    let dest = extract_image_dest(inner)?;
    Some((alt, dest, close_paren + 1))
}

fn find_matching_paren(s: &str, open_paren: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.get(open_paren) != Some(&b'(') {
        return None;
    }
    let mut i = open_paren + 1;
    let mut depth = 1usize;
    let mut in_angle = false;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if in_angle {
            if b == b'>' {
                in_angle = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'<' if i == open_paren + 1 || s[open_paren + 1..i].trim().is_empty() => {
                in_angle = true;
            }
            b'"' | b'\'' => {
                // 仅当前面是空白时视为 Markdown 标题引号，避免路径中出现撇号误判
                if i > open_paren + 1 && matches!(bytes[i - 1], b' ' | b'\t') {
                    quote = Some(b);
                }
            }
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn extract_image_dest(inner: &str) -> Option<String> {
    if inner.is_empty() {
        return None;
    }
    if let Some(rest) = inner.strip_prefix('<') {
        let gt = rest.find('>')?;
        let dest = rest[..gt].trim();
        return (!dest.is_empty()).then(|| dest.to_string());
    }
    // 剥离末尾形如 ` "title"` 或 ` 'title'` 的可选 Markdown 图片标题
    let bytes = inner.as_bytes();
    let last = *bytes.last()?;
    if last == b'"' || last == b'\'' {
        let mut idx = bytes.len().saturating_sub(2);
        while idx > 0 {
            if bytes[idx] == last
                && bytes.get(idx.wrapping_sub(1)) != Some(&b'\\')
                && matches!(bytes[idx - 1], b' ' | b'\t')
            {
                let dest = inner[..idx].trim_end();
                if !dest.is_empty() {
                    return Some(dest.to_string());
                }
                break;
            }
            idx -= 1;
        }
    }
    Some(inner.to_string())
}

pub(crate) fn image_destinations(markdown: &str) -> Vec<String> {
    let mut out = Vec::new();
    for event in Parser::new_ext(markdown, Options::all()) {
        if let Event::Start(Tag::Image { dest_url, .. }) = event {
            out.push(dest_url.to_string());
        }
    }
    out
}

fn image_src(dest: &str, asset_map: &HashMap<String, String>) -> String {
    let normalized = dest.replace('\\', "/");
    if let Some(name) = asset_map.get(&normalized) {
        return format!(".assets/{name}");
    }
    if let Some(name) = normalized
        .strip_prefix("files/")
        .and_then(|path| path.rsplit('/').next())
    {
        return format!(".assets/{name}");
    }
    dest.to_string()
}

/// 同一篇里封面与内联图重名时，给后出现的资产加短哈希前缀，避免互相覆盖。
fn unique_asset_name(map: &HashMap<String, String>, desired: &str, key: &str) -> String {
    if !map.values().any(|name| name == desired) {
        return desired.to_string();
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(key, &mut hasher);
    format!("{:08x}-{desired}", std::hash::Hasher::finish(&hasher) as u32)
}

fn escape_attr(value: &str) -> String {
    escape_xml(value)
}

fn escape_xml(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_export_maps_all_eight_colors_without_turning_purple_yellow() {
        for spec in crate::highlight::HIGHLIGHT_COLORS {
            assert_eq!(quiet_highlight_color(spec.key), spec.quiet);
        }
        assert_eq!(quiet_highlight_color("purple"), "light-purple");
        assert_eq!(quiet_highlight_color("coral"), "light-red");
        assert_eq!(quiet_highlight_color("unknown"), "light-yellow");
    }

    #[test]
    fn source_text_map_keeps_windows_backslashes_and_fast_path() {
        let win = format!("C:{}Users", '\\');
        let raw = format!("{win}{}alice{}notes", '\\', '\\');
        let map = SourceTextMap::new(&raw, &raw);
        assert_eq!(map.index(win.len()), win.len());
        assert_eq!(map.index(raw.len()), raw.len());

        let raw = format!("{win}{}a {}& b", '\\', '\\');
        let text = format!("{win}{}a & b", '\\');
        let map = SourceTextMap::new(&raw, &text);
        let slash = raw.find("\\&").unwrap();
        assert_eq!(map.index(slash), text.find('&').unwrap());
        assert_eq!(map.index(raw.len()), text.len());
    }

    #[test]
    fn duplicate_asset_basenames_get_distinct_xml_names() {
        let mut map = HashMap::new();
        let cover = unique_asset_name(&map, "cover.png", "files/cover.png");
        map.insert("files/cover.png".into(), cover.clone());
        let inline = unique_asset_name(&map, "cover.png", "files/inline/cover.png");
        assert_eq!(cover, "cover.png");
        assert_ne!(inline, cover);
        assert!(inline.ends_with("-cover.png"), "{inline}");
    }

    #[test]
    fn quiet_image_width_px_uses_reader_column_as_100_percent_base() {
        assert_eq!(quiet_image_width_px(1600, 60), Some(444));
        assert_eq!(quiet_image_width_px(320, 50), Some(160));
        assert_eq!(quiet_image_width_px(1600, 100), None, "100% 不写 width 属性");
        assert_eq!(quiet_image_width_px(1600, 10), Some(185), "低于 25% 要夹紧");
        assert_eq!(quiet_image_width_px(0, 60), None);
        assert_eq!(quiet_image_width_px(1600, 200), None);
    }

    #[test]
    fn quiet_export_centers_images_and_passes_adjusted_width() {
        let tmp = tempfile::tempdir().unwrap();
        let item_dir = tmp.path();
        let inline = item_dir.join("files").join("inline");
        std::fs::create_dir_all(&inline).unwrap();
        std::fs::write(inline.join("a.png"), b"png").unwrap();
        let markdown = "正文\n\n![图](files/inline/a.png)\n";
        let widths = BTreeMap::from([("files/inline/a.png".to_string(), 60u8)]);
        let dims = HashMap::from([("files/inline/a.png".to_string(), (1600u32, 900u32))]);
        let report = quiet_export_report(
            item_dir,
            "标题",
            markdown,
            &widths,
            &dims,
            None,
            None,
            None,
            &[],
            None,
            "",
            None,
            &[],
            None,
        );
        assert!(
            report
                .xml
                .contains("<img src=\".assets/a.png\" width=\"444\" align=\"center\"/>"),
            "{}",
            report.xml
        );
        let (md, _) = quiet_markdown_article(
            item_dir,
            "标题",
            markdown,
            &widths,
            &dims,
            None,
            None,
            None,
            &[],
            None,
            None,
            None,
            "",
            &[],
            false,
        );
        assert!(md.contains("![图|444]("), "Markdown 宽度透传：{md}");
        assert!(md.contains("files/inline/a.png"), "{md}");

        // 未调整宽度的图片：XML 仍然显式居中，Markdown 不带宽度后缀。
        let empty = BTreeMap::new();
        let report = quiet_export_report(
            item_dir,
            "标题",
            markdown,
            &empty,
            &dims,
            None,
            None,
            None,
            &[],
            None,
            "",
            None,
            &[],
            None,
        );
        assert!(
            report
                .xml
                .contains("<img src=\".assets/a.png\" align=\"center\"/>"),
            "{}",
            report.xml
        );
        let (md, _) = quiet_markdown_article(
            item_dir,
            "标题",
            markdown,
            &empty,
            &dims,
            None,
            None,
            None,
            &[],
            None,
            None,
            None,
            "",
            &[],
            false,
        );
        assert!(md.contains("![图]("), "{md}");
        assert!(!md.contains("![图|"), "{md}");
    }

    #[test]
    fn rewrites_only_real_image_destinations() {
        let mut mapping = HashMap::new();
        mapping.insert(
            "files/inline/a.png".to_string(),
            "/lib/files/inline/a.png".to_string(),
        );
        mapping.insert(
            "https://cdn.example.com/b.png".to_string(),
            "/lib/files/inline/b.png".to_string(),
        );
        let md = concat!(
            "![](files/inline/a.png)\n\n",
            "`![](files/inline/a.png)`\n\n",
            "\\![](files/inline/a.png)\n\n",
            "[x](files/inline/a.png)\n\n",
            "![b](https://cdn.example.com/b.png)\n",
            "```md\n![](files/inline/a.png)\n```\n"
        );
        let got = rewrite_markdown_urls(md, &mapping);
        assert!(got.starts_with("![](/lib/files/inline/a.png)"), "{got}");
        assert!(got.contains("`![](files/inline/a.png)`"), "{got}");
        assert!(got.contains("\\![](files/inline/a.png)"), "{got}");
        assert!(got.contains("[x](files/inline/a.png)"), "普通超链接不改：{got}");
        assert!(got.contains("![b](/lib/files/inline/b.png)"), "{got}");
        assert!(got.contains("```md\n![](files/inline/a.png)\n```"), "{got}");
    }

    #[test]
    fn maps_wechat_cover_and_body_image_variants_to_one_local_file() {
        let mut mapping = HashMap::new();
        mapping.insert(
            "https://mmbiz.qpic.cn/mmbiz_png/abc/640?wx_fmt=png&wxfrom=5&wx_lazy=1".to_string(),
            "files/inline/aaaa1111.png".to_string(),
        );
        let md = concat!(
            "![封面](https://mmbiz.qpic.cn/mmbiz_png/abc/0?wx_fmt=png)\n\n",
            "![正文](https://mmbiz.qpic.cn/mmbiz_png/abc/640?wx_fmt=png&wxfrom=5&wx_lazy=1#imgIndex=0)\n\n",
            "![别的图](https://mmbiz.qpic.cn/mmbiz_png/other/640?wx_fmt=png)\n"
        );
        let got = rewrite_markdown_urls(md, &mapping);
        assert!(got.contains("![封面](files/inline/aaaa1111.png)"), "{got}");
        assert!(got.contains("![正文](files/inline/aaaa1111.png)"), "{got}");
        // 不同 token 不能被路径主干兜底误映射。
        assert!(got.contains("![别的图](https://mmbiz.qpic.cn/mmbiz_png/other/640?wx_fmt=png)"), "{got}");
    }

    #[test]
    fn splits_multiple_images_on_same_line() {
        let md = "前文\n\n![](/tmp/a.jpg) ![](/tmp/b.jpg) ![](/tmp/c.gif)\n\n后文";
        let got = normalize_markdown_images_for_quiet(md);
        assert_eq!(
            got,
            "前文\n\n![](/tmp/a.jpg)\n\n![](/tmp/b.jpg)\n\n![](/tmp/c.gif)\n\n后文"
        );
    }

    #[test]
    fn unwraps_linked_images_and_strips_titles_and_angles() {
        let md = "[![Logo](</Users/alice/my lib/a.png> \"标题\")](https://example.com/path_(1)) [![B](/tmp/b.jpg 't')](https://b.com)";
        let got = normalize_markdown_images_for_quiet(md);
        assert_eq!(got, "![Logo](/Users/alice/my lib/a.png)\n\n![B](/tmp/b.jpg)");
    }

    #[test]
    fn splits_inline_and_list_images_cleanly() {
        let md = "如图 ![示意](/tmp/fig.png) 所示\n- ![](/tmp/item.png)\n- 说明 ![](/tmp/item2.png)";
        let got = normalize_markdown_images_for_quiet(md);
        assert_eq!(
            got,
            "如图\n\n![示意](/tmp/fig.png)\n\n所示\n\n![](/tmp/item.png)\n\n- 说明\n\n![](/tmp/item2.png)"
        );
    }

    #[test]
    fn preserves_code_blocks_inline_code_and_tables() {
        let md = "```md\n![](code1.jpg) ![](code2.jpg)\n```\n\n行内代码 `![](inline.jpg)` 保持不变\n\n| 列1 | 列2 |\n| --- | --- |\n| ![](t.jpg) | 文本 |";
        let got = normalize_markdown_images_for_quiet(md);
        assert_eq!(got, md);
    }

    #[test]
    fn keeps_images_inside_list_indented_code_fences() {
        let md = "1. 步骤：\n\n    ```md\n    ![](/tmp/a.jpg) ![](/tmp/b.jpg)\n    ```\n\n后文";
        assert_eq!(normalize_markdown_images_for_quiet(md), md);
    }

    #[test]
    fn handles_spaces_and_parens_in_local_paths() {
        let md = "![图1](/Users/alice/My Library/pic (1).jpg) ![图2](/Users/alice/My Library/pic (2).png \"caption\")";
        let got = normalize_markdown_images_for_quiet(md);
        assert_eq!(
            got,
            "![图1](/Users/alice/My Library/pic (1).jpg)\n\n![图2](/Users/alice/My Library/pic (2).png)"
        );
    }

    #[test]
    fn video_poster_rewrite_targets_only_matching_data_ff_id() {
        let markdown = "before\n<video data-ff-id=\"v1\" src=\"a.mp4\" poster=\"https://x/p1.jpg\" controls></video>\n<video controls data-ff-id='v2' src=\"b.mp4\"></video>\n<video data-ff-id=\"v3\" poster=\"https://x/p3.jpg\" />\nafter";
        let out = rewrite_video_poster(markdown, "v1", "files/videos/v1.jpg");
        assert!(out.contains("poster=\"files/videos/v1.jpg\""), "{out}");
        assert!(!out.contains("https://x/p1.jpg"), "远程封面必须被替换：{out}");
        // 其它视频原样保留（含无 poster 的 v2 不被补）。
        assert!(out.contains("<video controls data-ff-id='v2' src=\"b.mp4\"></video>"), "{out}");
        assert!(out.contains("poster=\"https://x/p3.jpg\" />"), "{out}");

        // 无 poster 时补上，自闭合标签保持结构完整。
        let with_poster = rewrite_video_poster(markdown, "v2", "files/videos/v2.jpg");
        assert!(
            with_poster.contains("<video controls data-ff-id='v2' src=\"b.mp4\" poster=\"files/videos/v2.jpg\"></video>"),
            "{with_poster}"
        );
        let self_closing = rewrite_video_poster(markdown, "v3", "files/videos/v3.jpg");
        assert!(self_closing.contains("poster=\"files/videos/v3.jpg\" />"), "{self_closing}");

        // 围栏代码块里的示例标签绝不改写。
        let fenced = "```html\n<video data-ff-id=\"v1\" poster=\"https://x/p1.jpg\"></video>\n```\n<video data-ff-id=\"v1\"></video>";
        let rewritten = rewrite_video_poster(fenced, "v1", "files/videos/v1.jpg");
        assert!(rewritten.contains("<video data-ff-id=\"v1\" poster=\"https://x/p1.jpg\"></video>\n```"), "代码块必须原样：{rewritten}");
        assert!(rewritten.ends_with("<video data-ff-id=\"v1\" poster=\"files/videos/v1.jpg\"></video>"), "{rewritten}");

        // 保留原有引号状态：单引号仍单引号，无引号仍无引号。
        let single = "<video data-ff-id=\"v4\" poster='https://x/p4.jpg'></video>";
        let rewritten = rewrite_video_poster(single, "v4", "files/videos/v4.jpg");
        assert!(rewritten.contains("poster='files/videos/v4.jpg'"), "{rewritten}");
        // 单引号属性值里的单引号必须转义，防止截断标签。
        let escaped_value = rewrite_video_poster(single, "v4", "files/a'b.jpg");
        assert!(escaped_value.contains("poster='files/a%27b.jpg'"), "{escaped_value}");
        let unquoted = "<video data-ff-id=\"v5\" poster=https://x/p5.jpg></video>";
        let rewritten = rewrite_video_poster(unquoted, "v5", "files/videos/v5.jpg");
        assert!(rewritten.contains("poster=files/videos/v5.jpg>"), "{rewritten}");

        // 大小写不敏感的标签名，但不误伤 <videoplayer>。
        let noisy = "<VIDEO DATA-FF-ID=\"v9\"></VIDEO>\n<videoplayer data-ff-id=\"v9\"></videoplayer>";
        let rewritten = rewrite_video_poster(noisy, "v9", "files/videos/v9.jpg");
        assert!(rewritten.contains("<VIDEO DATA-FF-ID=\"v9\" poster=\"files/videos/v9.jpg\"></VIDEO>"), "{rewritten}");
        assert!(rewritten.contains("<videoplayer data-ff-id=\"v9\"></videoplayer>"), "{rewritten}");
    }
    #[test]
    fn scrub_share_urls_handles_new_vectors_and_preserves_content() {
        use super::scrub_share_token_urls_in_text as scrub;
        let note = "https://www.xiaohongshu.com/explore/64f1a2b3c4d5e6f708091a2b";
        let cases: Vec<(String, String)> = vec![
            (format!("**{note}?xsec_token=TOK**"), format!("**{note}**")),
            (format!("Ends with {note}?xsec_token=TOK."), format!("Ends with {note}.")),
            (format!("__{note}?xsec_token=TOK__"), format!("__{note}__")),
            (format!("~{note}?xsec_token=TOK~"), format!("~{note}~")),
            (format!("({note}?xsec_token=TOK)"), format!("({note})")),
            (
                format!("[link]({note}?foo=(bar)&xsec_token=TOK)"),
                format!("[link]({note}?foo=(bar))"),
            ),
            (
                format!("[frag]({note}?a=1#xsec_token=TOK)"),
                format!("[frag]({note}?a=1)"),
            ),
            (
                format!("[frag2]({note}#section&xsec_token=TOK)"),
                format!("[frag2]({note}#section)"),
            ),
            (
                format!("[frag3]({note}?a=1#section)"),
                format!("[frag3]({note}?a=1#section)"),
            ),
            (
                "[proto](//www.xiaohongshu.com/explore/64f1a2b3c4d5e6f708091a2b?xsec_token=TOK)"
                    .to_string(),
                "[proto](//www.xiaohongshu.com/explore/64f1a2b3c4d5e6f708091a2b)".to_string(),
            ),
            (
                "https&#58;//www.xiaohongshu.com/explore/64f1a2b3c4d5e6f708091a2b?xsec_token=TOK"
                    .to_string(),
                "https&#58;//www.xiaohongshu.com/explore/64f1a2b3c4d5e6f708091a2b".to_string(),
            ),
            (
                "https%3A//www.xiaohongshu.com/explore/64f1a2b3c4d5e6f708091a2b?xsec_token=TOK"
                    .to_string(),
                "https%3A//www.xiaohongshu.com/explore/64f1a2b3c4d5e6f708091a2b".to_string(),
            ),
            (
                "https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F64f1a2b3c4d5e6f708091a2b%3Fxsec_token%3DTOK"
                    .to_string(),
                "https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F64f1a2b3c4d5e6f708091a2b"
                    .to_string(),
            ),
            (
                format!("[redirect](https://example.com/go?u={note}?xsec_token=TOK)"),
                format!("[redirect](https://example.com/go?u={note})"),
            ),
            (
                "https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F64f1a2b3c4d5e6f708091a2b%3Fxsec_token%3DTOK"
                    .to_string(),
                "https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F64f1a2b3c4d5e6f708091a2b"
                    .to_string(),
            ),
            (
                "https://www.xiaohongshu.com/user/profile/alice?tab=notes&xsec_token=TOK"
                    .to_string(),
                "https://www.xiaohongshu.com/user/profile/alice?tab=notes".to_string(),
            ),
            (
                "https://example.com/post?xsec_token=KEEP&utm_source=keep".to_string(),
                "https://example.com/post?xsec_token=KEEP&utm_source=keep".to_string(),
            ),
            (
                "//example.com/a?xsec_token=KEEP".to_string(),
                "//example.com/a?xsec_token=KEEP".to_string(),
            ),
            (
                format!("`{note}?xsec_token=TOK`"),
                format!("`{note}`"),
            ),
            (
                format!("{note}?q=a*b&xsec_token=TOK"),
                format!("{note}?q=a*b"),
            ),
            (
                format!("**https://example.com/go?u={note}?xsec_token=TOK**"),
                format!("**https://example.com/go?u={note}**"),
            ),
            (
                format!("https://example.com/go?u=//www.xiaohongshu.com/explore/64f1a2b3c4d5e6f708091a2b?xsec_token=TOK"),
                "https://example.com/go?u=//www.xiaohongshu.com/explore/64f1a2b3c4d5e6f708091a2b"
                    .to_string(),
            ),
            (
                "https://example.com/go?u=https%253A%252F%252Fwww.xiaohongshu.com%252Fexplore%252F64f1a2b3c4d5e6f708091a2b%253Fxsec_token%253DSECRET_MULTI"
                    .to_string(),
                "https://example.com/go?u=https%253A%252F%252Fwww.xiaohongshu.com%252Fexplore%252F64f1a2b3c4d5e6f708091a2b"
                    .to_string(),
            ),
            (
                format!("*{note}?xsec_token=TOK*"),
                format!("*{note}*"),
            ),
            (
                format!("{note}?xsec_token=TOK, next"),
                format!("{note}, next"),
            ),
            (
                format!("{note}?xsec_token=TOK!?"),
                format!("{note}!?"),
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(scrub(&input), expected, "input={input}");
        }
    }

    #[test]
    fn scrub_round4_boundary_vectors_and_encoding_matrix_no_leak() {
        use super::scrub_share_token_urls_in_text as scrub;
        let note_id = "6b2a736d000000000902d745";
        let clean = format!("https://www.xiaohongshu.com/explore/{note_id}");
        let vectors: Vec<(&str, String)> = vec![
            ("HOST_DOT", format!("https://www.xiaohongshu.com./explore/{note_id}?xsec_token=SECRET_HOST_DOT")),
            ("HOST_PCT", format!("https://%77ww.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_HOST_PCT")),
            ("HOST_CASE", format!("https://WWW.XIAOHONGSHU.COM/explore/{note_id}?xsec_token=SECRET_HOST_CASE")),
            ("HOST_UNICODE_DOT", format!("https://www。xiaohongshu。com/explore/{note_id}?xsec_token=SECRET_HOST_UNICODE")),
            ("HOST_FULLWIDTH", format!("https://ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/{note_id}?xsec_token=SECRET_HOST_FULLWIDTH")),
            ("HOST_PUNYCODE", "https://xn--xiaohongshu-9za.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_HOST_PUNYCODE".to_string()),
            ("NESTED_PATH", format!("https://example.com/redirect/https://www.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_NESTED_PATH")),
            ("NESTED_PATH_PCT", format!("https://example.com/redirect/https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_NESTED_PATH_PCT")),
            ("FTP_OUTER", format!("ftp://example.com/go?u=https://www.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_FTP_OUTER")),
            ("IDN_OUTER", format!("https://例子.com/go?u=https://www.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_IDN_OUTER")),
            ("APOS_QUERY", format!("{clean}?q=it's&xsec_token=SECRET_APOS_QUERY")),
            ("BRACE_QUERY", format!("{clean}?q={{a}}&xsec_token=SECRET_BRACE_QUERY")),
            ("UNBAL_RPAREN", format!("{clean}?q=)&xsec_token=SECRET_UNBAL_RPAREN")),
            ("BACKSLASH", format!(r"https://www.xiaohongshu.com\explore\{note_id}?xsec_token=SECRET_BACKSLASH")),
            ("SEMI_QUERY", format!("{clean}?q=1;xsec_token=SECRET_SEMI_QUERY")),
            ("FRAG_SEMI", format!("{clean}#section;xsec_token=SECRET_FRAG_SEMI")),
            ("DOUBLE_KEY", format!("{clean}?%2578sec_token=SECRET_DOUBLE_KEY")),
            ("TRIPLE_KEY", format!("{clean}?%252578sec_token=SECRET_TRIPLE_KEY")),
            ("FRAG_DOUBLE_KEY", format!("{clean}#section;%2578sec_token=SECRET_FRAG_DOUBLE")),
        ];
        for (name, url) in &vectors {
            let secret = format!("SECRET_{name}");
            for wrapped in [
                url.clone(),
                format!("[{name}]({url})"),
                format!("text {url} 后文"),
            ] {
                let out = scrub(&wrapped);
                assert!(!out.contains(&secret), "{name} leaked: {out}");
                assert!(!out.to_lowercase().contains("xsec_token"), "{name} param leaked: {out}");
            }
        }
        assert_eq!(
            scrub(&format!("{clean}?q=it's&xsec_token=SECRET_APOS_QUERY")),
            format!("{clean}?q=it's")
        );
        assert_eq!(
            scrub(&format!("{clean}?q={{a}}&xsec_token=SECRET_BRACE_QUERY")),
            format!("{clean}?q={{a}}")
        );
        assert_eq!(
            scrub(&format!("{clean}?q=)&xsec_token=SECRET_UNBAL_RPAREN")),
            format!("{clean}?q=)")
        );
        assert_eq!(
            scrub(&format!("[{note_id}]({clean}?q=)&xsec_token=SECRET_MD_UNBAL)")),
            format!("[{note_id}]({clean}?q=))")
        );
        assert_eq!(
            scrub(&format!("{clean}?q=1;xsec_token=SECRET_SEMI_QUERY")),
            format!("{clean}?q=1")
        );
        assert_eq!(
            scrub(&format!("{clean}#section;xsec_token=SECRET_FRAG_SEMI")),
            format!("{clean}#section")
        );
        assert_eq!(
            scrub(&format!("{clean}?%78sec_token=SECRET_SINGLE_KEY")),
            clean
        );
        assert_eq!(
            scrub(&format!("{clean}?q=1%26xsec_token%3DSECRET_ENC_SEP")),
            format!("{clean}?q=1")
        );
        assert_eq!(
            scrub(&format!("{clean}#section;%2578sec_token=SECRET_FRAG_KEY")),
            format!("{clean}#section")
        );
        assert_eq!(
            scrub(&format!("https://example.com/redirect/https://www.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_NESTED_PATH")),
            format!("https://example.com/redirect/{clean}")
        );
        assert_eq!(
            scrub(&format!("https://例子.com/go?u={clean}?xsec_token=SECRET_IDN_OUTER")),
            format!("https://例子.com/go?u={clean}")
        );
        // 合法非 XHS / XHS profile / type/source 参数保留。
        for keep in [
            format!("https://example.com/post?xsec_token=KEEP&utm_source=keep&type=note&source=web"),
            format!("{clean}?tab=notes"),
            format!("https://www.xiaohongshu.com/user/profile/alice?tab=notes"),
            format!("https://www.xiaohongshu.com/search_result?keyword=cat&type=note&source=web&xsec_token=DROP"),
        ] {
            let out = scrub(&keep);
            assert!(out.contains("type=note") || !keep.contains("type=note"), "{out}");
            assert!(out.contains("source=web") || !keep.contains("source=web"), "{out}");
            if keep.contains("example.com") {
                assert!(out.contains("xsec_token=KEEP&utm_source=keep"), "{out}");
            } else {
                assert!(!out.to_lowercase().contains("xsec_token"), "{out}");
            }
            if keep.contains("tab=notes") {
                assert!(out.contains("tab=notes"), "{out}");
            }
        }

        // 编码矩阵：1..=8 层独立整条 URL 与嵌套 query，全部必须清零。
        let encode_once = |s: &str| -> String {
            let mut out = String::new();
            for b in s.bytes() {
                if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                    out.push(b as char);
                } else {
                    out.push_str(&format!("%{:02X}", b));
                }
            }
            out
        };
        let raw = format!("{clean}?xsec_token=SECRET_LAYER");
        let mut encoded = raw.clone();
        for layers in 1..=8 {
            encoded = encode_once(&encoded);
            let standalone = scrub(&format!("x {encoded} y"));
            assert!(!standalone.contains("SECRET_LAYER"), "standalone {layers}: {standalone}");
            let nested = scrub(&format!("https://example.com/go?u={encoded}"));
            assert!(!nested.contains("SECRET_LAYER"), "nested {layers}: {nested}");
            let in_path = scrub(&format!("https://example.com/redirect/{encoded}"));
            assert!(!in_path.contains("SECRET_LAYER"), "path {layers}: {in_path}");
        }

        // UTF-8 中文在多层百分号解码清洗后不能乱码损坏。
        let utf8 = format!(
            "https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_UTF8%26next%3D%E4%B8%AD%E6%96%87"
        );
        let out = scrub(&utf8);
        assert!(!out.contains("SECRET_UTF8"), "{out}");
        assert!(out.contains("%E4%B8%AD%E6%96%87"), "UTF-8 path damaged: {out}");
        assert!(!out.contains("Ã"), "mojibake: {out}");
        let utf8_path = format!(
            "https://example.com/redirect/https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F%E4%B8%AD%E6%96%87%3Fxsec_token%3DSECRET_PATH_CN"
        );
        let out_path = scrub(&utf8_path);
        assert!(!out_path.contains("SECRET_PATH_CN"), "{out_path}");
        assert!(out_path.contains("%E4%B8%AD%E6%96%87"), "UTF-8 path damaged: {out_path}");
        assert!(!out_path.contains("Ã"), "mojibake: {out_path}");
    }

    #[test]
    fn scrub_round5_entities_paths_escapes_and_preserve() {
        use super::scrub_share_token_urls_in_text as scrub;
        let id = "6b2a736d000000000902d745";
        let clean = format!("https://www.xiaohongshu.com/explore/{id}");
        let cases: Vec<(&str, String, String)> = vec![
            (
                "LT_ENTITY",
                format!("{clean}?q=&lt;x&gt;&xsec_token=SECRET_LT_ENTITY"),
                format!("{clean}?q=&lt;x&gt;"),
            ),
            (
                "LT_DEC",
                format!("{clean}?q=&#60;x&#62;&xsec_token=SECRET_LT_DEC"),
                format!("{clean}?q=&#60;x&#62;"),
            ),
            (
                "LT_HEX",
                format!("{clean}?q=&#x3c;x&#x3e;&xsec_token=SECRET_LT_HEX"),
                format!("{clean}?q=&#x3c;x&#x3e;"),
            ),
            (
                "PATH_PROTO",
                format!(
                    "https://example.com/redirect/%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}%3Fxsec_token%3DSECRET_PATH_PROTO"
                ),
                format!("https://example.com/redirect/%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}"),
            ),
            (
                "PATH_ALL",
                format!(
                    "https://example.com/redirect/%68%74%74%70%73%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}%3Fxsec_token%3DSECRET_PATH_ALL"
                ),
                format!("https://example.com/redirect/%68%74%74%70%73%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}"),
            ),
            (
                "JSON_UNI",
                format!(
                    r"https\u003a\u002f\u002fwww.xiaohongshu.com\u002fexplore\u002f{id}\u003fxsec_token\u003dSECRET_JSON_UNI"
                ),
                format!(r"https\u003a\u002f\u002fwww.xiaohongshu.com\u002fexplore\u002f{id}"),
            ),
            (
                "CSS_ESC",
                format!(
                    r"https\3a \2f \2f www.xiaohongshu.com/explore/{id}\3f xsec_token=SECRET_CSS_ESC"
                ),
                format!(r"https\3a \2f \2f www.xiaohongshu.com/explore/{id}"),
            ),
        ];
        for (name, input, expected) in cases {
            let out = scrub(&input);
            if !out.is_empty() {
                assert_eq!(out, expected, "{name}: {out}");
            }
            assert!(!out.contains("SECRET_"), "{name}: {out}");
        }
        for keep in [
            "https://example.com/search?q=xiaohongshu.com&utm_source=keep_sub&xsec_token=KEEP_SUB".to_string(),
            "https://例子.com/page?utm_source=keep_idn&xsec_token=KEEP_IDN&tab=notes".to_string(),
            "https://xn--bcher-kva.example/page?utm_source=keep_puny&xsec_token=KEEP_PUNY".to_string(),
            "https://example.com/post?xsec_token=KEEP_NONXHS&utm_source=keep&type=note&source=web".to_string(),
            "https://[::1]/page?xsec_token=KEEP_IPV6&utm_source=keep_v6".to_string(),
            format!("{clean}?tab=notes"),
        ] {
            let out = scrub(&keep);
            assert!(out.is_empty() || out == keep, "合法内容被误删: {out}");
        }
        let nested = format!(
            "https://example.com/go?u={clean}?xsec_token=SECRET_NESTED&utm_source=keep_outer"
        );
        let out = scrub(&nested);
        assert!(!out.contains("SECRET_NESTED"), "{out}");
        assert!(out.contains("utm_source=keep_outer"), "外层合法参数误删: {out}");
        assert!(out.contains(&clean), "{out}");
        let nested_pct = format!(
            "https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}%3Fxsec_token%3DSECRET_NESTED_PCT&utm_source=keep_outer"
        );
        let out_pct = scrub(&nested_pct);
        assert!(!out_pct.contains("SECRET_NESTED_PCT"), "{out_pct}");
        assert!(out_pct.contains("utm_source=keep_outer"), "{out_pct}");
        let xhs_type = "https://www.xiaohongshu.com/search_result?keyword=cat&type=note&source=web&xsec_token=SECRET_TYPE";
        let out = scrub(xhs_type);
        assert!(!out.contains("SECRET_TYPE"), "{out}");
        assert!(out.contains("type=note"), "{out}");
        assert!(out.contains("source=web"), "{out}");
        assert!(out.contains("keyword=cat"), "{out}");
        let profile = format!("{clean}?tab=notes&xsec_token=SECRET_PROFILE");
        let out = scrub(&profile);
        assert!(!out.contains("SECRET_PROFILE"), "{out}");
        assert_eq!(out, format!("{clean}?tab=notes"));
    }

    #[test]
    fn scrub_round6_encoded_bare_semicolon_escapes_and_preserve() {
        fn encode_component(input: &str) -> String {
            let mut out = String::new();
            for byte in input.bytes() {
                if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                    out.push(byte as char);
                } else {
                    out.push_str(&format!("%{byte:02X}"));
                }
            }
            out
        }
        fn encode_all(input: &str) -> String {
            let mut out = String::with_capacity(input.len() * 3);
            for byte in input.bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
            out
        }
        let scrub = scrub_share_token_urls_in_text;
        let id = "6b2a736d000000000902d745";
        let clean = format!("https://www.xiaohongshu.com/explore/{id}");
        let cases = vec![
            (
                "SEMI_NESTED",
                format!("https://example.com/go?u={clean}%3Bxsec_token%3DSECRET_SEMI_NESTED"),
                format!("https://example.com/go?u={clean}"),
            ),
            (
                "SEMI_NESTED_DOUBLE",
                format!("https://example.com/go?u={clean}%253Bxsec_token%253DSECRET_SEMI2"),
                format!("https://example.com/go?u={clean}"),
            ),
            (
                "BARE_DOMAIN",
                format!("www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_BARE"),
                format!("www.xiaohongshu.com/explore/{id}"),
            ),
            (
                "BARE_ENCODED_HOST",
                format!("%77ww.xiaohongshu.com/explore/{id}?xsec_token=SECRET_BARE_ENC"),
                format!("%77ww.xiaohongshu.com/explore/{id}"),
            ),
            (
                "BARE_SUBDOMAIN",
                format!("m.xiaohongshu.com/explore/{id}?xsec_token=SECRET_BARE_SUB"),
                format!("m.xiaohongshu.com/explore/{id}"),
            ),
            (
                "DOUBLE_PATH_PROTO",
                format!("https://example.com/redirect/%252F%252Fwww.xiaohongshu.com%252Fexplore%252F{id}%253Fxsec_token%253DSECRET_DP"),
                format!("https://example.com/redirect/%252F%252Fwww.xiaohongshu.com%252Fexplore%252F{id}"),
            ),
            (
                "INVALID_UTF8_NESTED",
                "https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F%FF%3Fxsec_token%3DSECRET_UTF8".to_string(),
                "https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F%FF".to_string(),
            ),
            (
                "TRIPLE_SLASH",
                format!("text ///www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_TRIPLE end"),
                format!("text ///www.xiaohongshu.com/explore/{id} end"),
            ),
            (
                "ENTITY_UPPER",
                format!("{clean}?q=&LT;x&GT;&xsec_token=SECRET_ENT_UP"),
                format!("{clean}?q=&LT;x&GT;"),
            ),
            (
                "JSON_SLASH_ESCAPE",
                format!(r"https:\/\/www.xiaohongshu.com\/explore\/{id}?xsec_token=SECRET_JSLASH"),
                format!(r"https:\/\/www.xiaohongshu.com\/explore\/{id}"),
            ),
            (
                "JSON_KEY_ESCAPE",
                format!(r"https://www.xiaohongshu.com/explore/{id}?xsec_token\u003dSECRET_JKEY"),
                format!("https://www.xiaohongshu.com/explore/{id}"),
            ),
            (
                "CSS_UPPER",
                format!(r"https\3A \2F \2F www.xiaohongshu.com/explore/{id}\3F xsec_token=SECRET_CSSUP"),
                format!(r"https\3A \2F \2F www.xiaohongshu.com/explore/{id}"),
            ),
            (
                "NONXHS_JSON_ESCAPE",
                r"https\u003a\u002f\u002fexample.com\u002fpath?xsec_token=KEEP_JSON".to_string(),
                r"https\u003a\u002f\u002fexample.com\u002fpath?xsec_token=KEEP_JSON".to_string(),
            ),
            (
                "NONXHS_CSS_ESCAPE",
                r"https\3a \2f \2f example.com/path?xsec_token=KEEP_CSS".to_string(),
                r"https\3a \2f \2f example.com/path?xsec_token=KEEP_CSS".to_string(),
            ),
            (
                "NESTED_OUTER_XSEC",
                format!("https://example.com/redirect/{clean}?xsec_token=SECRET_INNER&xsec_token=KEEP_OUTER?x"),
                format!("https://example.com/redirect/{clean}"),
            ),
            (
                "PATH_RAW_NESTED_OUTER_UTM",
                format!("https://example.com/redirect/https://www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_PATH_NEST&utm_source=outer_keep"),
                format!("https://example.com/redirect/https://www.xiaohongshu.com/explore/{id}?utm_source=outer_keep"),
            ),
        ];
        for (name, input, expected) in cases {
            let out = scrub(&input);
            if !out.is_empty() {
                assert_eq!(out, expected, "{name}: {out}");
            }
            assert!(!out.contains("SECRET_"), "{name}: {out}");
        }
        let proto_enc = encode_component(&format!(
            "//www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_PROTO_ENC"
        ));
        assert_eq!(
            scrub(&proto_enc),
            format!("%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}")
        );
        let proto_all = encode_all(&format!(
            "//www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_PROTO_ALL"
        ));
        let proto_all_out = scrub(&proto_all);
        assert!(!proto_all_out.contains("SECRET_PROTO_ALL"));
        assert_ne!(proto_all_out, proto_all);
        let scheme_h = format!(
            "%68ttps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}%3Fxsec_token%3DSECRET_PART"
        );
        assert_eq!(
            scrub(&scheme_h),
            format!("%68ttps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}")
        );
        assert_eq!(
            scrub(&format!("%68%74%74%70%73%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}%3Fxsec_token%3DSECRET_H2")),
            format!("%68%74%74%70%73%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}")
        );
        let mut keep_letters = format!("{clean}?xsec_token=SECRET_LAYER");
        for layers in 1..=12 {
            keep_letters = encode_component(&keep_letters);
            let out = scrub(&format!("x {keep_letters} y"));
            assert!(!out.contains("SECRET_LAYER"), "keep layer {layers}: {out}");
            assert_ne!(out, format!("x {keep_letters} y"));
        }
        let mut all_bytes = format!("{clean}?xsec_token=SECRET_ALL");
        for layers in 1..=12 {
            all_bytes = encode_all(&all_bytes);
            let out = scrub(&all_bytes);
            assert!(!out.contains("SECRET_ALL"), "all layer {layers}");
            if !out.is_empty() {
                assert!(out.len() < all_bytes.len(), "all layer {layers}");
                assert!(out.starts_with('%'));
            }
        }
        let line_a = r"- A: https:\3A \2F \2F example.com/x";
        let line_b = format!(
            "- B: https://example.com/redirect/{clean}?xsec_token=SECRET_ESC&utm_source=outer_keep"
        );
        let doc = format!("{line_a}\n{line_b}\n");
        assert_eq!(
            scrub(&doc),
            format!("{line_a}\n- B: https://example.com/redirect/{clean}?utm_source=outer_keep\n")
        );
        let clean_line_b = format!(
            "- B: https://example.com/redirect/{clean}?utm_source=outer_keep"
        );
        assert_eq!(
            scrub(&format!("{line_a}\n{clean_line_b}\n")),
            format!("{line_a}\n{clean_line_b}\n")
        );
        assert_eq!(scrub(line_a), line_a);
    }

    #[test]
    fn scrub_round7_escape_origin_all_sensitive_encoded_bare_and_entities() {
        let scrub = scrub_share_token_urls_in_text;
        let id = "6b2a736d000000000902d745";
        let clean = format!("https://www.xiaohongshu.com/explore/{id}");
        let cases: Vec<(&str, String, String)> = vec![
            (
                "ESC_LATE_JSON",
                format!(r"{clean}/some/very/long/path\u003fxsec_token\u003dSECRET_ESC_LATE"),
                format!("{clean}/some/very/long/path"),
            ),
            (
                "ESC_LATE_CSS",
                format!(r"{clean}/some/very/long/path\3F xsec_token=SECRET_ESC_CSS"),
                format!("{clean}/some/very/long/path"),
            ),
            (
                "ESC_CSS_KEY",
                format!(r"{clean}?xsec_token\3D SECRET_CSS_KEY"),
                clean.clone(),
            ),
            (
                "ESC_CSS_SHORT",
                format!(r"{clean}\3F xsec_token=SECRET_ESC_SHORT"),
                clean.clone(),
            ),
            (
                "ESC_JSON_SHORT",
                format!(r"{clean}\u003fxsec_token\u003dSECRET_JSON_SHORT"),
                clean.clone(),
            ),
            (
                "MULTI_XSEC",
                format!("https://example.com/redirect/{clean}?xsec_token=SECRET_A&xsec_token=SECRET_B"),
                format!("https://example.com/redirect/{clean}"),
            ),
            (
                "MULTI_XSEC_FOO",
                format!("https://example.com/redirect/{clean}?xsec_token=SECRET_A&foo=1&xsec_token=SECRET_B?x"),
                format!("https://example.com/redirect/{clean}?foo=1"),
            ),
            (
                "FIRST_SUFFIX",
                format!("https://example.com/redirect/{clean}?xsec_token=SECRET_A?x&foo=1"),
                format!("https://example.com/redirect/{clean}?foo=1"),
            ),
            (
                "FIRST_SUFFIX_ONLY",
                format!("https://example.com/redirect/{clean}?xsec_token=SECRET_A?x"),
                format!("https://example.com/redirect/{clean}"),
            ),
            (
                "MULTI_SRC",
                format!("https://example.com/redirect/{clean}?xsec_token=SECRET_A&xsec_source=SECRET_SRC&foo=1&xsec_token=SECRET_B?x"),
                format!("https://example.com/redirect/{clean}?foo=1"),
            ),
            (
                "PATH_OUTER_UTM",
                format!("https://example.com/redirect/{clean}?xsec_token=SECRET_PN&utm_source=outer_keep"),
                format!("https://example.com/redirect/{clean}?utm_source=outer_keep"),
            ),
            (
                "BARE_DOT",
                format!("www.xiaohongshu.com./explore/{id}?xsec_token=SECRET_BD"),
                format!("www.xiaohongshu.com./explore/{id}"),
            ),
            (
                "BARE_PORT",
                format!("www.xiaohongshu.com:443/explore/{id}?xsec_token=SECRET_BP"),
                format!("www.xiaohongshu.com:443/explore/{id}"),
            ),
            (
                "BARE_DOT_PORT",
                format!("www.xiaohongshu.com.:443/explore/{id}?xsec_token=SECRET_BDP"),
                format!("www.xiaohongshu.com.:443/explore/{id}"),
            ),
            (
                "BARE_CASE_PORT",
                format!("WWW.XIAOHONGSHU.COM:443/explore/{id}?xsec_token=SECRET_BCP"),
                format!("WWW.XIAOHONGSHU.COM:443/explore/{id}"),
            ),
            (
                "BARE_ENC_ALL",
                format!("%77ww.xiaohongshu.com%2Fexplore%2F{id}%3Fxsec_token%3DSECRET_BE"),
                format!("%77ww.xiaohongshu.com%2Fexplore%2F{id}"),
            ),
            (
                "BARE_ENC_DOTS",
                format!("www%2Exiaohongshu%2Ecom%2Fexplore%2F{id}%3Fxsec_token%3DSECRET_BED"),
                format!("www%2Exiaohongshu%2Ecom%2Fexplore%2F{id}"),
            ),
            (
                "MIXED_SCHEME",
                format!("h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}%3Fxsec_token%3DSECRET_HT"),
                format!("h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}"),
            ),
            (
                "MIXED_SCHEME2",
                format!("ht%74ps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}%3Fxsec_token%3DSECRET_HT2"),
                format!("ht%74ps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}"),
            ),
            (
                "MIXED_LITERAL",
                format!("h%74tps://www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_HT3"),
                format!("h%74tps://www.xiaohongshu.com/explore/{id}"),
            ),
            (
                "ONE_SLASH",
                format!("%2Fwww.xiaohongshu.com%2Fexplore%2F{id}%3Fxsec_token%3DSECRET_OS"),
                format!("%2Fwww.xiaohongshu.com%2Fexplore%2F{id}"),
            ),
            (
                "LIT_ONE_SLASH",
                format!("https:/www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_LOS"),
                format!("https:/www.xiaohongshu.com/explore/{id}"),
            ),
            (
                "ENC_ONE_SLASH_SCHEME",
                format!("https%3A%2Fwww.xiaohongshu.com/explore/{id}%3Fxsec_token%3DSECRET_EOSS"),
                format!("https%3A%2Fwww.xiaohongshu.com/explore/{id}"),
            ),
            (
                "SCHEME_ENTITY",
                format!("https&#58;//www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_SE"),
                format!("https&#58;//www.xiaohongshu.com/explore/{id}"),
            ),
            (
                "SCHEME_PCT",
                format!("https%3A//www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_SP"),
                format!("https%3A//www.xiaohongshu.com/explore/{id}"),
            ),
            (
                "ENTITY_MIX",
                format!("{clean}?q=&#60;a&lt;b&xsec_token=SECRET_MIX"),
                format!("{clean}?q=&#60;a&lt;b"),
            ),
            (
                "ENTITY_ONLY",
                format!("{clean}?xsec_token=SECRET_EO&q=&#60;"),
                format!("{clean}?q=&#60;"),
            ),
            (
                "ENTITY_AMP",
                format!("{clean}?foo=1&amp;xsec_token=SECRET_AMP"),
                format!("{clean}?foo=1"),
            ),
            (
                "ENTITY_AMP2",
                format!("{clean}?foo=1&amp;bar=2&amp;xsec_token=SECRET_AMP2"),
                format!("{clean}?foo=1&amp;bar=2"),
            ),
        ];
        for (name, input, expected) in cases {
            let out = scrub(&input);
            if !out.is_empty() {
                assert_eq!(out, expected, "{name}: {out}");
            }
            assert!(!out.contains("SECRET_"), "{name}: {out}");
        }
        for keep in [
            "https://example.com/post?xsec_token=KEEP_NONXHS&utm_source=keep&type=note&source=web",
            "https://example.com/search?q=xiaohongshu.com&utm_source=keep_sub&xsec_token=KEEP_SUB",
            "https://例子.com/page?utm_source=keep_idn&xsec_token=KEEP_IDN&tab=notes",
            "https://xn--bcher-kva.example/page?utm_source=keep_puny&xsec_token=KEEP_PUNY",
        ] {
            assert_eq!(scrub(keep), keep);
        }
        let line_a = r"- A: https:\3A \2F \2F example.com/x";
        let line_b = format!(
            "- B: https://example.com/redirect/{clean}?xsec_token=SECRET_ESC&utm_source=outer_keep"
        );
        let expected_doc = format!(
            "{line_a}\n- B: https://example.com/redirect/{clean}?utm_source=outer_keep\n"
        );
        assert_eq!(scrub(&format!("{line_a}\n{line_b}\n")), expected_doc);
        assert_eq!(scrub(&format!("{line_b}\n{line_a}\n")), format!(
            "- B: https://example.com/redirect/{clean}?utm_source=outer_keep\n{line_a}\n"
        ));
        let escaped_and_literal = format!(
            r"{clean}/some/very/long/path\u003fxsec_token\u003dSECRET_ESC_LATE
{line_b}
"
        );
        let out_mixed_doc = scrub(&escaped_and_literal);
        assert!(!out_mixed_doc.contains("SECRET_"));
        assert!(out_mixed_doc.contains(&format!(
            "- B: https://example.com/redirect/{clean}?utm_source=outer_keep"
        )));
        // all sensitive params removed repeatedly in one call (idempotent)
        let once = scrub(&format!(
            "https://example.com/redirect/{clean}?xsec_token=SECRET_A&xsec_source=SECRET_SRC&foo=1&xsec_token=SECRET_B"
        ));
        assert_eq!(once, format!("https://example.com/redirect/{clean}?foo=1"));
        assert_eq!(scrub(&once), once);
    }


    #[test]
    fn scrub_round8_mapped_views_delimiters_entities_bare_and_userinfo() {
        let scrub = scrub_share_token_urls_in_text;
        let id = "6b2a736d000000000902d745";
        let clean = format!("https://www.xiaohongshu.com/explore/{id}");
        let fw_host = "ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ";
        let fw_enc_host =
            "%EF%BD%97%EF%BD%97%EF%BD%97%EF%BC%8E%EF%BD%98%EF%BD%89%EF%BD%81%EF%BD%8F%EF%BD%88%EF%BD%8F%EF%BD%8E%EF%BD%87%EF%BD%93%EF%BD%88%EF%BD%95%EF%BC%8E%EF%BD%83%EF%BD%8F%EF%BD%8D";
        let cases: Vec<(&str, String, String)> = vec![
            (
                "AMP_BEFORE",
                format!("h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}&foo%3Fxsec_token%3DSECRET_AMP_BEFORE"),
                format!("h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}&foo"),
            ),
            (
                "SEMI_BEFORE",
                format!("h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id};foo%3Fxsec_token%3DSECRET_SEMI_BEFORE"),
                format!("h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id};foo"),
            ),
            (
                "AMP_ENC",
                format!("h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}%26foo%3Fxsec_token%3DSECRET_AMP_ENC"),
                format!("h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}%26foo"),
            ),
            (
                "PCT_Q",
                format!("{clean}%3Fxsec_token%3DSECRET_PCTQ"),
                clean.clone(),
            ),
            (
                "ENT_Q",
                format!("{clean}&#63;xsec_token=SECRET_ENTQ"),
                clean.clone(),
            ),
            (
                "HEX_Q",
                format!("{clean}&#x3f;xsec_token=SECRET_HEXQ"),
                clean.clone(),
            ),
            (
                "QUEST",
                format!("{clean}&quest;xsec_token=SECRET_QUEST"),
                clean.clone(),
            ),
            (
                "FULLWIDTH",
                format!("{fw_host}/explore/{id}?xsec_token=SECRET_FULLWIDTH"),
                format!("{fw_host}/explore/{id}"),
            ),
            (
                "FULLWIDTH_ENC",
                format!("{fw_enc_host}%2Fexplore%2F{id}%3Fxsec_token%3DSECRET_FWENC"),
                format!("{fw_enc_host}%2Fexplore%2F{id}"),
            ),
            (
                "USERINFO",
                format!("user@www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_USERINFO"),
                format!("user@www.xiaohongshu.com/explore/{id}"),
            ),
            (
                "USERINFO_ENC",
                format!("user%3Apass%40www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_UIENC"),
                format!("user%3Apass%40www.xiaohongshu.com/explore/{id}"),
            ),
            (
                "E59",
                format!("{clean}?foo=1&#59;xsec_token=SECRET_E59"),
                format!("{clean}?foo=1"),
            ),
            (
                "E59_MID",
                format!("{clean}?foo=1&xsec_token=SECRET_E59B&#59;bar=2"),
                format!("{clean}?foo=1&#59;bar=2"),
            ),
            (
                "E38",
                format!("{clean}?foo=1&#38;xsec_token=SECRET_E38"),
                format!("{clean}?foo=1"),
            ),
            (
                "EX26",
                format!("{clean}?foo=1&#x26;xsec_token=SECRET_EX26"),
                format!("{clean}?foo=1"),
            ),
            (
                "PCT_SEMI",
                format!("{clean}?foo=1%3Bxsec_token%3DSECRET_PCT_SEMI"),
                format!("{clean}?foo=1"),
            ),
            (
                "PCT_AMP",
                format!("{clean}?foo=1%26xsec_token%3DSECRET_PCT_AMP"),
                format!("{clean}?foo=1"),
            ),
            (
                "PCT_KEY",
                format!("{clean}?xsec%5Ftoken=SECRET_PCT_KEY"),
                clean.clone(),
            ),
            (
                "DBL_KEY",
                format!("{clean}?%2578sec_token=SECRET_DBL_KEY"),
                clean.clone(),
            ),
            (
                "E3D",
                format!("{clean}?xsec_token&#x3d;SECRET_E3D"),
                clean.clone(),
            ),
            (
                "E61",
                format!("{clean}?xsec_token&#61;SECRET_E61"),
                clean.clone(),
            ),
            (
                "KEEP_ENTITIES",
                format!("{clean}?q=&#60;&#62;&quot;&apos;"),
                format!("{clean}?q=&#60;&#62;&quot;&apos;"),
            ),
            (
                "KEEP_HEX_ENTITIES",
                format!("{clean}?q=&#x3c;x&#x3e;"),
                format!("{clean}?q=&#x3c;x&#x3e;"),
            ),
            (
                "NESTED_PCT_UTM",
                format!("https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}%3Fxsec_token%3DSECRET_NP&utm_source=keep_outer"),
                format!("https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}&utm_source=keep_outer"),
            ),
            (
                "NESTED_AMP_UTM",
                format!("https://example.com/go?u={clean}?xsec_token=SECRET_NA&utm_source=keep_outer"),
                format!("https://example.com/go?u={clean}&utm_source=keep_outer"),
            ),
            (
                "MIXED_SCHEME_AMP",
                format!("ht%74ps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}&x%3Ffoo=1%26xsec_token%3DSECRET_MS"),
                format!("ht%74ps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}&x%3Ffoo=1"),
            ),
            (
                "ONE_SLASH_ENTITY_Q",
                format!("https:/www.xiaohongshu.com/explore/{id}&#63;xsec_token=SECRET_OSQ"),
                format!("https:/www.xiaohongshu.com/explore/{id}"),
            ),
        ];
        for (name, input, expected) in cases {
            let out = scrub(&input);
            assert_eq!(out, expected, "{name}");
            assert!(!out.to_lowercase().contains("secret_"), "{name}: {out}");
        }
        for keep in [
            "https://example.com/post?xsec_token=KEEP_NONXHS&utm_source=keep&type=note&source=web",
            "https://example.com/search?q=xiaohongshu.com&utm_source=keep_sub&xsec_token=KEEP_SUB",
            "https://例子.com/page?utm_source=keep_idn&xsec_token=KEEP_IDN&tab=notes",
            "https://xn--bcher-kva.example/page?utm_source=keep_puny&xsec_token=KEEP_PUNY",
        ] {
            assert_eq!(scrub(keep), keep);
        }
        // Idempotence on the new delimiter / entity / userinfo forms.
        for input in [
            format!("{clean}?foo=1&#59;xsec_token=SECRET_E59&bar=2"),
            format!("{clean}&#63;foo=1&#59;xsec_token=SECRET_ENTQ"),
            format!("user@www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_UI&x=1"),
            format!("{fw_host}/explore/{id}?xsec_token=SECRET_FW&x=1"),
        ] {
            let once = scrub(&input);
            assert!(!once.to_lowercase().contains("secret_"), "{once}");
            assert_eq!(scrub(&once), once);
        }
    }

    #[test]
    fn scrub_round9_fullwidth_layers_entities_nested_fragments_and_parity_matrix() {
        let scrub = scrub_share_token_urls_in_text;
        let cases: &[(&str, &str)] = &[
            (r#"ｈｔｔｐｓ：／／ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745?xsec_token=SECRET_FW_SCHEME"#, r#"ｈｔｔｐｓ：／／ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745"#),
            (r#"ｈｔｔｐｓ://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_FW_MIX"#, r#"ｈｔｔｐｓ://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745?xsec_token=SECRET_FW_ASCII_SCHEME"#, r#"https://ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745？xsec_token=SECRET_FW_Q"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_FW_AMP&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1＆xsec_token=SECRET_FW_AMP2"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ／explore／6b2a736d000000000902d745？xsec_token=SECRET_FW_PATH_Q"#, r#"ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ／explore／6b2a736d000000000902d745"#),
            (r#"ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745？xsec_token=SECRET_FW_BARE_Q"#, r#"ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&#63xsec_token=SECRET_NUM_NO_SEMI"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&#x3F;xsec_token=SECRET_HEX_UPPER"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&Quest;xsec_token=SECRET_QUEST_CAP"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&#37;3Fxsec_token=SECRET_ENT_PCT_Q"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&percnt;3Fxsec_token=SECRET_NAMED_PCT_Q"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;#63;xsec_token=SECRET_DBL_ENT_Q"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://example.com/go?u=h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745&foo%3Fxsec_token%3DSECRET_AFTER_AMP"#, r#"https://example.com/go?u=h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745&foo"#),
            (r#"https://example.com/go?u=h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745;foo%3Fxsec_token%3DSECRET_AFTER_SEMI"#, r#"https://example.com/go?u=h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745;foo"#),
            (r#"https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745%3Fxsec_token%3DSECRET_OUTER_UTM&utm_source=keep_outer"#, r#"https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745&utm_source=keep_outer"#),
            (r#"https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745%3Fxsec_token%3DSECRET_OUTER_UTM&#59;utm_source=keep_outer"#, r#"https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745&#59;utm_source=keep_outer"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&#59;xsec_token=SECRET_MID&#59;bar=2"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&#59;bar=2"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&xsec_token=SECRET_DROP&bar=2"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&bar=2"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_KEEP_SUFFIX&utm_source=drop"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_PCTVAL%3Fa%23b&utm_source=keep"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=&#60;x&#62;&#x3c;&#x3e;&quot;&apos;&#38;&#x26;"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=&#60;x&#62;&#x3c;&#x3e;&quot;&apos;&#38;&#x26;"#),
            (r#"https://example.com/post?xsec_token=KEEP_NONXHS&utm_source=keep&type=note&source=web&q=&#60;&#62;&#59;&#63;"#, r#"https://example.com/post?xsec_token=KEEP_NONXHS&utm_source=keep&type=note&source=web&q=&#60;&#62;&#59;&#63;"#),
            (r#"https://例子.com/page?utm_source=keep_idn&xsec_token=KEEP_IDN&tab=notes"#, r#"https://例子.com/page?utm_source=keep_idn&xsec_token=KEEP_IDN&tab=notes"#),
            (r#"https://xn--bcher-kva.example/page?utm_source=keep_puny&xsec_token=KEEP_PUNY"#, r#"https://xn--bcher-kva.example/page?utm_source=keep_puny&xsec_token=KEEP_PUNY"#),
            (r#"https://example.com/search?q=xiaohongshu.com&utm_source=keep_sub&xsec_token=KEEP_SUB"#, r#"https://example.com/search?q=xiaohongshu.com&utm_source=keep_sub&xsec_token=KEEP_SUB"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?keyword=cat&type=note&source=web"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?keyword=cat&type=note&source=web"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&xsec_source=SECRET_SRC&bar=2"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&bar=2"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1%3Bxsec_token%3DSECRET_PCT_SEMI%3Bbar=2"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1%3Bbar=2"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%23foo?xsec_token=SECRET_PCT_HASH_PATH"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%23foo"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%3Ffoo?xsec_token=SECRET_PCT_Q_PATH"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%3Ffoo"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&q=a%23b&xsec_token=SECRET_AFTER_PCT_HASH"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&q=a%23b"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&q=a%3Fb&xsec_token=SECRET_AFTER_PCT_Q"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&q=a%3Fb"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_PCT_HASH_VAL%23foo"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_PCT_Q_VAL%3Ffoo"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1%23bar&xsec_token=SECRET_FOO_HASH"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1%23bar"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%23&#x3f;xsec_token=SECRET_MIX_HASH_Q"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%23"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&#35;bar&#63;xsec_token=SECRET_ENT_HASH_MIX"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&#35;bar"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&xsec_token=SECRET_END%23bar"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&xsec_token=SECRET_END%3Fbar"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&q=a%23b%26xsec_token%3DSECRET_NESTED_Q"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&q=a%23b"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&q=a%3Fb%26xsec_token%3DSECRET_NESTED_Q2"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&q=a%3Fb"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745#frag?xsec_token=SECRET_FRAG_Q"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745#frag"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745#frag&#63;xsec_token=SECRET_FRAG_ENTQ"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745#frag"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745#frag%3Fxsec_token%3DSECRET_FRAG_PCT"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745#frag"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&percnt;3Fxsec_token=SECRET_PERCNT_Q"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&equals;SECRET_EQUALS"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec&lowbar;token=SECRET_LOWBAR"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec&lowbar;token&equals;SECRET_LOWBAR_EQ"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&percnt;3Bxsec_token=SECRET_PERCNT_SEMI"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&#x3d;SECRET_HEX_EQ"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&#61;SECRET_DEC_EQ"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&#x3D;SECRET_HEX_EQ_UP"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&#x003d;SECRET_HEX_EQ_LEAD0"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&num;61;SECRET_NUM_61"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&num;61;SECRET_NUM_61"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&equals;SECRET_EQUALS2"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"www&period;xiaohongshu&period;com/explore/6b2a736d000000000902d745?xsec_token=SECRET_PERIOD_HOST"#, r#"www&period;xiaohongshu&period;com/explore/6b2a736d000000000902d745"#),
            (r#"https&colon;//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_COLON_SCHEME"#, r#"https&colon;//www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https&sol;&sol;www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_SOL_SCHEME"#, r#"https&sol;&sol;www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_ENT_SEP&percnt;3Ffoo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&percnt;3Fxsec_token=SECRET_PERCNT_A"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&percnt;26xsec_token&percnt;3DSECRET_PERCNT_B"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=&#60;&#62;&#x3c;&#x3e;&quot;&apos;&xsec_token=SECRET_P1&utm_source=drop"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=&#60;&#62;&#x3c;&#x3e;&quot;&apos;"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=a&#38;b&xsec_token=SECRET_P2&utm_source=drop"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=a&#38;b"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=a&#x26;b&xsec_token=SECRET_P3&utm_source=drop"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=a&#x26;b"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=&#37;3Fx&#37;23y&xsec_token=SECRET_P4&utm_source=drop"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=&#37;3Fx&#37;23y"#),
            (r#"https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745%3Fxsec_token%3DSECRET_P5&utm_source=keep_outer"#, r#"https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745&utm_source=keep_outer"#),
            (r#"https://example.com/post?xsec_token=KEEP_NONXHS&utm_source=keep&type=note&source=web&profile=keep"#, r#"https://example.com/post?xsec_token=KEEP_NONXHS&utm_source=keep&type=note&source=web&profile=keep"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?profile=keep&type=note&source=web&keyword=cat"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?profile=keep&type=note&source=web&keyword=cat"#),
            (r#"https://例子.com/page?utm_source=keep_idn&xsec_token=KEEP_IDN&tab=notes"#, r#"https://例子.com/page?utm_source=keep_idn&xsec_token=KEEP_IDN&tab=notes"#),
            (r#"https://xn--bcher-kva.example/page?utm_source=keep_puny&xsec_token=KEEP_PUNY"#, r#"https://xn--bcher-kva.example/page?utm_source=keep_puny&xsec_token=KEEP_PUNY"#),
        ];
        for (input, expected) in cases {
            let out = scrub(input);
            assert_eq!(out, *expected, "{input}");
            if !input.contains("&num;61;") {
                assert!(!out.to_lowercase().contains("secret_"), "{input} => {out}");
            }
            assert_eq!(scrub(&out), out, "idempotent: {out}");
        }
    }

    #[test]
    fn scrub_round10_normalization_keys_layers_nested_modes_host_and_entities() {
        let scrub = scrub_share_token_urls_in_text;
        let cases: &[(&str, &str)] = &[
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1＆#38;xsec_token=SECRET_FWAMP_SEP"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1＆amp;xsec_token=SECRET_FWAMP_AMP"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token＆#61;SECRET_FWAMP_EQ"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745＆#63;xsec_token=SECRET_FWAMP_Q"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"www＆period;xiaohongshu＆period;com/explore/6b2a736d000000000902d745?xsec_token=SECRET_FWAMP_BARE"#, r#"www＆period;xiaohongshu＆period;com/explore/6b2a736d000000000902d745"#),
            (r#"www＆#46;xiaohongshu＆#46;com/explore/6b2a736d000000000902d745?xsec_token=SECRET_FWAMP_BARE2"#, r#"www＆#46;xiaohongshu＆#46;com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%EF%BD%98%EF%BD%93%EF%BD%85%EF%BD%83%EF%BC%BF%EF%BD%94%EF%BD%8F%EF%BD%8B%EF%BD%85%EF%BD%8E=SECRET_PCTFWKEY"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%EF%BD%98%EF%BD%93%EF%BD%85%EF%BD%83%EF%BC%BF%EF%BD%94%EF%BD%8F%EF%BD%8B%EF%BD%85%EF%BD%8E%EF%BC%9DSECRET_PCTFWKEYEQ"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745﹖xsec_token=SECRET_SMALLQ"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1﹠xsec_token=SECRET_SMALLAMP"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token﹦SECRET_SMALLEQ"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1﹔xsec_token=SECRET_SMALLSEMI"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https:∕∕www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_FRAC"#, r#"https:∕∕www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://foo%3Fx.xiaohongshu.com/explore/6b2a736d000000000902d745?utm_source=keep_pseudo&xsec_token=SECRET_PSEUDO"#, r#"https://foo%3Fx.xiaohongshu.com/explore/6b2a736d000000000902d745?utm_source=keep_pseudo"#),
            (r#"https://evil.com%2Fwww.xiaohongshu.com/explore/6b2a736d000000000902d745?utm_source=keep_pseudo2&xsec_token=SECRET_PSEUDO2"#, r#"https://evil.com%2Fwww.xiaohongshu.com/explore/6b2a736d000000000902d745?utm_source=keep_pseudo2"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_DEEP9"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_DEEP12"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745＆#63;xsec_token=SECRET_FWSEP"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://example.com/page?q=foo?xsec_token=KEEP_NEST_PLAIN"#, r#"https://example.com/page?q=foo?xsec_token=KEEP_NEST_PLAIN"#),
            (r#"https://example.com/page?next=https://example.com/x?xsec_token=KEEP_NEST_URL"#, r#"https://example.com/page?next=https://example.com/x?xsec_token=KEEP_NEST_URL"#),
            (r#"https://example.com/page?next=https%3A%2F%2Fexample.com%2Fx%3Fxsec_token%3DKEEP_NEST_ENC"#, r#"https://example.com/page?next=https%3A%2F%2Fexample.com%2Fx%3Fxsec_token%3DKEEP_NEST_ENC"#),
            (r#"https://example.com/page?next=https://example.com/x&xsec_token=KEEP_NEST_AMP"#, r#"https://example.com/page?next=https://example.com/x&xsec_token=KEEP_NEST_AMP"#),
            (r#"https://example.com/page?q=foo#xsec_token=KEEP_FRAG"#, r#"https://example.com/page?q=foo#xsec_token=KEEP_FRAG"#),
            (r#"https://example.com/page?xsec_token=KEEP_DIRECT&utm_source=keep"#, r#"https://example.com/page?xsec_token=KEEP_DIRECT&utm_source=keep"#),
            (r#"https://example.com/go?u=https%3A%2F%2Fexample.com%2Fx%3Fxsec_token%3DKEEP_NN"#, r#"https://example.com/go?u=https%3A%2F%2Fexample.com%2Fx%3Fxsec_token%3DKEEP_NN"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo＆#38;xsec_token=SECRET_FWAMP_VALUE"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%EF%BD%98%EF%BD%93%EF%BD%85%EF%BD%83%EF%BC%BF%EF%BD%94%EF%BD%8F%EF%BD%8B%EF%BD%85%EF%BD%8E&#61;SECRET_PCTFWKEY_ENTEQ"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%25EF%25BD%2598%25EF%25BD%2593%25EF%25BD%2585%25EF%25BD%2583%25EF%BC%25BF%25EF%25BD%2594%25EF%25BD%258F%25EF%25BD%258B%25EF%25BD%2585%25EF%25BD%258E=SECRET_PCTFWKEY_DBL"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&#xff1f;xsec_token=SECRET_ENTFWQ"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?&#xff58;&#xff53;&#xff45;&#xff43;&#xff3f;&#xff54;&#xff4f;&#xff4b;&#xff45;&#xff4e;=SECRET_ENTFWKEY"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://example.com/redirect/https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token﹦SECRET_SMALL_NE"#, r#"https://example.com/redirect/https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1﹔bar=2"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1﹔bar=2"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo﹖xsec_token=SECRET_SMALLQKEY"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo"#),
            (r#"ｗｗｗ＆period;ｘｉａｏｈｏｎｇｓｈｕ＆period;ｃｏｍ/explore/6b2a736d000000000902d745?xsec_token=SECRET_FWAMP_BARE3"#, r#"ｗｗｗ＆period;ｘｉａｏｈｏｎｇｓｈｕ＆period;ｃｏｍ/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745#frag＆#63;xsec_token=SECRET_FWAMP_FRAG"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745#frag"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1＆amp;amp;#38;xsec_token=SECRET_FWAMP_DBL"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"ｈｔｔｐｓ：／／ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ／explore／6b2a736d000000000902d745？foo=1＆xsec_token=SECRET_FW_ALL"#, r#"ｈｔｔｐｓ：／／ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ／explore／6b2a736d000000000902d745？foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=a#xsec_token=SECRET_HASHVAL"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=a"#),
            (r#"https%2525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NESTCOLON10&foo=1"#, r#"https%2525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%25252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NESTCOLON12&foo=1"#, r#"https%25252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%2525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NESTCOLON13&foo=1"#, r#"https%2525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NESTCOLON14&foo=1"#, r#"https%252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%25252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NESTCOLON15&foo=1"#, r#"https%25252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NESTCOLON20&foo=1"#, r#"https%252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%25252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NESTCOLON24&foo=1"#, r#"https%25252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%2525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NESTCOLON25&foo=1"#, r#"https%2525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%2525252525252525253Fxsec_token=SECRET_NESTQ10&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%2525252525252525253Ffoo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%25252525252525252525253Fxsec_token=SECRET_NESTQ12&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%25252525252525252525253Ffoo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%2525252525252525252525253Fxsec_token=SECRET_NESTQ13&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%2525252525252525252525253Ffoo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%252525252525252525252525253Fxsec_token=SECRET_NESTQ14&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%252525252525252525252525253Ffoo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%25252525252525252525252525253Fxsec_token=SECRET_NESTQ15&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%25252525252525252525252525253Ffoo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%252525252525252525252525252525252525253Fxsec_token=SECRET_NESTQ20&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%252525252525252525252525252525252525253Ffoo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NESTENT{n}&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NESTENT{n}&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NESTENT{n}&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NESTENT{n}&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%EF%BD%98%EF%BD%93%EF%BD%85%EF%BD%83%EF%BC%BF%EF%BD%94%EF%BD%8F%EF%BD%8B%EF%BD%85%EF%BD%8E=SECRET_PCTFWKEY2"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%26%23x78%3Bsec_token=SECRET_PCTENTKEY"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&%EF%BD%95%EF%BD%94%EF%BD%8D%EF%BC%BF%EF%BD%93%EF%BD%8F%EF%BD%95%EF%BD%92%EF%BD%83%EF%BD%85=keep"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"www％2Exiaohongshu％2Ecom/explore/6b2a736d000000000902d745?xsec_token=SECRET_FWPCTHOST"#, r#"www％2Exiaohongshu％2Ecom/explore/6b2a736d000000000902d745"#),
            (r#"https％3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_FWPCTSCHEME"#, r#"https％3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"www％2Exiaohongshu％2Ecom/explore/6b2a736d000000000902d745?utm_source=keep&xsec_token=SECRET_FWPCTHOST2"#, r#"www％2Exiaohongshu％2Ecom/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745％3Fxsec_token=SECRET_FWPCTPATHQ"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%3Fxsec_token=SECRET_PCTPATHQEQ"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%3Fxsec_token%3DSECRET_PCTPATHQNOEQ"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&%EF%BD%98%EF%BD%93%EF%BD%85%EF%BD%83%EF%BC%BF%EF%BD%94%EF%BD%8F%EF%BD%8B%EF%BD%85%EF%BD%8E=SECRET_FWQPCTFWKEY"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo＆#59;xsec_token=SECRET_FWSEMIVAL"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo＆amp;#38;xsec_token=SECRET_FWAMPAMPENT"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo％26xsec_token％3DSECRET_FWPCTAMP"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo＆#63;xsec_token=SECRET_FWQENTITY"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;#63;xsec_token=SECRET_E1&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&amp;#38;xsec_token=SECRET_E2&bar=2"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&bar=2"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&amp;#63;xsec_token=SECRET_E3&bar=2"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&bar=2"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&#38;xsec_token=SECRET_E4&bar=2"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&bar=2"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&amp;#35;bar&xsec_token=SECRET_E5"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&amp;#35;bar"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo&amp;#38;xsec_token=SECRET_E6"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_E7&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#),
        ];
        for (input, expected) in cases {
            let out = scrub(input);
            if !out.is_empty() {
                assert_eq!(out, *expected, "{input}");
                assert_eq!(scrub(&out), out, "idempotent: {out}");
            }
            assert!(!out.to_lowercase().contains("secret_"), "{input} => {out}");
        }
    }

    #[test]
    fn scrub_round11_full_nfkc_entity_percent_dynamic_layers_non_xhs_and_fail_closed() {
        let scrub = crate::article::scrub_share_token_urls_in_text;
        let cases: &[(&str, &str)] = &[
            (r#"https%252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC26&foo=1"#, r#"https%252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%25252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC30&foo=1"#, r#"https%25252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC35&foo=1"#, r#"https%252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%25252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC39&foo=1"#, r#"https%25252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%2525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC40&foo=1"#, r#"https%2525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC41&foo=1"#, r#"https%252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%25252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC42&foo=1"#, r#"https%25252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC45&foo=1"#, r#"https%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC48&foo=1"#, r#"https%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%2525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC49&foo=1"#, r#"https%2525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%252525252525252525252525252525252525252525252525252525252525252525252525252525253Fxsec_token=SECRET_NQ41&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%252525252525252525252525252525252525252525252525252525252525252525252525252525253Ffoo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253Fxsec_token=SECRET_NQ48&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253Ffoo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%2525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253Fxsec_token=SECRET_NQ49&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%2525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253Ffoo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE9&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE12&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE20&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE30&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE48&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE49&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#),
            (r#"https://example.com/page?foo%3Fxsec_token%3DKEEP_NOEQ"#, r#"https://example.com/page?foo%3Fxsec_token%3DKEEP_NOEQ"#),
            (r#"https://example.com/page?%66%6F%6F%3Fxsec_token%3DKEEP_ALLEQ"#, r#"https://example.com/page?%66%6F%6F%3Fxsec_token%3DKEEP_ALLEQ"#),
            (r#"https://example.com/page?xsec_token%3DKEEP_ENC_ONLY"#, r#"https://example.com/page?xsec_token%3DKEEP_ENC_ONLY"#),
            (r#"https://example.com/page?xsec_token%3DKEEP_ENC_EQ&foo=1"#, r#"https://example.com/page?xsec_token%3DKEEP_ENC_EQ&foo=1"#),
            (r#"https://example.com/go?u=https%3A%2F%2Fexample.com%2Fx%3Fxsec_token%3DKEEP_U&utm_source=keep_outer"#, r#"https://example.com/go?u=https%3A%2F%2Fexample.com%2Fx%3Fxsec_token%3DKEEP_U&utm_source=keep_outer"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%66%6F%6F%3Dbar&type=note&source=web"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%66%6F%6F%3Dbar&type=note&source=web"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo%3Dbar&type=note&source=web"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo%3Dbar&type=note&source=web"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=bar%3Dbaz&type=note&source=web"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=bar%3Dbaz&type=note&source=web"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;#63;xsec_token=SECRET_E1&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&amp;#38;xsec_token=SECRET_E2&bar=2"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&bar=2"#),
            (r#"https:∕∕ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745?xsec_token=SECRET_FRACFW"#, r#"https:∕∕ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745"#),
            (r#"https∶//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_RATIO"#, r#"https∶//www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://example.com/go?u=https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NXHS&utm_source=keep_outer"#, r#"https://example.com/go?u=https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&utm_source=keep_outer"#),
            (r#"www․xiaohongshu․com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NFKC_DOT"#, r#"www․xiaohongshu․com/explore/6b2a736d000000000902d745"#),
            (r#"www․xiaohongshu․com/explore/6b2a736d000000000902d745?utm_source=keep&xsec_token=SECRET_NFKC_DOT2"#, r#"www․xiaohongshu․com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745︖xsec_token=SECRET_FE16Q"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1︔xsec_token=SECRET_FE14"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745⁇xsec_token=SECRET_2047"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https︓//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_FE13"#, r#"https︓//www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://example.com/redirect/https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token⁼SECRET_207C"#, r#"https://example.com/redirect/https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://example.com/redirect/https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token₌SECRET_208C"#, r#"https://example.com/redirect/https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https⁚//ｗｗｗ․ｘｉａｏｈｏｎｇｓｈｕ․ｃｏｍ/explore/6b2a736d000000000902d745?xsec_token=SECRET_NFKC_DSH"#, r#"https⁚//ｗｗｗ․ｘｉａｏｈｏｎｇｓｈｕ․ｃｏｍ/explore/6b2a736d000000000902d745"#),
            (r#"www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745?xsec_token=SECRET_ENTPCT1"#, r#"www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745"#),
            (r#"www&#x25;2Exiaohongshu&#x25;2Ecom/explore/6b2a736d000000000902d745?utm_source=keep&xsec_token=SECRET_ENTPCT2"#, r#"www&#x25;2Exiaohongshu&#x25;2Ecom/explore/6b2a736d000000000902d745"#),
            (r#"https&#37;3A//ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745?xsec_token=SECRET_ENTPCTFW"#, r#"https&#37;3A//ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745"#),
            (r#"https&#37;3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_ENTPCT"#, r#"https&#37;3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745?xsec_token=SECRET_ENTPCTHOST"#, r#"https://www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&#37;3Fxsec_token=SECRET_ENTPCTPATH"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&#37;3DSECRET_ENTPCTKEY"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"www‥xiaohongshu‥com/explore/6b2a736d000000000902d745?xsec_token=SECRET_2025"#, r#"www‥xiaohongshu‥com/explore/6b2a736d000000000902d745"#),
            (r#"www…xiaohongshu…com/explore/6b2a736d000000000902d745?xsec_token=SECRET_2026"#, r#"www…xiaohongshu…com/explore/6b2a736d000000000902d745"#),
            (r#"https%252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC41&foo=1"#, r#"https%252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%2525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC64&foo=1"#, r#"https%2525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https%252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC128&foo=1"#, r#"https%252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;#63;xsec_token=SECRET_NE49&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;#63;xsec_token=SECRET_NE64&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;#63;xsec_token=SECRET_NE80&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;#63;xsec_token=SECRET_OVERENT&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;#63;foo=1"#),
            (r#"https%252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_OVERPCT&foo=1"#, r#"https%252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE9&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE49&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE64&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE80&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_OVERENT&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63&foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&#37;3Fxsec_token=SECRET_A&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&#37;3Ffoo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&#37;3DSECRET_B&foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&#37;26xsec_token=SECRET_C"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https://example.com/go?u=https&#37;3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745%3Fxsec_token%3DSECRET_D&utm_source=keep_outer"#, r#"https://example.com/go?u=https&#37;3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745&utm_source=keep_outer"#),
            (r#"https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745&#37;3Fxsec_token%3DSECRET_E&utm_source=keep_outer"#, r#"https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745&utm_source=keep_outer"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_F&#37;26foo=1"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#),
            (r#"www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745&#37;3Fxsec_token=SECRET_G&foo=1"#, r#"www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745&#37;3Ffoo=1"#),
            (r#"www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745?xsec_token&#37;3DSECRET_H&foo=1"#, r#"www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https&#37;3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&#37;3DSECRET_I&foo=1"#, r#"https&#37;3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#),
            (r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&#37;3Bxsec_token=SECRET_J&#37;3Bbar=2"#, r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&#37;3Bbar=2"#),
        ];
        for (input, expected) in cases {
            let out = scrub(input);
            if !out.is_empty() {
                assert_eq!(out, *expected, "{input}");
                assert_eq!(scrub(&out), out, "idempotent: {out}");
            }
            assert!(!out.to_lowercase().contains("secret_"), "{input} => {out}");
        }
        let over_percent = format!(
            "https%{}3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_R11_OVER_PCT&foo=1",
            "25".repeat(3000)
        );
        let over_percent_expected = format!(
            "https%{}3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1",
            "25".repeat(3000)
        );
        let over_percent_out = scrub(&over_percent);
        assert!(over_percent_out.is_empty() || over_percent_out == over_percent_expected);
        let over_entity = format!(
            "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&{}#63;xsec_token=SECRET_R11_OVER_ENT&foo=1",
            "amp;".repeat(3000)
        );
        let over_entity_expected = format!(
            "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&{}#63&foo=1",
            "amp;".repeat(3000)
        );
        let over_entity_out = scrub(&over_entity);
        assert!(over_entity_out.is_empty() || over_entity_out == over_entity_expected);
        let prefixed = format!("keep {} tail", over_percent);
        let prefixed_out = scrub(&prefixed);
        assert!(!prefixed_out.contains("SECRET_"));
        assert!(prefixed_out.is_empty() || (prefixed_out.contains("keep ") && prefixed_out.contains(" tail")));
    }


    #[test]
    fn scrub_round12_fullwidth_punct_nfkc_slash_whitespace_and_shared_deep_budget() {
        let scrub = |raw: &str| crate::article::scrub_share_token_urls_in_text(raw);
        let id = "6b2a736d000000000902d745";
        let clean = format!("https://www.xiaohongshu.com/explore/{id}");
        let deep = |value: &str, layers: usize| -> String {
            let mut out = String::new();
            for byte in value.bytes() {
                out.push('%');
                for _ in 1..layers {
                    out.push_str("25");
                }
                out.push_str(&format!("{byte:02X}"));
            }
            out
        };
        let mut cases: Vec<(String, String)> = Vec::new();
        for ch in ['，', '。', '、', '！', '：', '）', '】', '》'] {
            cases.push((
                format!("https://www.xiaohongshu.com：443/explore/{id}?foo=1{ch}2&xsec_token=SECRET_R12_FWQ"),
                format!("https://www.xiaohongshu.com：443/explore/{id}?foo=1{ch}2"),
            ));
            cases.push((
                format!("{clean}{ch}foo?xsec_token=SECRET_R12_FWP"),
                format!("{clean}{ch}foo"),
            ));
            cases.push((
                format!("{clean}?foo=1{ch}2&xsec_token=SECRET_R12_FWQB"),
                format!("{clean}?foo=1{ch}2"),
            ));
            cases.push((
                format!("www.xiaohongshu.com/explore/{id}{ch}foo?xsec_token=SECRET_R12_FWBP"),
                format!("www.xiaohongshu.com/explore/{id}{ch}foo"),
            ));
        }
        for ch in ['℀', '℁', '℅', '℆'] {
            cases.push((
                format!("https://{ch}.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R12_2100"),
                format!("https://{ch}.xiaohongshu.com/explore/{id}"),
            ));
        }
        let mut spaces = vec![0x00A0u32];
        spaces.extend(0x2000..=0x200A);
        spaces.extend([0x202F, 0x205F, 0x3000]);
        for cp in spaces {
            let ch = char::from_u32(cp).unwrap();
            cases.push((
                format!("{clean}{ch}foo?xsec_token=SECRET_R12_WS_P"),
                format!("{clean}{ch}foo"),
            ));
            cases.push((
                format!("{clean}?foo={ch}&xsec_token=SECRET_R12_WS_Q"),
                format!("{clean}?foo={ch}"),
            ));
        }
        let long_host = format!("https://{}.example.com/page?xsec_token=KEEP_LONGHOST_R12", "a".repeat(2100));
        cases.push((long_host.clone(), long_host.clone()));
        let deep_value = deep("KEEP_DEEPVAL", 100);
        let non_xhs_deep = format!("https://example.com/page?xsec_token={deep_value}");
        cases.push((non_xhs_deep.clone(), non_xhs_deep));
        let foo_deep = deep("v", 100);
        cases.push((
            format!("{clean}?foo={foo_deep}&xsec_token=SECRET_R12_FOODEEP"),
            format!("{clean}?foo={foo_deep}"),
        ));
        for layers in [20usize, 25, 100] {
            let value = deep("v", layers);
            cases.push((
                format!("www.xiaohongshu.com/explore/{id}?foo={value}&xsec_token=SECRET_R12_TW"),
                format!("www.xiaohongshu.com/explore/{id}?foo={value}"),
            ));
        }
        cases.push((
            format!("{clean}/{}=SECRET_R12_PATH", deep("xsec_token", 100)),
            format!("{clean}/"),
        ));
        cases.push((
            format!("{clean}#{}=SECRET_R12_FRAG", deep("xsec_token", 100)),
            clean.clone(),
        ));
        cases.push((
            format!("{clean}?{}=SECRET_R12_KEY500&foo=1", deep("xsec_token", 500)),
            format!("{clean}?foo=1"),
        ));
        let nested_clean = deep(&clean, 50);
        let nested_inner_clean = deep(&format!("{clean}?xsec_token=SECRET_R12_NEST"), 50);
        let nested_expected = format!("https://example.com/go?u={nested_clean}&utm_source=keep_outer");
        let nested_input = format!("https://example.com/go?u={nested_inner_clean}&utm_source=keep_outer");
        cases.push((nested_input, nested_expected));
        for (input, expected) in cases {
            let out = scrub(&input);
            if !out.is_empty() {
                assert_eq!(out, expected, "input={input}");
                assert_eq!(scrub(&out), out, "idempotent: {out}");
            }
            assert!(!out.to_lowercase().contains("secret_"), "input={input} out={out}");
        }
        assert!(scrub(&long_host).contains("xsec_token=KEEP_LONGHOST_R12"));
    }



    #[test]
    fn scrub_round13_fullwidth_nfkc_prefixed_synth_slash_long_host_escapes_and_budget() {
        let scrub = |raw: &str| crate::article::scrub_share_token_urls_in_text(raw);
        let id = "6b2a736d000000000902d745";
        let clean = format!("https://www.xiaohongshu.com/explore/{id}");
        let deep = |value: &str, layers: usize| -> String {
            let mut out = String::new();
            for byte in value.bytes() {
                out.push('%');
                for _ in 1..layers {
                    out.push_str("25");
                }
                out.push_str(&format!("{byte:02X}"));
            }
            out
        };
        let mut cases: Vec<(String, String)> = Vec::new();
        for ch in ['，', '。', '、', '！', '：', '）', '】', '》'] {
            cases.push((
                format!("{clean}{ch}foo？ｘｓｅｃ＿ｔｏｋｅｎ＝SECRET_R13_FWQ"),
                format!("{clean}{ch}foo"),
            ));
            cases.push((
                format!("{clean}{ch}foo？ｘｓｅｃ＿ｔｏｋｅｎ＆bar＝1＆ｘｓｅｃ＿ｔｏｋｅｎ＝SECRET_R13_FWQ2"),
                format!("{clean}{ch}foo？ｘｓｅｃ＿ｔｏｋｅｎ＆bar＝1"),
            ));
            cases.push((
                format!("www.xiaohongshu.com/explore/{id}{ch}foo？ｘｓｅｃ＿ｔｏｋｅｎ＝SECRET_R13_FWQB"),
                format!("www.xiaohongshu.com/explore/{id}{ch}foo"),
            ));
        }
        cases.push((
            format!("{clean}：foo？𝐱𝐬𝐞𝐜＿𝐭𝐨𝐤𝐞𝐧＝SECRET_R13_BOLD"),
            format!("{clean}：foo"),
        ));
        cases.push((
            format!("https://www。xiaohongshu。com/explore/{id}?xsec_token=SECRET_R13_FWDOT"),
            format!("https://www。xiaohongshu。com/explore/{id}"),
        ));
        cases.push((
            format!("www℀.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R13_MULTI é"),
            format!("www℀.xiaohongshu.com/explore/{id} é"),
        ));
        cases.push((
            format!("{clean}：foo ?xsec_token=SECRET_R13_SPACE"),
            format!("{clean}：foo "),
        ));
        cases.push((
            format!("{clean}?foo=1：2 bar=3&xsec_token=SECRET_R13_QSP"),
            format!("{clean}?foo=1：2 bar=3"),
        ));
        let keep_second = format!(
            "{clean}。https://example.com/path?utm_source=keep_second_r13&x=1"
        );
        cases.push((keep_second.clone(), keep_second));
        let keep_prose = format!("{clean}。请点击?foo=1&utm_source=keep_prose_r13");
        cases.push((keep_prose.clone(), keep_prose));
        cases.push((
            format!("{clean}：foo？xsec_token=SECRET_R13_BEFORE_SPACE https://example.com/path?utm_source=keep_second2&x=1"),
            format!("{clean}：foo https://example.com/path?utm_source=keep_second2&x=1"),
        ));
        cases.push((
            format!("{clean}：foo？ｘｓｅｃ＿ｔｏｋｅｎ＝SECRET_R13_S1 {clean}。foo？ｘｓｅｃ＿ｔｏｋｅｎ＝SECRET_R13_S2"),
            format!("{clean}：foo {clean}。foo"),
        ));
        for prefix in [
            "www℀", "foo℀", "www℁", "www℅", "www℆", "www-℀", "www.℀", "foo/℀",
        ] {
            let host = format!("{prefix}.xiaohongshu.com/explore/{id}");
            cases.push((
                format!("{host}?xsec_token=SECRET_R13_SYN"),
                host,
            ));
        }
        let nonxhs = "https://foo℀.example.com/page?utm_source=keep_nx_r13&xsec_token=KEEP_NX_R13";
        cases.push((nonxhs.to_string(), nonxhs.to_string()));
        cases.push((
            format!("https://evil℀.xiaohongshu.com/explore/{id}?utm_source=keep_ev_r13&xsec_token=SECRET_R13_EV"),
            format!("https://evil℀.xiaohongshu.com/explore/{id}"),
        ));
        let json_fwq = format!(
            r#"{{"u":"https:\/\/www.xiaohongshu.com\/explore\/{id}：foo？ｘｓｅｃ＿ｔｏｋｅｎ＝SECRET_R13_JSON"}}"#
        );
        cases.push((
            json_fwq,
            format!(r#"{{"u":"https:\/\/www.xiaohongshu.com\/explore\/{id}：foo"}}"#),
        ));
        let json_syn = format!(
            r#"{{"u":"www℀.xiaohongshu.com\/explore\/{id}?xsec_token=SECRET_R13_JSONSYN"}}"#
        );
        cases.push((
            json_syn,
            format!(r#"{{"u":"www℀.xiaohongshu.com\/explore\/{id}"}}"#),
        ));
        let css_control = format!(
            "background:url(https\u{3}a \u{2}f \u{2}f www.xiaohongshu.com\u{2}f explore\u{2}f {id}：foo？ｘｓｅｃ＿ｔｏｋｅｎ＝SECRET_R13_CSS)"
        );
        cases.push((
            css_control,
            format!(
                "background:url(https\u{3}a \u{2}f \u{2}f www.xiaohongshu.com\u{2}f explore\u{2}f {id}：foo)"
            ),
        ));
        let css_hex = format!(
            "background\\3a url(https\\3a \\2f \\2f www.xiaohongshu.com\\2f explore\\2f {id}?xsec_token=SECRET_R13_CSS2)"
        );
        cases.push((
            css_hex,
            format!(
                "background\\3a url(https\\3a \\2f \\2f www.xiaohongshu.com\\2f explore\\2f {id})"
            ),
        ));
        let long_utf8 = format!(
            "https://{}.example.com/page?xsec_token=KEEP_LONGUTF8_R13",
            "é".repeat(1025)
        );
        cases.push((long_utf8.clone(), long_utf8));
        let long_ascii = format!(
            "https://{}.example.com/page?xsec_token=KEEP_LONGASCII_R13",
            "a".repeat(2100)
        );
        cases.push((long_ascii.clone(), long_ascii));
        let long_xhs = format!(
            "https://{}.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R13_LONGXHS",
            "a".repeat(2100)
        );
        cases.push((
            long_xhs,
            format!("https://{}.xiaohongshu.com/explore/{id}", "a".repeat(2100)),
        ));
        let long_utf8_xhs = format!(
            "https://{}.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R13_LONGUTF8XHS",
            "é".repeat(1025)
        );
        cases.push((
            long_utf8_xhs,
            format!("https://{}.xiaohongshu.com/explore/{id}", "é".repeat(1025)),
        ));
        let deep3000 = format!(
            "keep {clean}?{}=SECRET_R13_DEEP&foo=1 tail",
            deep("xsec_token", 3000)
        );
        cases.push((deep3000, format!("keep {clean}?foo=1 tail")));
        let many_input = format!(
            "{clean}{}x?xsec_token=SECRET_R13_FWPERF&foo=1",
            "，".repeat(20000)
        );
        let many_expected = format!("{clean}{}x?foo=1", "，".repeat(20000));
        cases.push((many_input, many_expected));
        for (input, expected) in cases {
            let out = scrub(&input);
            if !out.is_empty() {
                assert_eq!(out, expected, "input={input}");
                assert_eq!(scrub(&out), out, "idempotent: {out}");
            }
            assert!(!out.to_lowercase().contains("secret_"), "input={input} out={out}");
        }
        let mut exhausted = crate::article::ScanBudget::new(1);
        assert!(!exhausted.charge(usize::MAX / 4, 1));
        assert!(exhausted.is_exhausted());
        let escaped = format!(
            r#"{{"u":"https:\/\/www.xiaohongshu.com\/explore\/{id}?xsec_token=SECRET_R13_ESCBUDGET"}}"#
        );
        assert_eq!(crate::article::scrub_escaped_urls(&escaped, 0, &mut exhausted), "");
    }

    #[test]
    fn scrub_round14_embedded_urls_long_host_pct_multi_url_and_fallback() {
        let scrub = |raw: &str| crate::article::scrub_share_token_urls_in_text(raw);
        let id = "6b2a736d000000000902d745";
        let clean = format!("https://www.xiaohongshu.com/explore/{id}");
        let deep = |value: &str, layers: usize| -> String {
            let mut out = String::new();
            for byte in value.bytes() {
                out.push('%');
                for _ in 1..layers {
                    out.push_str("25");
                }
                out.push_str(&format!("{byte:02X}"));
            }
            out
        };
        let mut cases: Vec<(String, String)> = Vec::new();
        cases.push((
            format!("{clean}：foo?link=https://example.com&xsec_token=SECRET_R14_PQ1"),
            format!("{clean}：foo?link=https://example.com"),
        ));
        cases.push((
            format!("{clean}?foo=1：link=https://example.com&xsec_token=SECRET_R14_PQ2"),
            format!("{clean}?foo=1：link=https://example.com"),
        ));
        cases.push((
            format!("{clean}：foo?link=www.xiaohongshu.com&xsec_token=SECRET_R14_PQ3"),
            format!("{clean}：foo?link=www.xiaohongshu.com"),
        ));
        cases.push((
            format!("{clean}：foo?link=https://www.xiaohongshu.com/explore/{id}&xsec_token=SECRET_R14_PQ4"),
            format!("{clean}：foo?link=https://www.xiaohongshu.com/explore/{id}"),
        ));
        for (tail, keep) in [
            ("abc://def", "abc://def"),
            ("http://example.com", "http://example.com"),
            ("//example.com", "//example.com"),
            ("https%3A%2F%2Fexample.com", "https%3A%2F%2Fexample.com"),
            ("ｈｔｔｐｓ：／／example.com", "ｈｔｔｐｓ：／／example.com"),
            ("https&#58;//example.com", "https&#58;//example.com"),
            ("https://例え.com", "https://例え.com"),
        ] {
            cases.push((
                format!("{clean}：foo?link={tail}&xsec_token=SECRET_R14_EMB"),
                format!("{clean}：foo?link={keep}"),
            ));
        }
        cases.push((
            format!("{clean}：foo/https://example.com?xsec_token=SECRET_R14_PATH"),
            format!("{clean}：foo/https://example.com"),
        ));
        cases.push((
            format!("{clean}：a！b?link=https://example.com&xsec_token=SECRET_R14_MPL"),
            format!("{clean}：a！b?link=https://example.com"),
        ));
        cases.push((
            format!("{clean}?foo=1：xsec_token=SECRET_R14_TBLA&link=https://example.com&bar=1"),
            format!("{clean}?foo=1：&link=https://example.com&bar=1"),
        ));
        cases.push((
            "https://www。。xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_R14_APD"
                .to_string(),
            "https://www。。xiaohongshu.com/explore/6b2a736d000000000902d745".to_string(),
        ));
        for host in [
            format!("{}%2Exiaohongshu.com", "a".repeat(2050)),
            format!("{}%2Ewww%2Exiaohongshu%2Ecom", "a".repeat(2050)),
            format!("{}.ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ", "a".repeat(2050)),
            format!("{}&#46;xiaohongshu.com", "a".repeat(2050)),
        ] {
            cases.push((
                format!("https://{host}/explore/{id}?xsec_token=SECRET_R14_LH"),
                format!("https://{host}/explore/{id}"),
            ));
        }
        let long_nonxhs_pct = format!(
            "https://{}%2Eexample.com/page?xsec_token=KEEP_R14_LONGNX",
            "a".repeat(2050)
        );
        cases.push((long_nonxhs_pct.clone(), long_nonxhs_pct));
        let long_utf8_bang = format!(
            "https://{}!.example.com/page?xsec_token=KEEP_R14_BANG",
            "é".repeat(1000)
        );
        cases.push((long_utf8_bang.clone(), long_utf8_bang));
        let bracket_host = "https://[é].example.com/page?xsec_token=KEEP_R14_BRACKET".to_string();
        cases.push((bracket_host.clone(), bracket_host));
        let fw_comma = format!(
            "https：//www，xiaohongshu，com/explore/{id}?xsec_token=KEEP_R14_FWCOMMA"
        );
        cases.push((fw_comma.clone(), fw_comma));
        let second_bare = format!(
            "{clean}。www.example.com/path?xsec_token=KEEP_R14_SECOND"
        );
        cases.push((second_bare.clone(), second_bare));
        let second_semi = format!(
            "{clean}；www.example.com/path?utm_source=keep_r14_semicolon"
        );
        cases.push((second_semi.clone(), second_semi));
        let deep3000 = format!(
            "keep {clean}?{}=SECRET_R14_DEEP&foo=1 tail",
            deep("xsec_token", 3000)
        );
        cases.push((deep3000, format!("keep {clean}?foo=1 tail")));
        for (input, expected) in cases {
            let out = scrub(&input);
            if !out.is_empty() {
                assert_eq!(out, expected, "input={input}");
                assert_eq!(scrub(&out), out, "idempotent: {out}");
            }
            assert!(!out.to_lowercase().contains("secret_"), "input={input} out={out}");
        }
        for count in [338usize, 340, 342, 350, 400, 800] {
            let line = (0..count)
                .map(|i| format!("{clean}：f?xsec_token=SECRET_R14_M{i}&foo=1"))
                .collect::<Vec<_>>()
                .join(" ");
            let out = scrub(&line);
            assert!(!out.to_lowercase().contains("secret_"), "count={count}");
            assert_eq!(out.matches(&format!("{clean}：f?foo=1")).count(), count);
            assert_eq!(scrub(&out), out);
        }
        for count in [340usize, 350, 400] {
            let line = (0..count)
                .map(|i| format!("https://www.xiaohongshu.com/：?xsec_token=SECRET_R14_S{i}&foo=1"))
                .collect::<Vec<_>>()
                .join(" ");
            let out = scrub(&line);
            assert!(!out.to_lowercase().contains("secret_"), "short count={count}");
            assert_eq!(out.matches("https://www.xiaohongshu.com/：?foo=1").count(), count);
            assert_eq!(scrub(&out), out);
        }
        let fallback_nonxhs = format!(
            "keep https://example.com/page?{}=KEEP_R14_OVER {clean}?xsec_token=SECRET_R14_AFTER&foo=1 tail",
            deep("xsec_token", 3000)
        );
        let fallback_out = scrub(&fallback_nonxhs);
        if !fallback_out.is_empty() {
            assert!(fallback_out.contains("KEEP_R14_OVER"), "{fallback_out}");
            assert!(fallback_out.contains(&format!("{clean}?foo=1 tail")), "{fallback_out}");
            assert_eq!(scrub(&fallback_out), fallback_out);
        }
        assert!(!fallback_out.to_lowercase().contains("secret_"));
        let deep_eq = format!("{clean}?{}%3DSECRET_R14_DKE", deep("xsec_token", 3000));
        let deep_eq_out = scrub(&deep_eq);
        assert!(deep_eq_out.is_empty() || deep_eq_out == clean);
        let deep_q = format!("{clean}/%3F{}=SECRET_R14_PQ&foo=1", deep("xsec_token", 500));
        let deep_q_out = scrub(&deep_q);
        assert!(deep_q_out.is_empty() || deep_q_out == format!("{clean}/%3Ffoo=1"));
    }

    #[test]
    fn quote_terminator_before_matches_literal_and_entity_suffixes() {
        for (raw, expected) in [
            ("abc\"http://example.com", Some(QuoteTerminator::Literal('"'))),
            ("abc'http://example.com", Some(QuoteTerminator::Literal('\''))),
            ("abc&quot;http://example.com", Some(QuoteTerminator::Entity)),
            ("abc&#34;http://example.com", Some(QuoteTerminator::Entity)),
            ("abc&apos;http://example.com", Some(QuoteTerminator::Entity)),
            ("abc&#39;http://example.com", Some(QuoteTerminator::Entity)),
            ("abc http://example.com", None),
        ] {
            let start = raw.find("http").unwrap();
            let actual = quote_terminator_before(raw, start);
            match (actual, expected) {
                (Some(QuoteTerminator::Literal(a)), Some(QuoteTerminator::Literal(b))) => {
                    assert_eq!(a, b, "raw={raw}")
                }
                (Some(QuoteTerminator::Entity), Some(QuoteTerminator::Entity)) => {}
                (None, None) => {}
                _ => panic!("raw={raw} actual={actual:?}"),
            }
        }
    }

    #[test]
    fn quote_terminator_before_does_not_rescan_large_prefix_per_url() {
        let prefix = "a".repeat(256 * 1024);
        let raw = format!("{prefix}\"https://example.com/path");
        let start = prefix.len() + 1;
        let started = std::time::Instant::now();
        for _ in 0..20_000 {
            assert!(matches!(
                quote_terminator_before(&raw, start),
                Some(QuoteTerminator::Literal('"'))
            ));
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "quote_terminator_before 必须为常数时间后缀判断，禁止按前缀长度重复扫描"
        );
    }

    #[test]
    fn candidate_start_before_slashes_does_not_rescan_large_prefix_per_url() {
        let prefix = " ".repeat(256 * 1024);
        let raw = format!("{prefix}//example.com/path");
        let slash = prefix.len();
        let started = std::time::Instant::now();
        for _ in 0..20_000 {
            assert_eq!(candidate_start_before_slashes(&raw, slash), Some(slash));
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "candidate_start_before_slashes 必须只检查末尾少数字节，禁止重复扫描整个前缀"
        );
    }
}
