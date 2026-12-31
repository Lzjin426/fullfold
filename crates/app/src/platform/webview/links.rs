//! 网页快照外链与平台交互按钮：相对路径补全、协议白名单与系统浏览器跳转。
//!
//! 快照页通过自定义协议加载，页面里的相对链接若直接交给 WebView 会被解析成
//! `fullfold://localhost/...` 并困在离线页里。这里把补全规则收敛为纯函数供
//! 宿主测试，并把同一份注入脚本（带剪藏 `source_url`）嵌到快照 HTML 头部：
//! - `<a>` 链接：补全相对路径后交给系统默认浏览器，仅放行 http/https；
//! - 平台按钮：优先解析 `data-url` / `href` / `role=link` 等真实目标，
//!   解析不出时兜底打开原网页并提示；页内 `#anchor` 保留平滑滚动；
//! - 阅读标注（`ff-hl` / 标注浮条）、划词复制与图片预览点击一律优先让行。

/// 快照页点击后的跳转裁决。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SnapshotOpenAction {
    /// 页内 `#anchor`：不拦截，交给浏览器原地滚动。
    InPageAnchor,
    /// 打开系统默认浏览器；`fallback` 表示兜底回原网页。
    External { url: String, fallback: bool },
    /// 危险协议 / 无法解析：拦下，不打开。
    Deny,
}

/// 快照页 → 宿主的打开外链 IPC 消息。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotOpenMessage {
    pub url: String,
    pub fallback: bool,
}

fn strip_url_controls(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_ascii_control())
        .collect::<String>()
        .trim()
        .to_string()
}

fn explicit_scheme(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && !c.is_ascii_control())
        .collect();
    let lower = cleaned.to_ascii_lowercase();
    let colon = lower.find(':')?;
    let before = &lower[..colon];
    if !before.is_empty()
        && before
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        Some(before.to_string())
    } else {
        None
    }
}

/// 宿主最终闸门：只允许 http/https 绝对地址，且不含控制字符。
pub fn safe_snapshot_external(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_ascii_control()) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))?;
    if rest.is_empty() || rest.chars().all(|c| c == '/') {
        return None;
    }
    Some(trimmed.replace(' ', "%20"))
}

fn split_base(base: &str) -> Option<(&str, &str)> {
    let scheme_end = base.find("://")?;
    let scheme = &base[..scheme_end];
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let after = &base[scheme_end + 3..];
    let origin_end = after.find('/').unwrap_or(after.len());
    let origin = &base[..scheme_end + 3 + origin_end];
    let path = if origin_end < after.len() {
        let rest = &after[origin_end..];
        rest.split(['?', '#']).next().unwrap_or("/")
    } else {
        "/"
    };
    Some((origin, if path.is_empty() { "/" } else { path }))
}

fn normalize_path(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    format!("/{}", out.join("/"))
}

fn resolve_relative(raw: &str, base: &str) -> Option<String> {
    let (origin, base_path) = split_base(base.trim())?;
    if raw.starts_with('#') {
        return Some(format!("{origin}{base_path}{raw}"));
    }
    if let Some(rest) = raw.strip_prefix("//") {
        let scheme = origin.split_once("://").map(|(s, _)| s).unwrap_or("https");
        return Some(format!("{scheme}://{rest}"));
    }
    let suffix_at = raw.find(['?', '#']).unwrap_or(raw.len());
    let (path_part, suffix) = raw.split_at(suffix_at);
    if raw.starts_with('?') {
        return Some(format!("{origin}{base_path}{raw}"));
    }
    if path_part.is_empty() {
        return Some(format!("{origin}{base_path}{suffix}"));
    }
    let full_path = if path_part.starts_with('/') {
        normalize_path(path_part)
    } else {
        let dir = base_path
            .rfind('/')
            .map(|ix| &base_path[..=ix])
            .unwrap_or("/");
        normalize_path(&format!("{dir}{path_part}"))
    };
    Some(format!("{origin}{full_path}{suffix}"))
}

/// 把快照内链接补全成绝对 URL；只接受 http/https，页内 `#anchor` 返回 `None`。
pub fn resolve_snapshot_url(raw: &str, source_url: Option<&str>) -> Option<String> {
    let raw = strip_url_controls(raw);
    if raw.is_empty() || raw.starts_with('#') {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return safe_snapshot_external(&raw);
    }
    if explicit_scheme(&raw).is_some() {
        // javascript: / file: / data: / mailto: 等非白名单协议一律拒绝。
        return None;
    }
    let base = strip_url_controls(source_url?);
    let resolved = resolve_relative(&raw, &base)?;
    safe_snapshot_external(&resolved)
}

/// 普通 `<a>` 链接点击裁决：`#anchor` 放行页内滚动，其余只放行 http/https。
pub fn snapshot_link_action(href: &str, source_url: Option<&str>) -> SnapshotOpenAction {
    let raw = strip_url_controls(href);
    if raw.is_empty() {
        return SnapshotOpenAction::Deny;
    }
    if raw.starts_with('#') {
        return SnapshotOpenAction::InPageAnchor;
    }
    match resolve_snapshot_url(&raw, source_url) {
        Some(url) => SnapshotOpenAction::External {
            url,
            fallback: false,
        },
        None => SnapshotOpenAction::Deny,
    }
}

fn append_fragment(source: &str, fragment: &str) -> String {
    let base = source.split('#').next().unwrap_or(source);
    if fragment == "#" {
        base.to_string()
    } else {
        format!("{base}{fragment}")
    }
}

/// 平台交互按钮点击裁决：依次尝试按钮携带的目标地址（`data-url` / `href` 等），
/// 解析不出更细子链接时统一兜底跳回原网页 `source_url`。
pub fn snapshot_button_action(candidates: &[&str], source_url: Option<&str>) -> SnapshotOpenAction {
    let source = source_url
        .map(strip_url_controls)
        .and_then(|s| safe_snapshot_external(&s));
    for candidate in candidates {
        let raw = strip_url_controls(candidate);
        if raw.is_empty() {
            continue;
        }
        if raw == "#" {
            continue;
        }
        if raw.starts_with('#') {
            if let Some(base) = &source {
                return SnapshotOpenAction::External {
                    url: append_fragment(base, &raw),
                    fallback: false,
                };
            }
            continue;
        }
        if let Some(url) = resolve_snapshot_url(&raw, source.as_deref()) {
            return SnapshotOpenAction::External {
                url,
                fallback: false,
            };
        }
    }
    match source {
        Some(url) => SnapshotOpenAction::External {
            url,
            fallback: true,
        },
        None => SnapshotOpenAction::Deny,
    }
}

/// 解析快照页发来的打开外链 IPC；宿主再次执行协议白名单。
pub fn parse_open_external_message(raw: &str) -> Option<SnapshotOpenMessage> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    if value.get("type")?.as_str()? != "open-external" {
        return None;
    }
    let url = safe_snapshot_external(value.get("url")?.as_str()?)?;
    let fallback = value
        .get("fallback")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    Some(SnapshotOpenMessage { url, fallback })
}

/// 注入快照页的链接/按钮脚本模板（`__SOURCE_URL__` 由宿主填入 JSON 字符串或 null）。
const SNAPSHOT_LINKS_JS_TEMPLATE: &str = r#"(function () {
  if (window.__ffSnapshotLinks) { return; }
  window.__ffSnapshotLinks = true;
  var BASE = __SOURCE_URL__;
  function clean(raw) {
    try { raw = String(raw == null ? '' : raw); } catch (e) { return ''; }
    return raw.replace(/[\u0000-\u001f\u007f]/g, '').trim();
  }
  function isHttp(u) { return /^https?:\/\//i.test(u); }
  function validSource(u) { return typeof u === 'string' && isHttp(u); }
  function schemeOf(raw) {
    var m = /^([a-zA-Z][a-zA-Z0-9+.-]*):/.exec(raw);
    return m ? m[1].toLowerCase() : null;
  }
  function splitBase() {
    if (!validSource(BASE)) { return null; }
    var ix = BASE.indexOf('://');
    var scheme = BASE.slice(0, ix).toLowerCase();
    var rest = BASE.slice(ix + 3);
    var slash = rest.indexOf('/');
    var origin = scheme + '://' + (slash < 0 ? rest : rest.slice(0, slash));
    var path = slash < 0 ? '/' : rest.slice(slash);
    path = path.split('#')[0].split('?')[0] || '/';
    return { origin: origin, path: path };
  }
  function normalizePath(path) {
    var out = [];
    var parts = path.split('/');
    for (var i = 0; i < parts.length; i++) {
      var p = parts[i];
      if (!p || p === '.') { continue; }
      if (p === '..') { out.pop(); continue; }
      out.push(p);
    }
    return '/' + out.join('/');
  }
  function resolveRelative(raw) {
    var b = splitBase();
    if (!b) { return null; }
    if (raw.charAt(0) === '#') { return b.origin + b.path + raw; }
    if (raw.slice(0, 2) === '//') {
      return b.origin.split('://')[0] + ':' + raw;
    }
    var suffixAt = raw.search(/[?#]/);
    var suffix = '';
    var pathPart = raw;
    if (suffixAt >= 0) {
      suffix = raw.slice(suffixAt);
      pathPart = raw.slice(0, suffixAt);
    }
    if (raw.charAt(0) === '?') { return b.origin + b.path + raw; }
    if (!pathPart) { return b.origin + b.path + suffix; }
    if (pathPart.charAt(0) === '/') {
      return b.origin + normalizePath(pathPart) + suffix;
    }
    var dir = b.path.slice(0, b.path.lastIndexOf('/') + 1) || '/';
    return b.origin + normalizePath(dir + pathPart) + suffix;
  }
  function resolveUrl(raw) {
    raw = clean(raw);
    if (!raw || raw.charAt(0) === '#') { return null; }
    var sch = schemeOf(raw);
    if (sch) {
      if (sch !== 'http' && sch !== 'https') { return null; }
      return isHttp(raw) ? raw.replace(/ /g, '%20') : null;
    }
    var abs = resolveRelative(raw);
    return abs && isHttp(abs) ? abs.replace(/ /g, '%20') : null;
  }
  function linkAction(href) {
    var raw = clean(href);
    if (!raw) { return { kind: 'deny' }; }
    if (raw.charAt(0) === '#') { return { kind: 'anchor' }; }
    var url = resolveUrl(raw);
    return url ? { kind: 'open', url: url, fallback: false } : { kind: 'deny' };
  }
  function buttonCandidate(raw) {
    raw = clean(raw);
    if (!raw) { return null; }
    if (raw.charAt(0) === '#') {
      if (raw === '#' || !validSource(BASE)) { return null; }
      var base = BASE.split('#')[0];
      return base + raw;
    }
    return resolveUrl(raw);
  }
  function buttonAction(candidates) {
    for (var i = 0; i < candidates.length; i++) {
      var url = buttonCandidate(candidates[i]);
      if (url) { return { kind: 'open', url: url, fallback: false }; }
    }
    if (validSource(BASE)) { return { kind: 'open', url: BASE, fallback: true }; }
    return { kind: 'deny' };
  }
  function isAnnoEvent(ev) {
    var path = ev && ev.composedPath ? ev.composedPath() : null;
    if (path) {
      for (var i = 0; i < path.length; i++) {
        var n = path[i];
        if (n && n.nodeType === 1) {
          var tag = n.tagName ? String(n.tagName).toUpperCase() : '';
          if (tag === 'FF-HL') { return true; }
          if (n.getAttribute && (n.getAttribute('data-ff-hl-id') || n.getAttribute('data-ff-anno-ui') !== null)) {
            return true;
          }
        }
      }
    }
    var t = ev && ev.target;
    if (t && t.closest && t.closest('ff-hl,[data-ff-anno-ui]')) { return true; }
    return false;
  }
  function selectionActive() {
    try {
      var sel = window.getSelection ? window.getSelection() : null;
      if (sel && !sel.isCollapsed) {
        var text = sel.toString ? sel.toString() : '';
        if (String(text).trim()) { return true; }
      }
    } catch (e) {}
    return false;
  }
  var downX = null, downY = null, moved = false;
  function trackDown(ev) {
    if (!ev || ev.button !== 0) { downX = null; return; }
    downX = typeof ev.clientX === 'number' ? ev.clientX : null;
    downY = typeof ev.clientY === 'number' ? ev.clientY : null;
    moved = false;
  }
  function trackMove(ev) {
    if (downX === null || !ev) { return; }
    var x = typeof ev.clientX === 'number' ? ev.clientX : downX;
    var y = typeof ev.clientY === 'number' ? ev.clientY : downY;
    if (Math.abs(x - downX) > 4 || Math.abs(y - downY) > 4) { moved = true; }
  }
  function trackUp() { downX = null; }
  var BUTTON_SELECTOR = 'button, [role="button"], [role="link"], input[type="button"], input[type="submit"], [data-url], [data-href], [data-link], [data-target], [data-item-url], [data-testid*="like"], [data-testid*="reply"], [data-testid*="share"], [data-testid*="follow"], [data-testid*="comment"], [data-testid*="repost"], [data-testid*="favorite"], [data-testid*="bookmark"]';
  function buttonCandidates(el) {
    var out = [];
    var names = ['data-url', 'data-href', 'data-link', 'data-target', 'data-item-url', 'href', 'formaction'];
    for (var i = 0; i < names.length; i++) {
      if (el.getAttribute) {
        var v = el.getAttribute(names[i]);
        if (v && clean(v)) { out.push(v); }
      }
    }
    var inner = el.querySelector ? el.querySelector('a[href]') : null;
    if (inner && inner.getAttribute) {
      var h = inner.getAttribute('href');
      if (h && clean(h)) { out.push(h); }
    }
    return out;
  }
  function block(ev) {
    if (ev.preventDefault) { ev.preventDefault(); }
    if (ev.stopPropagation) { ev.stopPropagation(); }
  }
  function openExternal(ev, url, fallback) {
    try {
      if (!window.ipc || !window.ipc.postMessage) { return false; }
      window.ipc.postMessage(JSON.stringify({ type: 'open-external', url: url, fallback: !!fallback }));
    } catch (e) { return false; }
    block(ev);
    return true;
  }
  function handle(ev, allowAux) {
    if (!ev) { return false; }
    if (ev.button !== undefined && ev.button !== 0 && !(allowAux && ev.button === 1)) { return false; }
    if (ev.defaultPrevented) { return false; }
    if (isAnnoEvent(ev)) { return false; }
    if (selectionActive()) { return false; }
    if (ev.type === 'click' && moved) { return false; }
    var target = ev.target;
    if (!target || !target.closest) { return false; }
    var link = target.closest('a[href]');
    if (link) {
      var action = linkAction(link.getAttribute('href'));
      if (action.kind === 'anchor') { return false; }
      if (action.kind === 'open') { return openExternal(ev, action.url, false); }
      block(ev);
      return true;
    }
    var btn = target.closest(BUTTON_SELECTOR);
    if (!btn || btn.disabled) { return false; }
    var baction = buttonAction(buttonCandidates(btn));
    if (baction.kind === 'open') { return openExternal(ev, baction.url, baction.fallback); }
    block(ev);
    return true;
  }
  function onClick(ev) { handle(ev, false); }
  function onAuxClick(ev) { if (ev && ev.button === 1) { handle(ev, true); } }
  function rewriteAnchors() {
    if (!document.querySelectorAll) { return; }
    var links = document.querySelectorAll('a[href]');
    for (var i = 0; i < links.length; i++) {
      var a = links[i];
      var raw = a.getAttribute('href');
      var c = clean(raw);
      if (!c || c.charAt(0) === '#') { continue; }
      var url = resolveUrl(c);
      if (url) { a.setAttribute('href', url); }
    }
  }
  function boot() {
    rewriteAnchors();
    document.addEventListener('click', onClick, true);
    document.addEventListener('auxclick', onAuxClick, true);
    document.addEventListener('mousedown', trackDown, true);
    document.addEventListener('mousemove', trackMove, true);
    document.addEventListener('mouseup', trackUp, true);
  }
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', boot, { once: true });
  } else {
    boot();
  }
})();"#;

/// 生成带剪藏来源地址的快照外链脚本。
pub fn snapshot_links_js(source_url: Option<&str>) -> String {
    let base = match source_url.map(str::trim).filter(|s| !s.is_empty()) {
        Some(url) => serde_json::to_string(url)
            .unwrap_or_else(|_| "null".into())
            .replace('<', "\\u003c")
            .replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029"),
        None => "null".into(),
    };
    SNAPSHOT_LINKS_JS_TEMPLATE.replace("__SOURCE_URL__", &base)
}

const BRIDGE_MARKER: &str = "/*fullfold-snapshot-links*/";

/// 把外链/按钮桥接脚本注入快照 HTML 头部（无 `<head>` 时兜底插到文档开头）。
pub fn inject_snapshot_bridge_html(html: &str, source_url: Option<&str>) -> String {
    if html.contains(BRIDGE_MARKER) {
        return html.to_string();
    }
    let script = snapshot_links_js(source_url).replace("</script", "<\\/script");
    let tag = format!("<script data-ff-snapshot-links=\"1\">{BRIDGE_MARKER}{script}</script>");
    let lower = html.to_ascii_lowercase();
    if let Some(head) = lower.find("<head") {
        if let Some(gt) = html[head..].find('>') {
            let at = head + gt + 1;
            return format!("{}{}{}", &html[..at], tag, &html[at..]);
        }
    }
    if let Some(html_tag) = lower.find("<html") {
        if let Some(gt) = html[html_tag..].find('>') {
            let at = html_tag + gt + 1;
            return format!("{}{}{}", &html[..at], tag, &html[at..]);
        }
    }
    format!("{tag}{html}")
}

#[cfg(not(target_family = "wasm"))]
pub(crate) use super::snapshot_temp::sanitized_snapshot_open_path;
#[cfg(all(test, not(target_family = "wasm")))]
pub(crate) use super::snapshot_temp::cleanup_snapshot_open_copies;
/// 请求路径是否快照入口 HTML。
pub fn is_snapshot_html(path: &std::path::Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("snapshot.html"))
}

/// 读取快照 HTML 并注入外链桥接脚本（原生 WebView 协议应答用）。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn respond_snapshot_html(
    path: &std::path::Path,
    source_url: Option<&str>,
) -> wry::http::Response<std::borrow::Cow<'static, [u8]>> {
    let response = |body: String| {
        wry::http::Response::builder()
            .status(200)
            .header("Content-Type", "text/html; charset=utf-8")
            .header("Cache-Control", "no-store")
            .body(std::borrow::Cow::Owned(body.into_bytes()))
            .unwrap_or_else(|_| {
                wry::http::Response::builder()
                    .status(500)
                    .body(std::borrow::Cow::Borrowed(&b"response error"[..]))
                    .expect("静态应答构造")
            })
    };
    match std::fs::read_to_string(path) {
        Ok(html) => {
            match fullfold_core::project_public_snapshot_html(&html) {
                fullfold_core::PublicText::Safe(cleaned) => {
                    response(inject_snapshot_bridge_html(&cleaned, source_url))
                }
                fullfold_core::PublicText::Quarantined(_) => {
                    response(quarantine_snapshot_page())
                }
            }
        }
        Err(_) => wry::http::Response::builder()
            .status(404)
            .header("Content-Type", "text/plain; charset=utf-8")
            .body(std::borrow::Cow::Borrowed(&b"not found"[..]))
            .expect("静态应答构造"),
    }
}

/// 旧快照无法安全解析时返回的安全提示页（绝不回退原 HTML 或任何原文）。
pub(crate) fn quarantine_snapshot_page() -> String {
    fn escape(text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    }
    let title = escape(crate::i18n::t(fullfold_core::QUARANTINE_NOTICE_TITLE));
    let body = escape(crate::i18n::t(fullfold_core::QUARANTINE_NOTICE_BODY));
    format!(
        concat!(
            "<!doctype html><html><head><meta charset=\"utf-8\">",
            "<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">",
            "<title>{title}</title><style>",
            "html,body{{margin:0;height:100%;background:#f6f5f2;color:#1f2328;",
            "font-family:-apple-system,BlinkMacSystemFont,'Segoe UI','Microsoft YaHei UI',sans-serif;}}",
            "main{{min-height:100%;display:flex;flex-direction:column;align-items:center;",
            "justify-content:center;gap:14px;padding:32px;box-sizing:border-box;text-align:center;}}",
            "h1{{margin:0;font-size:18px;font-weight:600;}}",
            "p{{margin:0;max-width:560px;font-size:13px;line-height:1.7;color:#5b6270;}}",
            "</style></head><body><main><h1>{title}</h1><p>{body}</p></main></body></html>"
        ),
        title = title,
        body = body
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "https://example.com/posts/2026/hello?from=app#top";

    #[test]
    fn resolves_relative_snapshot_links_against_source_url() {
        assert_eq!(
            resolve_snapshot_url("/about", Some("https://example.com/posts/1")).as_deref(),
            Some("https://example.com/about")
        );
        assert_eq!(
            resolve_snapshot_url("author/42", Some("https://example.com/posts/1")).as_deref(),
            Some("https://example.com/posts/author/42")
        );
        assert_eq!(
            resolve_snapshot_url("../user?x=1#bio", Some("https://example.com/posts/deep/1"))
                .as_deref(),
            Some("https://example.com/posts/user?x=1#bio")
        );
        assert_eq!(
            resolve_snapshot_url("?page=2", Some("https://example.com/posts/1#top")).as_deref(),
            Some("https://example.com/posts/1?page=2")
        );
        assert_eq!(
            resolve_snapshot_url("//cdn.example.com/a", Some("https://example.com/x")).as_deref(),
            Some("https://cdn.example.com/a")
        );
        assert_eq!(
            resolve_snapshot_url("http://example.org/a", Some("https://example.com")).as_deref(),
            Some("http://example.org/a")
        );
        assert_eq!(
            snapshot_link_action(SOURCE, Some(SOURCE)),
            SnapshotOpenAction::External {
                url: SOURCE.to_string(),
                fallback: false
            }
        );
    }

    #[test]
    fn rejects_dangerous_or_non_http_snapshot_links() {
        for href in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            " java\nscript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,<script>",
            "vbscript:msgbox(1)",
            "mailto:a@b.com",
            "tel:123",
        ] {
            assert_eq!(
                snapshot_link_action(href, Some(SOURCE)),
                SnapshotOpenAction::Deny,
                "危险/非白名单链接必须拦截：{href}"
            );
            assert!(resolve_snapshot_url(href, Some(SOURCE)).is_none(), "{href}");
        }
        assert_eq!(
            snapshot_link_action("#comments", Some(SOURCE)),
            SnapshotOpenAction::InPageAnchor
        );
        assert_eq!(
            snapshot_link_action("author/1", None),
            SnapshotOpenAction::Deny,
            "缺少 source_url 时相对路径无法补全"
        );
        assert!(safe_snapshot_external("javascript:alert(1)").is_none());
        assert!(safe_snapshot_external("file:///tmp/a").is_none());
        assert!(safe_snapshot_external("https://").is_none());
        assert_eq!(
            safe_snapshot_external("https://example.com/a b").as_deref(),
            Some("https://example.com/a%20b")
        );
    }

    #[test]
    fn button_intent_prefers_real_target_and_falls_back_to_source() {
        assert_eq!(
            snapshot_button_action(&["data-url", "/author/7"][1..], Some(SOURCE)),
            SnapshotOpenAction::External {
                url: "https://example.com/author/7".into(),
                fallback: false
            }
        );
        assert_eq!(
            snapshot_button_action(&["#comments"], Some(SOURCE)),
            SnapshotOpenAction::External {
                url: "https://example.com/posts/2026/hello?from=app#comments".into(),
                fallback: false
            }
        );
        assert_eq!(
            snapshot_button_action(&["https://example.com/full/post"], Some(SOURCE)),
            SnapshotOpenAction::External {
                url: "https://example.com/full/post".into(),
                fallback: false
            }
        );
        // javascript: / 空值 / 无法解析都只能兜底回原网页。
        assert_eq!(
            snapshot_button_action(&["javascript:void(0)", "", "#"], Some(SOURCE)),
            SnapshotOpenAction::External {
                url: SOURCE.into(),
                fallback: true
            }
        );
        assert_eq!(
            snapshot_button_action(&[], Some(SOURCE)),
            SnapshotOpenAction::External {
                url: SOURCE.into(),
                fallback: true
            }
        );
        assert_eq!(snapshot_button_action(&["/x"], None), SnapshotOpenAction::Deny);
        assert_eq!(
            snapshot_button_action(&[], Some("javascript:alert(1)")),
            SnapshotOpenAction::Deny
        );
    }

    #[test]
    fn parses_open_external_ipc_with_whitelist() {
        assert_eq!(
            parse_open_external_message(
                r#"{"type":"open-external","url":"https://example.com/a","fallback":true}"#
            ),
            Some(SnapshotOpenMessage {
                url: "https://example.com/a".into(),
                fallback: true
            })
        );
        assert_eq!(
            parse_open_external_message(r#"{"type":"open-external","url":"https://example.com/b"}"#),
            Some(SnapshotOpenMessage {
                url: "https://example.com/b".into(),
                fallback: false
            })
        );
        for raw in [
            r#"{"type":"open-external","url":"javascript:alert(1)"}"#,
            r#"{"type":"open-external","url":"file:///etc/passwd"}"#,
            r#"{"type":"open-external","url":""}"#,
            r#"{"type":"scroll","f":0.5}"#,
            "not json",
        ] {
            assert_eq!(parse_open_external_message(raw), None, "{raw}");
        }
    }

    #[test]
    fn injects_bridge_script_and_source_url_into_snapshot_html() {
        let html = "<!doctype html><html><head><meta charset=\"utf-8\"><title>x</title></head><body><a href=\"/a\">a</a></body></html>";
        let out = inject_snapshot_bridge_html(html, Some("https://example.com/p/1"));
        assert!(out.contains(BRIDGE_MARKER));
        assert!(out.contains("\"https://example.com/p/1\""));
        assert!(out.find(BRIDGE_MARKER).unwrap() < out.find("</head>").unwrap());
        // 幂等：重复注入不会叠加脚本。
        assert_eq!(inject_snapshot_bridge_html(&out, Some("https://example.com/p/1")), out);
        // 无 head 的片段兜底前置，绝不丢正文。
        let bare = "<p>正文</p>";
        let injected = inject_snapshot_bridge_html(bare, None);
        assert!(injected.starts_with("<script"));
        assert!(injected.ends_with(bare));
        // 来源地址里的 `</script>` 不会截断脚本标签。
        let tricky = inject_snapshot_bridge_html(html, Some("https://e.com/</script><x>"));
        assert_eq!(tricky.matches("</script>").count(), 1, "{tricky}");
    }

    #[test]
    fn bridge_script_covers_anchor_preview_and_annotation_guards() {
        let js = snapshot_links_js(Some(SOURCE));
        assert!(js.contains("ff-hl"));
        assert!(js.contains("data-ff-anno-ui"));
        assert!(js.contains("selectionActive"));
        assert!(js.contains("open-external"));
        assert!(js.contains("data-url"));
        assert!(js.contains("role=\"link\"") || js.contains("role=\"button\""));
        assert!(js.contains("rewriteAnchors"));
        assert!(!js.contains("__SOURCE_URL__"));
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/snapshot_links_tests.rs"]
mod snapshot_links_tests;
