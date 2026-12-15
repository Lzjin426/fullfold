//! 网页快照标注双向同步：注入脚本、上下文 8 色/样式渲染与 IPC 解析。
//!
//! 快照页的原生子窗口恒压在 GPUI 之上，因此浮条必须用 Closed Shadow DOM
//! 在 WebView 内部渲染；所有样式以内联 `!important` 落到 `<ff-hl>` 上，既
//! 不受宿主站点 CSS 污染，也不强制 `surroundContents` 破坏跨元素 DOM。

use fullfold_core::highlight::{HighlightStyle, HIGHLIGHT_COLORS};

use crate::api::Highlight;

/// 快照页标注脚本模板（无外部依赖、兼容 WebView2 / WKWebView）。
const ANNOTATIONS_JS: &str = r#"(function () {
  if (window.__ffAnno) { return; }
  var state = { payload: null, host: null, shadow: null, activeId: null, pillMode: null, pillAnchor: null, pendingStyle: 'highlight', pendingColor: 'yellow', noteOpen: false };

  function post(obj) {
    try { if (window.ipc && window.ipc.postMessage) { window.ipc.postMessage(JSON.stringify(obj)); } } catch (e) {}
  }
  function rgb(hex) {
    var h = String(hex || '').replace('#', '');
    if (h.length === 3) { h = h[0] + h[0] + h[1] + h[1] + h[2] + h[2]; }
    var n = parseInt(h, 16);
    if (isNaN(n)) { return [128, 128, 128]; }
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  }
  function rgba(hex, a) {
    var c = rgb(hex);
    return 'rgba(' + c[0] + ',' + c[1] + ',' + c[2] + ',' + a + ')';
  }
  function colorSpec(key) {
    var p = state.payload || {};
    var list = p.palette || [];
    var k = String(key || 'yellow').toLowerCase();
    if (k === 'coral') { k = 'red'; }
    for (var i = 0; i < list.length; i++) {
      if (list[i].key === k) { return list[i]; }
    }
    return list[0] || { key: 'yellow', dot: '#EAB308', lightBg: '#FACC15', lightBgAlpha: 0.34, darkBg: '#FACC15', darkBgAlpha: 0.24, lightLine: '#CA8A04', darkLine: '#FACC15', lightHaloAlpha: 0.22, darkHaloAlpha: 0.18 };
  }
  function palette() {
    var p = state.payload || {};
    var out = [];
    (p.palette || []).forEach(function (c) {
      out.push({
        key: c.key, label: c.label || c.key, dot: c.dot,
        bg: p.dark ? rgba(c.darkBg, c.darkBgAlpha) : rgba(c.lightBg, c.lightBgAlpha),
        line: p.dark ? rgba(c.darkLine, 1) : rgba(c.lightLine, 1),
        halo: p.dark ? rgba(c.darkBg, c.darkHaloAlpha) : rgba(c.lightBg, c.lightHaloAlpha)
      });
    });
    return out;
  }
  function col(key, kind) {
    var p = state.payload || {};
    var c = colorSpec(key);
    if (kind === 'bg') { return p.dark ? rgba(c.darkBg, c.darkBgAlpha) : rgba(c.lightBg, c.lightBgAlpha); }
    if (kind === 'line') { return p.dark ? rgba(c.darkLine, 1) : rgba(c.lightLine, 1); }
    if (kind === 'halo') { return p.dark ? rgba(c.darkBg, c.darkHaloAlpha) : rgba(c.lightBg, c.lightHaloAlpha); }
    return rgba(c.dot, 1);
  }
  function applyStyle(el, hl) {
    var style = hl.style || 'highlight';
    var line = col(hl.color, 'line');
    el.setAttribute('data-ff-hl-id', hl.id);
    el.setAttribute('data-ff-style', style);
    el.setAttribute('data-ff-color', hl.color || 'yellow');
    el.style.setProperty('cursor', 'pointer', 'important');
    el.style.setProperty('border-radius', '2px', 'important');
    if (style === 'underline') {
      el.style.setProperty('background-image', 'linear-gradient(transparent calc(100% - 2px), ' + line + ' calc(100% - 2px))', 'important');
      el.style.setProperty('background-repeat', 'no-repeat', 'important');
      el.style.setProperty('background-size', '100% 100%', 'important');
      el.style.setProperty('padding', '1px 0', 'important');
    } else if (style === 'wavy') {
      el.style.setProperty('text-decoration', 'underline wavy ' + line, 'important');
      el.style.setProperty('text-decoration-thickness', '1.8px', 'important');
      el.style.setProperty('text-underline-offset', '4px', 'important');
      el.style.setProperty('text-decoration-skip-ink', 'none', 'important');
    } else {
      el.style.setProperty('background-color', col(hl.color, 'bg'), 'important');
      el.style.setProperty('padding', '1px 0', 'important');
      el.style.setProperty('box-decoration-break', 'clone', 'important');
      el.style.setProperty('-webkit-box-decoration-break', 'clone', 'important');
    }
  }
  function unwrapAll() {
    var nodes = document.querySelectorAll('ff-hl');
    for (var i = 0; i < nodes.length; i++) {
      var el = nodes[i];
      var parent = el.parentNode;
      if (!parent) { continue; }
      while (el.firstChild) { parent.insertBefore(el.firstChild, el); }
      parent.removeChild(el);
    }
    var body = document.body;
    if (body && body.normalize) { body.normalize(); }
  }
  function textIndex() {
    var chars = [];
    var owners = [];
    if (!document.body) { return { chars: chars, owners: owners }; }
    var skip = { SCRIPT: 1, STYLE: 1, NOSCRIPT: 1, TEXTAREA: 1, OPTION: 1 };
    var walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT, {
      acceptNode: function (node) {
        var p = node.parentElement;
        while (p) {
          if (skip[p.tagName]) { return NodeFilter.FILTER_REJECT; }
          p = p.parentElement;
        }
        return node.nodeValue ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT;
      }
    });
    var lastSpace = true;
    var node = walker.nextNode();
    while (node) {
      var text = node.nodeValue;
      for (var i = 0; i < text.length; i++) {
        var ch = text[i];
        if (/\s/.test(ch)) {
          if (lastSpace) { continue; }
          ch = ' ';
          lastSpace = true;
        } else {
          lastSpace = false;
        }
        chars.push(ch);
        owners.push([node, i]);
      }
      node = walker.nextNode();
    }
    if (chars.length && chars[chars.length - 1] === ' ') {
      chars.pop();
      owners.pop();
    }
    return { chars: chars, owners: owners };
  }
  function norm(text) {
    return String(text || '').replace(/\s+/g, ' ').trim();
  }
  function commonSuffix(a, b) {
    var n = Math.min(a.length, b.length);
    var i = 0;
    while (i < n && a[a.length - 1 - i] === b[b.length - 1 - i]) { i++; }
    return i;
  }
  function commonPrefix(a, b) {
    var n = Math.min(a.length, b.length);
    var i = 0;
    while (i < n && a[i] === b[i]) { i++; }
    return i;
  }
  function findQuote(hay, quote, prefix, suffix, relPos) {
    if (!quote) { return null; }
    var best = null;
    var from = 0;
    while (from <= hay.length) {
      var pos = hay.indexOf(quote, from);
      if (pos < 0) { break; }
      var before = hay.slice(Math.max(0, pos - 64), pos);
      var after = hay.slice(pos + quote.length, pos + quote.length + 64);
      var score = commonSuffix(before, prefix || '') + commonPrefix(after, suffix || '');
      var dist = Math.abs(pos - (relPos || 0));
      var rank = score * 1000000 - dist;
      if (!best || rank > best.rank) { best = { pos: pos, rank: rank }; }
      from = pos + Math.max(1, quote.length);
    }
    return best ? best.pos : null;
  }
  function renderHighlights() {
    unwrapAll();
    var p = state.payload;
    if (!p || !p.highlights || !p.highlights.length) { return; }
    var idx = textIndex();
    var hay = idx.chars.join('');
    var list = p.highlights;
    for (var h = 0; h < list.length; h++) {
      var hl = list[h];
      var q = norm(hl.quote);
      if (!q) { continue; }
      var pos = findQuote(hay, q, norm(hl.prefix), norm(hl.suffix), hl.rel_pos || 0);
      if (pos === null) { continue; }
      var end = pos + q.length;
      var groups = [];
      var cur = null;
      for (var k = pos; k < end; k++) {
        var owner = idx.owners[k];
        if (!owner) { continue; }
        if (!cur || cur.node !== owner[0]) {
          cur = { node: owner[0], start: owner[1], end: owner[1] + 1 };
          groups.push(cur);
        } else {
          cur.end = owner[1] + 1;
        }
      }
      for (var g = groups.length - 1; g >= 0; g--) {
        var grp = groups[g];
        var node = grp.node;
        if (!node || !node.parentNode) { continue; }
        var value = node.nodeValue || '';
        var s = Math.max(0, Math.min(value.length, grp.start));
        var e = Math.max(s, Math.min(value.length, grp.end));
        if (e <= s) { continue; }
        var target = node;
        if (e < target.nodeValue.length) { target.splitText(e); }
        if (s > 0) { target = target.splitText(s); }
        var el = document.createElement('ff-hl');
        applyStyle(el, hl);
        target.parentNode.insertBefore(el, target);
        el.appendChild(target);
      }
    }
  }
  function ensurePillHost() {
    if (state.host && document.documentElement.contains(state.host)) { return; }
    var host = document.createElement('div');
    host.setAttribute('data-ff-anno-ui', '1');
    host.style.cssText = 'position:fixed;left:0;top:0;width:0;height:0;z-index:2147483647;pointer-events:none;';
    document.documentElement.appendChild(host);
    state.host = host;
    state.shadow = host.attachShadow({ mode: 'closed' });
    var style = document.createElement('style');
    style.textContent = '.ff-pill{position:fixed;pointer-events:auto;display:flex;align-items:center;gap:3px;height:36px;padding:0 7px;border-radius:10px;white-space:nowrap;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI","Microsoft YaHei UI",sans-serif;}' +
      '.ff-btn{width:25px;height:25px;border:none;border-radius:6px;background:transparent;cursor:pointer;font-size:12px;font-weight:600;display:inline-flex;align-items:center;justify-content:center;}' +
      '.ff-dot{width:14px;height:14px;border-radius:50%;border:none;padding:0;cursor:pointer;}' +
      '.ff-act{height:25px;padding:0 7px;border:none;border-radius:6px;background:transparent;cursor:pointer;font-size:12px;font-weight:500;}' +
      '.ff-sep{width:1px;height:15px;margin:0 3px;}' +
      '.ff-box{position:fixed;pointer-events:auto;border-radius:10px;padding:9px 10px;display:flex;flex-direction:column;gap:6px;}' +
      '.ff-ta{width:240px;height:56px;resize:none;border-radius:7px;padding:6px 8px;font:inherit;font-size:12.5px;line-height:1.45;outline:none;}';
    state.shadow.appendChild(style);
  }
  function hidePill() {
    state.pillMode = null;
    state.activeId = null;
    state.noteOpen = false;
    if (state.shadow) {
      var old = state.shadow.querySelectorAll('.ff-pill,.ff-box');
      for (var i = 0; i < old.length; i++) { old[i].remove(); }
    }
  }
  function closePill() {
    state.pillMode = null;
    state.activeId = null;
    state.noteOpen = false;
    if (state.shadow) {
      var old = state.shadow.querySelectorAll('.ff-pill,.ff-box');
      for (var i = 0; i < old.length; i++) { old[i].remove(); }
    }
  }
  function toggleHalo(id, on) {
    var nodes = document.querySelectorAll('ff-hl[data-ff-hl-id="' + String(id).replace(/"/g, '') + '"]');
    for (var i = 0; i < nodes.length; i++) {
      var el = nodes[i];
      var style = el.getAttribute('data-ff-style') || 'highlight';
      var color = el.getAttribute('data-ff-color') || 'yellow';
      if (on) {
        if (style === 'highlight') { el.style.setProperty('background-color', col(color, 'halo'), 'important'); }
        else { el.style.setProperty('background-color', col(color, 'halo'), 'important'); }
      } else {
        if (style === 'highlight') { el.style.setProperty('background-color', col(color, 'bg'), 'important'); }
        else { el.style.setProperty('background-color', 'transparent', 'important'); }
      }
    }
  }
  function buildPill(mode, anchor, editHl) {
    ensurePillHost();
    closePill();
    var p = state.payload || {};
    var dark = !!p.dark;
    var bg = dark ? '#252528' : '#ffffff';
    var fg = dark ? '#F5F5F7' : '#1D1D1F';
    var fg2 = dark ? '#A6A6AD' : '#4E4E55';
    var shadow = dark ? '0 12px 30px rgba(0,0,0,.62), 0 0 0 .5px rgba(255,255,255,.14)' : '0 12px 30px rgba(15,23,42,.15), 0 2px 6px rgba(15,23,42,.06)';
    var pill = document.createElement('div');
    pill.className = 'ff-pill';
    pill.style.background = bg;
    pill.style.color = fg;
    pill.style.boxShadow = shadow;
    var activeStyle = mode === 'edit' && editHl ? (editHl.style || 'highlight') : state.pendingStyle;
    var activeColor = mode === 'edit' && editHl ? (editHl.color || 'yellow') : state.pendingColor;
    var styles = [['highlight', 'A'], ['underline', 'A'], ['wavy', '~']];
    styles.forEach(function (item) {
      var b = document.createElement('button');
      b.className = 'ff-btn';
      b.textContent = item[1];
      b.title = item[0];
      b.style.color = activeStyle === item[0] ? fg : fg2;
      b.style.background = activeStyle === item[0] ? (dark ? 'rgba(255,255,255,.13)' : 'rgba(0,0,0,.06)') : 'transparent';
      if (item[0] === 'underline') { b.style.borderBottom = '2px solid ' + (activeStyle === item[0] ? fg : fg2); b.style.borderRadius = '4px'; }
      b.addEventListener('click', function () {
        state.pendingStyle = item[0];
        if (mode === 'edit' && editHl) {
          post({ type: 'hl-update', id: editHl.id, style: item[0] });
          editHl.style = item[0];
        }
        buildPill(mode, anchor, editHl);
      });
      pill.appendChild(b);
    });
    var sep1 = document.createElement('span'); sep1.className = 'ff-sep'; sep1.style.background = dark ? 'rgba(255,255,255,.12)' : 'rgba(15,23,42,.10)'; pill.appendChild(sep1);
    palette().forEach(function (c) {
      var d = document.createElement('button');
      d.className = 'ff-dot';
      d.style.background = c.dot;
      if (activeColor === c.key) { d.style.boxShadow = '0 0 0 1.5px ' + bg + ', 0 0 0 3px ' + fg; }
      d.title = c.label;
      d.addEventListener('click', function () {
        state.pendingColor = c.key;
        if (mode === 'edit' && editHl) {
          post({ type: 'hl-update', id: editHl.id, color: c.key });
          editHl.color = c.key;
        }
        buildPill(mode, anchor, editHl);
      });
      pill.appendChild(d);
    });
    var sep2 = document.createElement('span'); sep2.className = 'ff-sep'; sep2.style.background = dark ? 'rgba(255,255,255,.12)' : 'rgba(15,23,42,.10)'; pill.appendChild(sep2);
    function action(label, fn) {
      var b = document.createElement('button');
      b.className = 'ff-act';
      b.textContent = label;
      b.style.color = fg2;
      b.addEventListener('mouseenter', function () { b.style.background = dark ? 'rgba(255,255,255,.08)' : 'rgba(0,0,0,.05)'; b.style.color = fg; });
      b.addEventListener('mouseleave', function () { b.style.background = 'transparent'; b.style.color = fg2; });
      b.addEventListener('click', fn);
      pill.appendChild(b);
    }
    action(mode === 'edit' && editHl && editHl.note ? 'Edit note' : 'Add note', function () {
      state.noteOpen = true;
      buildPill(mode, anchor, editHl);
    });
    if (mode === 'edit' && editHl) {
      action('Copy', function () {
        try { if (navigator.clipboard) { navigator.clipboard.writeText(editHl.quote || ''); } } catch (e) {}
        closePill();
      });
      action('Del', function () {
        post({ type: 'hl-delete', id: editHl.id });
        closePill();
      });
    }
    var maxX = Math.max(8, window.innerWidth - 430);
    var left = Math.max(8, Math.min(anchor.left + anchor.width / 2 - 200, maxX));
    var top = anchor.top - 44;
    if (top < 8) { top = anchor.bottom + 8; }
    pill.style.left = left + 'px';
    pill.style.top = top + 'px';
    state.shadow.appendChild(pill);

    if (state.noteOpen) {
      var box = document.createElement('div');
      box.className = 'ff-box';
      box.style.background = bg;
      box.style.color = fg;
      box.style.boxShadow = shadow;
      box.style.left = left + 'px';
      box.style.top = (top + 44) + 'px';
      var ta = document.createElement('textarea');
      ta.className = 'ff-ta';
      ta.value = editHl && editHl.note ? editHl.note : '';
      ta.placeholder = 'Write a note…';
      ta.style.background = dark ? 'rgba(255,255,255,.06)' : 'rgba(0,0,0,.04)';
      ta.style.color = fg;
      ta.style.border = '1px solid ' + (dark ? 'rgba(255,255,255,.2)' : 'rgba(15,23,42,.2)');
      box.appendChild(ta);
      var row = document.createElement('div');
      row.style.cssText = 'display:flex;justify-content:flex-end;gap:6px;';
      var save = document.createElement('button');
      save.className = 'ff-act';
      save.textContent = 'Save';
      save.style.background = fg;
      save.style.color = bg;
      save.addEventListener('click', function () {
        var note = ta.value.trim();
        if (mode === 'edit' && editHl) {
          post({ type: 'hl-update', id: editHl.id, note: note });
          editHl.note = note;
          state.noteOpen = false;
          buildPill(mode, anchor, editHl);
        } else if (state.pendingSel) {
          post({ type: 'hl-create', quote: state.pendingSel.quote, prefix: state.pendingSel.prefix, suffix: state.pendingSel.suffix, rel_pos: state.pendingSel.rel_pos, color: state.pendingColor, style: state.pendingStyle, note: note });
          closePill();
        }
      });
      row.appendChild(save);
      box.appendChild(row);
      state.shadow.appendChild(box);
      setTimeout(function () { try { ta.focus(); } catch (e) {} }, 0);
    }
  }
  function selectionInfo() {
    var sel = window.getSelection ? window.getSelection() : null;
    if (!sel || sel.rangeCount === 0 || sel.isCollapsed) { return null; }
    var text = norm(sel.toString());
    if (!text) { return null; }
    var range = sel.getRangeAt(0);
    var rect = range.getBoundingClientRect();
    var idx = textIndex();
    var hay = idx.chars.join('');
    var start = -1;
    try {
      var sr = range.startContainer;
      var so = range.startOffset;
      for (var i = 0; i < idx.owners.length; i++) {
        var o = idx.owners[i];
        if (o[0] === sr && o[1] >= so) { start = i; break; }
        if (sr.nodeType === 3 && o[0] === sr) { start = i; break; }
      }
    } catch (e) {}
    if (start < 0) { start = hay.indexOf(text); }
    if (start < 0) { start = 0; }
    var end = Math.min(hay.length, start + text.length);
    return {
      quote: hay.slice(start, end) || text,
      prefix: hay.slice(Math.max(0, start - 32), start),
      suffix: hay.slice(end, end + 32),
      rel_pos: start,
      rect: rect
    };
  }
  function onMouseUp(ev) {
    if (ev.button !== 0) { return; }
    setTimeout(function () {
      var info = selectionInfo();
      if (!info) { return; }
      state.pendingSel = info;
      state.pendingStyle = 'highlight';
      state.pendingColor = (state.payload && state.payload.default_color) || 'yellow';
      var anchor = { left: info.rect.left, top: info.rect.top, bottom: info.rect.bottom, width: info.rect.width };
      buildPill('create', anchor, null);
    }, 0);
  }
  function onDocumentClick(ev) {
    if (ev.button !== 0 || ev.ctrlKey || ev.metaKey || ev.shiftKey || ev.altKey) { return; }
    var el = ev.target && ev.target.closest ? ev.target.closest('ff-hl') : null;
    if (!el) {
      if (state.pillMode === 'create') { closePill(); }
      return;
    }
    var id = el.getAttribute('data-ff-hl-id');
    if (!id) { return; }
    ev.preventDefault();
    ev.stopPropagation();
    state.activeId = id;
    var hl = null;
    var list = (state.payload && state.payload.highlights) || [];
    for (var i = 0; i < list.length; i++) { if (list[i].id === id) { hl = list[i]; break; } }
    if (!hl) { return; }
    state.pendingStyle = hl.style || 'highlight';
    state.pendingColor = hl.color || 'yellow';
    var rect = el.getBoundingClientRect();
    var anchor = { left: rect.left, top: rect.top, bottom: rect.bottom, width: rect.width };
    post({ type: 'hl-focus', id: id });
    buildPill('edit', anchor, hl);
  }
  function onMouseOver(ev) {
    var el = ev.target && ev.target.closest ? ev.target.closest('ff-hl') : null;
    if (el && el.getAttribute('data-ff-hl-id')) { toggleHalo(el.getAttribute('data-ff-hl-id'), true); }
  }
  function onMouseOut(ev) {
    var el = ev.target && ev.target.closest ? ev.target.closest('ff-hl') : null;
    if (el && el.getAttribute('data-ff-hl-id')) { toggleHalo(el.getAttribute('data-ff-hl-id'), false); }
  }
  window.__ffAnno = {
    sync: function (payload) {
      state.payload = payload || {};
      if (!state.payload.default_color) { state.payload.default_color = 'yellow'; }
      state.pendingColor = state.payload.default_color;
      renderHighlights();
      return true;
    },
    reveal: function (id) {
      var nodes = document.querySelectorAll('ff-hl[data-ff-hl-id]');
      var target = null;
      for (var i = 0; i < nodes.length; i++) {
        if (nodes[i].getAttribute('data-ff-hl-id') === id) { target = nodes[i]; break; }
      }
      if (!target) { return false; }
      try { target.scrollIntoView({ behavior: 'smooth', block: 'center' }); } catch (e) { target.scrollIntoView(); }
      try {
        target.animate([
          { backgroundColor: col(state.payload && state.payload.highlights ? (findHl(id) || {}).color : 'yellow', 'halo') },
          { backgroundColor: 'transparent' },
          { backgroundColor: col(state.payload && state.payload.highlights ? (findHl(id) || {}).color : 'yellow', 'halo') }
        ], { duration: 900, easing: 'ease-out' });
      } catch (e) {}
      return true;
    }
  };
  function findHl(id) {
    var list = (state.payload && state.payload.highlights) || [];
    for (var i = 0; i < list.length; i++) { if (list[i].id === id) { return list[i]; } }
    return null;
  }
  function boot() {
    document.addEventListener('mouseup', onMouseUp, true);
    document.addEventListener('click', onDocumentClick, true);
    document.addEventListener('mouseover', onMouseOver, true);
    document.addEventListener('mouseout', onMouseOut, true);
    if (state.payload) { renderHighlights(); }
    post({ type: 'snapshot-ready' });
  }
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', boot, { once: true });
  } else {
    boot();
  }
})();"#;

/// 注入到快照页的标注脚本。
pub fn annotations_js() -> String {
    ANNOTATIONS_JS.to_string()
}

fn hex(v: u32) -> String {
    format!("#{v:06X}")
}

/// 生成 `window.__ffAnno.sync` 的全量幂等载荷。
pub fn annotations_sync_payload(highlights: &[Highlight], is_dark: bool) -> String {
    let palette: Vec<serde_json::Value> = HIGHLIGHT_COLORS
        .iter()
        .map(|c| {
            serde_json::json!({
                "key": c.key,
                "label": c.label_zh,
                "dot": hex(c.dot),
                "lightBg": hex(c.light_bg),
                "lightBgAlpha": c.light_bg_alpha,
                "darkBg": hex(c.dark_bg),
                "darkBgAlpha": c.dark_bg_alpha,
                "lightLine": hex(c.light_line),
                "darkLine": hex(c.dark_line),
                "lightHaloAlpha": c.light_halo_alpha,
                "darkHaloAlpha": c.dark_halo_alpha,
            })
        })
        .collect();
    let items: Vec<serde_json::Value> = highlights
        .iter()
        .map(|hl| {
            serde_json::json!({
                "id": hl.id,
                "start": hl.start,
                "end": hl.end,
                "quote": hl.quote,
                "prefix": hl.prefix,
                "suffix": hl.suffix,
                "color": fullfold_core::highlight::normalize_color_key(&hl.color),
                "style": hl.style.as_str(),
                "note": hl.note,
                "rel_pos": hl.start,
            })
        })
        .collect();
    serde_json::json!({
        "dark": is_dark,
        "highlights": items,
        "palette": palette,
    })
    .to_string()
}

/// 快照页 → 宿主的标注 IPC 消息。
#[derive(Clone, Debug, PartialEq)]
pub enum SnapshotAnnotationMessage {
    /// 页面 DOM 已就绪，宿主可下发首份标注载荷。
    Ready,
    /// 在快照页新建标注（按引文上下文反查纯净正文偏移，找不到则保留 0..0）。
    Create {
        quote: String,
        prefix: String,
        suffix: String,
        rel_pos: usize,
        color: String,
        style: HighlightStyle,
        note: String,
    },
    /// 修改样式 / 颜色 / 批注文字。
    Update {
        id: String,
        color: Option<String>,
        style: Option<HighlightStyle>,
        note: Option<String>,
    },
    /// 删除标注。
    Delete { id: String },
    /// 点击/聚焦已有标注。
    Focus { id: String },
}

fn text_field(obj: &serde_json::Value, key: &str, max_chars: usize) -> String {
    obj.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.chars().take(max_chars).collect::<String>())
        .unwrap_or_default()
}

/// 解析快照页发来的 IPC；非标注消息返回 `None`。
pub fn parse_annotation_message(raw: &str) -> Option<SnapshotAnnotationMessage> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    let kind = value.get("type")?.as_str()?;
    match kind {
        "snapshot-ready" => Some(SnapshotAnnotationMessage::Ready),
        "hl-create" => {
            let quote = text_field(&value, "quote", 4000);
            if quote.trim().is_empty() {
                return None;
            }
            Some(SnapshotAnnotationMessage::Create {
                quote,
                prefix: text_field(&value, "prefix", 64),
                suffix: text_field(&value, "suffix", 64),
                rel_pos: value.get("rel_pos").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
                color: fullfold_core::highlight::normalize_color_key(&text_field(
                    &value, "color", 24,
                ))
                .to_string(),
                style: HighlightStyle::from_wire(value.get("style").and_then(|v| v.as_str())),
                note: text_field(&value, "note", 4000),
            })
        }
        "hl-update" => {
            let id = text_field(&value, "id", 96);
            if id.trim().is_empty() {
                return None;
            }
            let color = value
                .get("color")
                .and_then(|v| v.as_str())
                .map(|c| fullfold_core::highlight::normalize_color_key(c).to_string());
            let style = value
                .get("style")
                .and_then(|v| v.as_str())
                .map(|s| HighlightStyle::from_wire(Some(s)));
            let note = value
                .get("note")
                .and_then(|v| v.as_str())
                .map(|s| s.chars().take(4000).collect::<String>());
            if color.is_none() && style.is_none() && note.is_none() {
                return None;
            }
            Some(SnapshotAnnotationMessage::Update {
                id,
                color,
                style,
                note,
            })
        }
        "hl-delete" => {
            let id = text_field(&value, "id", 96);
            (!id.trim().is_empty()).then_some(SnapshotAnnotationMessage::Delete { id })
        }
        "hl-focus" => {
            let id = text_field(&value, "id", 96);
            (!id.trim().is_empty()).then_some(SnapshotAnnotationMessage::Focus { id })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Highlight;

    #[::core::prelude::v1::test]
    fn injected_script_defines_sync_reveal_and_snapshot_ready_handshake() {
        let js = annotations_js();
        assert!(js.contains("window.__ffAnno"));
        assert!(js.contains("snapshot-ready"));
        assert!(js.contains("hl-create"));
        assert!(js.contains("hl-update"));
        assert!(js.contains("hl-delete"));
        assert!(js.contains("attachShadow({ mode: 'closed' })"));
        assert!(js.contains("ff-hl"));
    }

    #[::core::prelude::v1::test]
    fn payload_contains_8_color_palette_styles_and_context() {
        let hl = Highlight {
            id: "hl_1".into(),
            start: 3,
            end: 9,
            quote: "引文".into(),
            color: "purple".into(),
            style: HighlightStyle::Wavy,
            note: "批注".into(),
            created_at: 1,
            prefix: "前".into(),
            suffix: "后".into(),
        };
        let payload = annotations_sync_payload(&[hl], true);
        let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(value["dark"], true);
        assert_eq!(value["palette"].as_array().unwrap().len(), 8);
        assert_eq!(value["highlights"][0]["style"], "wavy");
        assert_eq!(value["highlights"][0]["color"], "purple");
        assert_eq!(value["highlights"][0]["prefix"], "前");
    }

    #[::core::prelude::v1::test]
    fn parses_annotation_ipc_messages_and_rejects_garbage() {
        assert_eq!(
            parse_annotation_message(r#"{"type":"snapshot-ready"}"#),
            Some(SnapshotAnnotationMessage::Ready)
        );
        let create = parse_annotation_message(
            r#"{"type":"hl-create","quote":"同词","prefix":"前","suffix":"后","rel_pos":8,"color":"coral","style":"underline","note":"备注"}"#,
        )
        .unwrap();
        assert_eq!(
            create,
            SnapshotAnnotationMessage::Create {
                quote: "同词".into(),
                prefix: "前".into(),
                suffix: "后".into(),
                rel_pos: 8,
                color: "red".into(),
                style: HighlightStyle::Underline,
                note: "备注".into(),
            }
        );
        let update = parse_annotation_message(
            r#"{"type":"hl-update","id":"hl_1","style":"wavy","note":"新"}"#,
        )
        .unwrap();
        assert_eq!(
            update,
            SnapshotAnnotationMessage::Update {
                id: "hl_1".into(),
                color: None,
                style: Some(HighlightStyle::Wavy),
                note: Some("新".into()),
            }
        );
        assert_eq!(
            parse_annotation_message(r#"{"type":"hl-delete","id":"hl_1"}"#),
            Some(SnapshotAnnotationMessage::Delete {
                id: "hl_1".into()
            })
        );
        assert_eq!(
            parse_annotation_message(r#"{"type":"hl-focus","id":"hl_1"}"#),
            Some(SnapshotAnnotationMessage::Focus {
                id: "hl_1".into()
            })
        );
        assert_eq!(parse_annotation_message("not json"), None);
        assert_eq!(parse_annotation_message(r#"{"type":"hl-create","quote":"  "}"#), None);
        assert_eq!(parse_annotation_message(r#"{"type":"hl-update","id":""}"#), None);
        assert_eq!(parse_annotation_message(r#"{"type":"other"}"#), None);
    }
}
