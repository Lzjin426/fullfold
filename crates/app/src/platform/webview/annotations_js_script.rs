//! 快照页标注脚本正文（与宿主 Rust 测试分离，保持两个文件都在体量红线内）。

pub(super) const ANNOTATIONS_JS: &str = r#"(function () {
  if (window.__ffAnno) { return; }
  var state = {
    payload: null, host: null, shadow: null,
    activeId: null, pillMode: null, editingId: null,
    pillAnchor: null, pendingSel: null,
    pendingStyle: 'highlight', pendingColor: 'yellow',
    noteOpen: false, noteDraft: ''
  };

  function post(obj) {
    try { if (window.ipc && window.ipc.postMessage) { window.ipc.postMessage(JSON.stringify(obj)); } } catch (e) {}
  }
  function ui(key) {
    var u = (state.payload && state.payload.ui) || {};
    return u[key] || key;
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
  function wrapHighlight(idx, pos, end, hl) {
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
  function renderHighlights() {
    unwrapAll();
    var p = state.payload;
    if (!p || !p.highlights || !p.highlights.length) { return; }
    var list = p.highlights;
    for (var h = 0; h < list.length; h++) {
      var hl = list[h];
      var q = norm(hl.quote);
      if (!q) { continue; }
      // 每条标注都现建索引与根系：同段落多条标注依次包裹后偏移仍然准确。
      var idx = textIndex();
      var hay = idx.chars.join('');
      var pos = findQuote(hay, q, norm(hl.prefix), norm(hl.suffix), hl.rel_pos || 0);
      if (pos === null) { continue; }
      wrapHighlight(idx, pos, pos + q.length, hl);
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
      '.ff-btn{width:25px;height:25px;border:none;border-radius:6px;background:transparent;cursor:pointer;display:inline-flex;align-items:center;justify-content:center;padding:0;}' +
      '.ff-glyph{position:relative;width:16px;height:16px;display:inline-flex;align-items:center;justify-content:center;font-size:10.5px;line-height:1;font-weight:600;}' +
      '.ff-glyph.ff-hlight{border-radius:4px;}' +
      '.ff-ga{position:relative;}' +
      '.ff-gline{position:absolute;left:2px;width:12px;bottom:1px;height:1.8px;border-radius:1px;}' +
      '.ff-gwave{position:absolute;left:2px;bottom:0;display:block;}' +
      '.ff-dot{width:14px;height:14px;border-radius:50%;border:none;padding:0;cursor:pointer;}' +
      '.ff-act{height:25px;padding:0 7px;border:none;border-radius:6px;background:transparent;cursor:pointer;font-size:12px;font-weight:500;}' +
      '.ff-sep{width:1px;height:15px;margin:0 3px;}' +
      '.ff-box{position:fixed;pointer-events:auto;border-radius:10px;padding:9px 10px;display:flex;flex-direction:column;gap:6px;}' +
      '.ff-ta{width:240px;height:56px;resize:none;border-radius:7px;padding:6px 8px;font:inherit;font-size:12.5px;line-height:1.45;outline:none;}';
    state.shadow.appendChild(style);
  }
  function clearPillDom() {
    if (state.shadow) {
      var old = state.shadow.querySelectorAll('.ff-pill,.ff-box');
      for (var i = 0; i < old.length; i++) { old[i].remove(); }
    }
  }
  function resetPillState() {
    state.pillMode = null;
    state.activeId = null;
    state.editingId = null;
    state.pillAnchor = null;
    state.noteOpen = false;
    state.noteDraft = '';
    state.pendingSel = null;
  }
  function closePill() {
    resetPillState();
    clearPillDom();
  }
  function isInsideUi(ev) {
    if (!state.host) { return false; }
    if (ev && ev.composedPath) {
      var path = ev.composedPath();
      for (var i = 0; i < path.length; i++) {
        if (path[i] === state.host) { return true; }
      }
    }
    return !!(ev && ev.target === state.host);
  }
  function findHl(id) {
    var list = (state.payload && state.payload.highlights) || [];
    for (var i = 0; i < list.length; i++) { if (list[i].id === id) { return list[i]; } }
    return null;
  }
  function toggleHalo(id, on) {
    var nodes = document.querySelectorAll('ff-hl[data-ff-hl-id]');
    var want = String(id);
    for (var i = 0; i < nodes.length; i++) {
      var el = nodes[i];
      if (el.getAttribute('data-ff-hl-id') !== want) { continue; }
      var style = el.getAttribute('data-ff-style') || 'highlight';
      var color = el.getAttribute('data-ff-color') || 'yellow';
      if (on) {
        el.style.setProperty('background-color', col(color, 'halo'), 'important');
      } else if (style === 'highlight') {
        el.style.setProperty('background-color', col(color, 'bg'), 'important');
      } else {
        el.style.setProperty('background-color', 'transparent', 'important');
      }
    }
  }
  function makeStyleGlyph(style, colorKey, fg) {
    var g = document.createElement('span');
    g.className = 'ff-glyph';
    var a = document.createElement('span');
    a.className = 'ff-ga';
    a.textContent = 'A';
    a.style.color = fg;
    g.appendChild(a);
    if (style === 'highlight') {
      g.className = 'ff-glyph ff-hlight';
      g.style.background = col(colorKey, 'bg');
    } else if (style === 'underline') {
      var ln = document.createElement('span');
      ln.className = 'ff-gline';
      ln.style.background = col(colorKey, 'line');
      g.appendChild(ln);
    } else {
      var ns = 'http://www.w3.org/2000/svg';
      var svg = document.createElementNS(ns, 'svg');
      svg.setAttribute('class', 'ff-gwave');
      svg.setAttribute('viewBox', '0 0 12 5');
      svg.setAttribute('width', '12');
      svg.setAttribute('height', '5');
      var path = document.createElementNS(ns, 'path');
      path.setAttribute('d', 'M1 2.8 Q 2.5 0.7 4 2.8 T 7 2.8 T 10 2.8');
      path.setAttribute('fill', 'none');
      path.setAttribute('stroke', col(colorKey, 'line'));
      path.setAttribute('stroke-width', '1.5');
      path.setAttribute('stroke-linecap', 'round');
      svg.appendChild(path);
      g.appendChild(svg);
    }
    return g;
  }
  function createFromPending(style, color, note) {
    var sel = state.pendingSel;
    if (!sel) { closePill(); return; }
    post({
      type: 'hl-create',
      quote: sel.quote, prefix: sel.prefix, suffix: sel.suffix, rel_pos: sel.rel_pos,
      color: color, style: style, note: note || ''
    });
    closePill();
  }
  function buildPill(mode, anchor, editHl) {
    ensurePillHost();
    clearPillDom();
    state.pillMode = mode;
    state.pillAnchor = anchor;
    state.activeId = mode === 'edit' && editHl ? editHl.id : null;
    state.editingId = mode === 'edit' && editHl ? editHl.id : null;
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
    // New highlights offer only highlight/underline; legacy wavy data still renders and edits.
    ['highlight', 'underline'].forEach(function (style) {
      var b = document.createElement('button');
      b.className = 'ff-btn';
      b.appendChild(makeStyleGlyph(style, activeColor, fg));
      b.title = ui('style_' + style);
      b.setAttribute('aria-label', ui('style_' + style));
      b.style.background = activeStyle === style ? (dark ? 'rgba(255,255,255,.13)' : 'rgba(0,0,0,.06)') : 'transparent';
      b.addEventListener('click', function (ev) {
        if (ev && ev.stopPropagation) { ev.stopPropagation(); }
        state.pendingStyle = style;
        if (state.pillMode === 'edit' && editHl) {
          post({ type: 'hl-update', id: editHl.id, style: style });
          editHl.style = style;
          buildPill('edit', state.pillAnchor, editHl);
        } else {
          createFromPending(style, state.pendingColor, '');
        }
      });
      pill.appendChild(b);
    });
    var sep1 = document.createElement('span');
    sep1.className = 'ff-sep';
    sep1.style.background = dark ? 'rgba(255,255,255,.12)' : 'rgba(15,23,42,.10)';
    pill.appendChild(sep1);
    palette().forEach(function (c) {
      var d = document.createElement('button');
      d.className = 'ff-dot';
      d.style.background = c.dot;
      if (activeColor === c.key) { d.style.boxShadow = '0 0 0 1.5px ' + bg + ', 0 0 0 3px ' + fg; }
      d.title = c.label;
      d.addEventListener('click', function (ev) {
        if (ev && ev.stopPropagation) { ev.stopPropagation(); }
        state.pendingColor = c.key;
        if (state.pillMode === 'edit' && editHl) {
          post({ type: 'hl-update', id: editHl.id, color: c.key });
          editHl.color = c.key;
          buildPill('edit', state.pillAnchor, editHl);
        } else {
          createFromPending(state.pendingStyle, c.key, '');
        }
      });
      pill.appendChild(d);
    });
    var sep2 = document.createElement('span');
    sep2.className = 'ff-sep';
    sep2.style.background = dark ? 'rgba(255,255,255,.12)' : 'rgba(15,23,42,.10)';
    pill.appendChild(sep2);
    function action(label, fn) {
      var b = document.createElement('button');
      b.className = 'ff-act';
      b.textContent = label;
      b.style.color = fg2;
      b.addEventListener('mouseenter', function () { b.style.background = dark ? 'rgba(255,255,255,.08)' : 'rgba(0,0,0,.05)'; b.style.color = fg; });
      b.addEventListener('mouseleave', function () { b.style.background = 'transparent'; b.style.color = fg2; });
      b.addEventListener('click', function (ev) {
        if (ev && ev.stopPropagation) { ev.stopPropagation(); }
        fn(ev);
      });
      pill.appendChild(b);
    }
    var hasNote = mode === 'edit' && editHl && editHl.note && editHl.note.trim();
    action(hasNote ? ui('edit_note') : ui('add_note'), function () {
      if (!state.noteOpen) {
        state.noteDraft = editHl && editHl.note ? editHl.note : '';
      }
      state.noteOpen = true;
      buildPill(state.pillMode, state.pillAnchor, editHl);
    });
    action(ui('copy'), function () {
      var quote = editHl ? (editHl.quote || '') : (state.pendingSel ? (state.pendingSel.quote || '') : '');
      try { if (navigator.clipboard) { navigator.clipboard.writeText(quote); } } catch (e) {}
      closePill();
    });
    if (mode === 'edit' && editHl) {
      action(ui('delete'), function () {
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
      ta.value = state.noteDraft || (editHl && editHl.note ? editHl.note : '');
      ta.placeholder = ui('note_placeholder');
      ta.style.background = dark ? 'rgba(255,255,255,.06)' : 'rgba(0,0,0,.04)';
      ta.style.color = fg;
      ta.style.border = '1px solid ' + (dark ? 'rgba(255,255,255,.2)' : 'rgba(15,23,42,.2)');
      ta.addEventListener('input', function () { state.noteDraft = ta.value; });
      ta.addEventListener('click', function (ev) { if (ev && ev.stopPropagation) { ev.stopPropagation(); } });
      function saveNote() {
        var note = ta.value.trim();
        if (state.pillMode === 'edit' && editHl) {
          post({ type: 'hl-update', id: editHl.id, note: note });
          editHl.note = note;
          state.noteDraft = note;
          state.noteOpen = false;
          buildPill('edit', state.pillAnchor, editHl);
        } else if (state.pillMode === 'create' && state.pendingSel) {
          createFromPending(state.pendingStyle, state.pendingColor, note);
        } else {
          closePill();
        }
      }
      ta.addEventListener('keydown', function (ev) {
        if (ev && ev.key === 'Enter' && !ev.shiftKey && !ev.isComposing) {
          if (ev.preventDefault) { ev.preventDefault(); }
          saveNote();
        } else if (ev && ev.key === 'Escape') {
          state.noteOpen = false;
          state.noteDraft = editHl && editHl.note ? editHl.note : '';
          buildPill(state.pillMode, state.pillAnchor, editHl);
        }
      });
      box.appendChild(ta);
      var row = document.createElement('div');
      row.style.cssText = 'display:flex;justify-content:flex-end;gap:6px;';
      var cancel = document.createElement('button');
      cancel.className = 'ff-act';
      cancel.textContent = ui('cancel');
      cancel.style.color = fg2;
      cancel.style.border = '1px solid ' + (dark ? 'rgba(255,255,255,.18)' : 'rgba(15,23,42,.15)');
      cancel.addEventListener('click', function (ev) {
        if (ev && ev.stopPropagation) { ev.stopPropagation(); }
        state.noteOpen = false;
        state.noteDraft = editHl && editHl.note ? editHl.note : '';
        buildPill(state.pillMode, state.pillAnchor, editHl);
      });
      row.appendChild(cancel);
      var save = document.createElement('button');
      save.className = 'ff-act';
      save.textContent = ui('save');
      save.style.background = fg;
      save.style.color = bg;
      save.addEventListener('click', function (ev) {
        if (ev && ev.stopPropagation) { ev.stopPropagation(); }
        saveNote();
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
    if (ev.button !== 0 || isInsideUi(ev)) { return; }
    setTimeout(function () {
      var info = selectionInfo();
      if (!info) { return; }
      state.pendingSel = info;
      state.pendingStyle = 'highlight';
      state.pendingColor = (state.payload && state.payload.default_color) || 'yellow';
      state.noteOpen = false;
      state.noteDraft = '';
      state.activeId = null;
      state.editingId = null;
      var anchor = { left: info.rect.left, top: info.rect.top, bottom: info.rect.bottom, width: info.rect.width };
      buildPill('create', anchor, null);
    }, 0);
  }
  function onDocumentClick(ev) {
    if (ev.button !== 0 || ev.ctrlKey || ev.metaKey || ev.shiftKey || ev.altKey) { return; }
    if (isInsideUi(ev)) { return; }
    var el = ev.target && ev.target.closest ? ev.target.closest('ff-hl') : null;
    if (!el) {
      if (state.pillMode) { closePill(); }
      return;
    }
    var id = el.getAttribute('data-ff-hl-id');
    if (!id) { return; }
    if (ev.preventDefault) { ev.preventDefault(); }
    if (ev.stopPropagation) { ev.stopPropagation(); }
    var hl = findHl(id);
    if (!hl) { return; }
    state.activeId = id;
    state.pendingStyle = hl.style || 'highlight';
    state.pendingColor = hl.color || 'yellow';
    state.pendingSel = null;
    state.noteOpen = false;
    state.noteDraft = '';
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
  function isEditableTarget(ev) {
    var t = ev && ev.target;
    if (t) {
      var tag = String(t.tagName || '').toUpperCase();
      if (tag === 'INPUT' || tag === 'TEXTAREA' || t.isContentEditable === true) { return true; }
    }
    var path = (ev && ev.composedPath) ? ev.composedPath() : [];
    for (var i = 0; i < path.length; i++) {
      var n = path[i];
      if (!n) { continue; }
      var ptag = String(n.tagName || '').toUpperCase();
      if (ptag === 'INPUT' || ptag === 'TEXTAREA' || n.isContentEditable === true) { return true; }
    }
    return false;
  }
  function onKeyDown(ev) {
    if (ev && ev.key === 'Escape' && state.pillMode && !state.noteOpen) { closePill(); }
    if (!ev || ev.isComposing) { return; }
    // 网页输入框内编辑键留在网页自身（撤销/粘贴/全选只改输入文字）。
    if (isEditableTarget(ev) || state.noteOpen || isInsideUi(ev)) { return; }
    if (!(ev.metaKey || ev.ctrlKey) || ev.altKey) { return; }
    var k = String(ev.key || '').toLowerCase();
    var undo = k === 'z' && !ev.shiftKey;
    var redo = (k === 'z' && ev.shiftKey) || (k === 'y' && !ev.shiftKey);
    if (!undo && !redo) { return; }
    if (ev.preventDefault) { ev.preventDefault(); }
    if (ev.stopPropagation) { ev.stopPropagation(); }
    post({
      type: redo ? 'hl-redo' : 'hl-undo',
      item_id: (state.payload && state.payload.item_id) || ''
    });
  }
  window.__ffAnno = {
    sync: function (payload) {
      state.payload = payload || {};
      if (!state.payload.default_color) { state.payload.default_color = 'yellow'; }
      state.pendingColor = state.payload.default_color;
      renderHighlights();
      if (state.pillMode === 'edit' && state.editingId && !findHl(state.editingId)) { closePill(); }
      return true;
    },
    reveal: function (id) {
      var nodes = document.querySelectorAll('ff-hl[data-ff-hl-id]');
      var target = null;
      var want = String(id);
      for (var i = 0; i < nodes.length; i++) {
        if (nodes[i].getAttribute('data-ff-hl-id') === want) { target = nodes[i]; break; }
      }
      if (!target) { return false; }
      try { target.scrollIntoView({ behavior: 'smooth', block: 'center' }); } catch (e) { target.scrollIntoView(); }
      try {
        var found = findHl(id) || {};
        target.animate([
          { backgroundColor: col(found.color || 'yellow', 'halo') },
          { backgroundColor: 'transparent' },
          { backgroundColor: col(found.color || 'yellow', 'halo') }
        ], { duration: 900, easing: 'ease-out' });
      } catch (e) {}
      return true;
    }
  };
  function boot() {
    document.addEventListener('mouseup', onMouseUp, true);
    document.addEventListener('click', onDocumentClick, true);
    document.addEventListener('mouseover', onMouseOver, true);
    document.addEventListener('mouseout', onMouseOut, true);
    document.addEventListener('keydown', onKeyDown, true);
    if (state.payload) { renderHighlights(); }
    post({ type: 'snapshot-ready' });
  }
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', boot, { once: true });
  } else {
    boot();
  }
})();"#;
