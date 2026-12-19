//! 快照页内同画布随文边注层：宽窗贴高亮段落右侧留白，窄窗行侧标记 + 临时浮层。
//!
//! WebView 是原生覆盖层，GPUI 卡片无法盖在其上；这里在快照页内用 Closed Shadow DOM
//! 承载与 GPUI 同语义的卡片（改色 / 编辑批注 / 删除 / 复制 / 定位），只读偏移页面留白，
//! 不改写磁盘快照源文件，也不重排正文版式（仅对 body 做无重排的视觉左移）。

pub(super) const ANNOTATIONS_MARGIN_JS: &str = r##"(function () {
  if (window.__ffMargin || !window.__ffAnno || window.__ffAnno.__ffMarginWrapped) { return; }
  var CARD_W = 264, GAP = 24, RIGHT = 16, LEFT_MIN = 16, GAP_Y = 10;
  var state = {
    payload: null, host: null, shadow: null, style: null,
    shiftStyle: null, editingId: null, editDraft: '', forceOpen: null, raf: 0
  };
  function ui(key) {
    var u = (state.payload && state.payload.ui) || {};
    return u[key] || key;
  }
  function spec(key) {
    var p = state.payload || {};
    var list = p.palette || [];
    var k = String(key || 'yellow').toLowerCase();
    if (k === 'coral') { k = 'red'; }
    for (var i = 0; i < list.length; i++) {
      if (list[i].key === k) { return list[i]; }
    }
    var c = list[0] || { dot: '#EAB308', lightBg: '#FACC15', darkBg: '#FACC15', darkLine: '#FACC15', lightLine: '#CA8A04', lightBgAlpha: 0.34, darkBgAlpha: 0.24, lightHaloAlpha: 0.22, darkHaloAlpha: 0.18 };
    return c;
  }
  function dot(c) { return c.dot || '#EAB308'; }
  function lineColor(c) {
    var p = state.payload || {};
    return (p.dark ? c.darkLine : c.lightLine) || dot(c);
  }
  function ensureHost() {
    if (state.host && document.documentElement.contains(state.host)) { return; }
    var host = document.createElement('div');
    host.setAttribute('data-ff-margin-ui', '1');
    host.style.cssText = 'position:fixed;left:0;top:0;width:0;height:0;z-index:2147483646;pointer-events:none;';
    document.documentElement.appendChild(host);
    state.host = host;
    state.shadow = host.attachShadow({ mode: 'closed' });
    var st = document.createElement('style');
    st.textContent =
      '.ff-m-layer{position:fixed;left:0;top:0;right:0;bottom:0;pointer-events:none;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI","Microsoft YaHei UI",sans-serif;}' +
      '.ff-m-head{position:absolute;top:10px;right:16px;width:264px;height:24px;display:flex;align-items:center;gap:5px;font-size:13px;font-weight:500;pointer-events:auto;}' +
      '.ff-m-count{font-size:12px;opacity:.58;font-weight:400;}' +
      '.ff-m-icon{width:22px;height:22px;border:none;border-radius:6px;background:transparent;cursor:pointer;display:inline-flex;align-items:center;justify-content:center;padding:0;opacity:.7;}' +
      '.ff-m-icon:hover{opacity:1;}' +
      '.ff-m-icon svg{width:14px;height:14px;display:block;}' +
      '.ff-card{position:absolute;right:16px;left:auto;width:264px;box-sizing:border-box;pointer-events:auto;border-radius:12px;padding:10px 12px 8px;background:#fff;color:#1D1D1F;border:1px solid rgba(15,23,42,.10);box-shadow:0 1px 2px rgba(15,23,42,.04);font-size:13px;line-height:1.55;overflow:hidden;}' +
      '.ff-card.ff-dark{background:#252528;color:#F5F5F7;border-color:rgba(255,255,255,.14);}' +
      '.ff-quote{display:flex;gap:8px;align-items:stretch;}' +
      '.ff-qbar{width:2px;border-radius:1px;flex:none;}' +
      '.ff-qtext{font-size:12.5px;line-height:1.6;white-space:pre-wrap;word-break:break-word;opacity:.82;}' +
      '.ff-note{margin-top:8px;font-size:13px;line-height:1.55;white-space:pre-wrap;word-break:break-word;max-height:145px;overflow-y:auto;}' +
      '.ff-badge-sm{margin-top:6px;font-size:10px;font-weight:600;opacity:.55;}' +
      '.ff-acts{margin-top:8px;display:flex;align-items:center;gap:4px;height:24px;}' +
      '.ff-mdot{width:12px;height:12px;border-radius:50%;border:none;padding:0;cursor:pointer;flex:none;}' +
      '.ff-sp{flex:1;}' +
      '.ff-edit{width:100%;box-sizing:border-box;min-height:64px;max-height:160px;resize:none;border-radius:7px;padding:6px 8px;font:inherit;font-size:12.5px;line-height:1.45;outline:none;background:rgba(0,0,0,.04);color:inherit;border:1px solid rgba(15,23,42,.18);margin-top:8px;}' +
      '.ff-dark .ff-edit{background:rgba(255,255,255,.06);border-color:rgba(255,255,255,.2);}' +
      '.ff-edit-row{display:flex;justify-content:flex-end;gap:6px;margin-top:6px;}' +
      '.ff-txt{border:1px solid rgba(15,23,42,.16);background:transparent;color:inherit;border-radius:6px;font-size:12px;height:25px;padding:0 8px;cursor:pointer;}' +
      '.ff-txt.pri{background:#1D1D1F;color:#fff;border-color:transparent;}' +
      '.ff-dark .ff-txt{border-color:rgba(255,255,255,.18);}' +
      '.ff-dark .ff-txt.pri{background:#F5F5F7;color:#1D1D1F;}' +
      '.ff-mgroup{position:absolute;right:16px;left:auto;width:264px;font-size:10px;font-weight:600;letter-spacing:.02em;opacity:.55;pointer-events:none;}' +
      '.ff-mbadges{position:fixed;left:0;top:0;right:0;bottom:0;pointer-events:none;}' +
      '.ff-mbadge{position:absolute;right:6px;min-width:20px;height:18px;padding:0 4px;box-sizing:border-box;border-radius:9px;border:1px solid rgba(15,23,42,.12);background:rgba(255,255,255,.92);color:#1D1D1F;font-size:11px;font-weight:600;line-height:16px;text-align:center;pointer-events:auto;cursor:pointer;box-shadow:0 1px 2px rgba(15,23,42,.06);}' +
      '.ff-msheet{position:fixed;left:0;right:0;bottom:0;max-height:44vh;display:flex;flex-direction:column;pointer-events:auto;background:#fff;color:#1D1D1F;border-top:1px solid rgba(15,23,42,.12);box-shadow:0 -6px 24px rgba(15,23,42,.10);z-index:2147483647;}' +
      '.ff-msheet.ff-dark{background:#252528;color:#F5F5F7;border-color:rgba(255,255,255,.14);}' +
      '.ff-msheet-head{height:42px;flex:none;display:flex;align-items:center;gap:5px;padding:0 16px;font-size:13px;font-weight:500;}' +
      '.ff-msheet-list{overflow-y:auto;min-height:0;padding:8px 16px 16px;display:flex;flex-direction:column;align-items:flex-start;gap:10px;}' +
      '.ff-msheet-list .ff-card{position:relative;left:auto;right:auto;top:auto;width:100%;max-width:640px;flex:none;}' +
      '.ff-msheet-group{align-self:flex-start;flex:none;font-size:10px;font-weight:600;opacity:.55;}';
    state.shadow.appendChild(st);
    state.style = st;
  }
  function clearRoots() {
    if (!state.shadow) { return; }
    var old = state.shadow.querySelectorAll('.ff-m-layer,.ff-msheet');
    for (var i = 0; i < old.length; i++) { old[i].remove(); }
  }
  function ensureShiftStyle() {
    if (state.shiftStyle && document.documentElement.contains(state.shiftStyle)) { return; }
    var st = document.createElement('style');
    st.setAttribute('data-ff-margin-shift', '1');
    st.textContent = 'body{position:relative !important;left:calc(-1 * var(--ff-note-shift,0px)) !important;}';
    (document.head || document.documentElement).appendChild(st);
    state.shiftStyle = st;
  }
  function setShift(px) {
    ensureShiftStyle();
    document.documentElement.style.setProperty('--ff-note-shift', (px || 0) + 'px');
    if (state.shiftStyle) { state.shiftStyle.disabled = !(px > 0.5); }
  }
  function measureContent() {
    var vw = window.innerWidth || 0;
    var els = document.querySelectorAll('main,article,[role="main"]');
    for (var i = 0; i < els.length; i++) {
      var r = els[i].getBoundingClientRect();
      if (r.width > 40 && r.height > 20) { return { left: r.left, right: r.right, width: r.width }; }
    }
    var best = null;
    var kids = (document.body && document.body.children) || [];
    for (var j = 0; j < kids.length; j++) {
      var tag = (kids[j].tagName || '').toLowerCase();
      if (tag === 'script' || tag === 'style' || tag === 'noscript') { continue; }
      var cr = kids[j].getBoundingClientRect();
      if (cr.width <= 40 || cr.height <= 10) { continue; }
      if (!best) { best = { left: cr.left, right: cr.right, width: cr.width }; }
      else { best.left = Math.min(best.left, cr.left); best.right = Math.max(best.right, cr.right); best.width = best.right - best.left; }
    }
    if (best && best.width < vw * 0.98) { return best; }
    return { left: 0, right: vw, width: vw };
  }
  function nodeMap() {
    var map = {};
    var nodes = document.querySelectorAll('ff-hl[data-ff-hl-id]');
    for (var i = 0; i < nodes.length; i++) {
      var id = nodes[i].getAttribute('data-ff-hl-id');
      if (!id || map[id]) { continue; }
      var r = nodes[i].getBoundingClientRect();
      if (r.width <= 0 && r.height <= 0) { continue; }
      map[id] = { top: r.top, bottom: r.bottom, height: r.height, node: nodes[i] };
    }
    return map;
  }
  function makeIconBtn(icon, title, fn) {
    var b = document.createElement('button');
    b.className = 'ff-m-icon';
    b.type = 'button';
    b.title = title || '';
    b.setAttribute('aria-label', title || '');
    b.innerHTML = icon;
    b.addEventListener('click', function (ev) {
      if (ev && ev.stopPropagation) { ev.stopPropagation(); }
      fn(ev);
    });
    return b;
  }
  var ICON_COPY = '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="5.5" y="5.5" width="8" height="8" rx="1.6"/><path d="M10.5 5.5V3.6c0-.6-.5-1.1-1.1-1.1H3.6c-.6 0-1.1.5-1.1 1.1v5.8c0 .6.5 1.1 1.1 1.1h1.9"/></svg>';
  var ICON_LOCATE = '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><circle cx="8" cy="8" r="4"/><path d="M8 1v2M8 13v2M1 8h2M13 8h2"/></svg>';
  var ICON_EDIT = '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M11.2 2.4l2.4 2.4-7.6 7.6-2.9.5.5-2.9 7.6-7.6z"/></svg>';
  var ICON_TRASH = '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M2.5 4.5h11M6 4.5V3h4v1.5M4 4.5l.7 8.2c.1.7.6 1.3 1.3 1.3h4c.7 0 1.2-.6 1.3-1.3l.7-8.2"/></svg>';
  var ICON_X = '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6"><path d="M3.5 3.5l9 9M12.5 3.5l-9 9"/></svg>';
  function toggleHalo(id, on) {
    var nodes = document.querySelectorAll('ff-hl[data-ff-hl-id]');
    for (var i = 0; i < nodes.length; i++) {
      var el = nodes[i];
      if (el.getAttribute('data-ff-hl-id') !== String(id)) { continue; }
      var c = spec(el.getAttribute('data-ff-color') || 'yellow');
      var p = state.payload || {};
      if (on) {
        var bg = p.dark ? c.darkBg : c.lightBg;
        var a = p.dark ? c.darkHaloAlpha : c.lightHaloAlpha;
        el.style.setProperty('background-color', 'rgba(' + hexRgb(bg).join(',') + ',' + a + ')', 'important');
      } else if ((el.getAttribute('data-ff-style') || 'highlight') === 'highlight') {
        el.style.setProperty('background-color', 'rgba(' + hexRgb(c.lightBg).join(',') + ',' + c.lightBgAlpha + ')', 'important');
      } else {
        el.style.setProperty('background-color', 'transparent', 'important');
      }
    }
  }
  function hexRgb(h) {
    h = String(h || '').replace('#', '');
    if (h.length === 3) { h = h[0] + h[0] + h[1] + h[1] + h[2] + h[2]; }
    var n = parseInt(h, 16);
    if (isNaN(n)) { return [128, 128, 128]; }
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  }
  function revealHl(id) {
    var nodes = document.querySelectorAll('ff-hl[data-ff-hl-id]');
    for (var i = 0; i < nodes.length; i++) {
      if (nodes[i].getAttribute('data-ff-hl-id') === String(id)) {
        var r = nodes[i].getBoundingClientRect();
        window.scrollTo(0, Math.max(0, window.scrollY + r.top - (window.innerHeight - r.height) / 2));
        toggleHalo(id, true);
        var self = nodes[i];
        setTimeout(function () { toggleHalo(id, false); }, 900);
        return;
      }
    }
  }
  function copyText(text) {
    try { if (navigator.clipboard && navigator.clipboard.writeText) { navigator.clipboard.writeText(text || ''); } } catch (e) {}
  }
  function makeCard(hl, unanchored) {
    var p = state.payload || {};
    var dark = !!p.dark;
    var card = document.createElement('div');
    card.className = 'ff-card' + (dark ? ' ff-dark' : '');
    card.setAttribute('data-ff-note-id', hl.id);
    card.addEventListener('mouseenter', function () { toggleHalo(hl.id, true); });
    card.addEventListener('mouseleave', function () { toggleHalo(hl.id, false); });
    var quote = document.createElement('div');
    quote.className = 'ff-quote';
    var bar = document.createElement('span');
    bar.className = 'ff-qbar';
    bar.style.background = lineColor(spec(hl.color));
    var qt = document.createElement('div');
    qt.className = 'ff-qtext';
    qt.textContent = hl.quote || '';
    quote.appendChild(bar);
    quote.appendChild(qt);
    card.appendChild(quote);
    var editing = state.editingId === hl.id;
    if (editing) {
      var ta = document.createElement('textarea');
      ta.className = 'ff-edit';
      ta.value = state.editDraft;
      ta.placeholder = ui('note_placeholder');
      ta.addEventListener('input', function () { state.editDraft = ta.value; });
      ta.addEventListener('click', function (ev) { if (ev && ev.stopPropagation) { ev.stopPropagation(); } });
      card.appendChild(ta);
      var erow = document.createElement('div');
      erow.className = 'ff-edit-row';
      var cancel = document.createElement('button');
      cancel.className = 'ff-txt';
      cancel.textContent = ui('cancel');
      cancel.addEventListener('click', function (ev) {
        if (ev && ev.stopPropagation) { ev.stopPropagation(); }
        state.editingId = null; state.editDraft = ''; render();
      });
      var save = document.createElement('button');
      save.className = 'ff-txt pri';
      save.textContent = ui('save');
      save.addEventListener('click', function (ev) {
        if (ev && ev.stopPropagation) { ev.stopPropagation(); }
        var note = ta.value.trim();
        post({ type: 'hl-update', id: hl.id, note: note });
        hl.note = note;
        state.editingId = null; state.editDraft = ''; render();
      });
      erow.appendChild(cancel); erow.appendChild(save);
      card.appendChild(erow);
      setTimeout(function () { try { ta.focus(); } catch (e) {} }, 0);
    } else if (hl.note && String(hl.note).trim()) {
      var note = document.createElement('div');
      note.className = 'ff-note';
      note.textContent = hl.note;
      card.appendChild(note);
    }
    if (unanchored) {
      var badge = document.createElement('div');
      badge.className = 'ff-badge-sm';
      badge.textContent = ui('snapshot_only_badge');
      card.appendChild(badge);
    }
    var acts = document.createElement('div');
    acts.className = 'ff-acts';
    var pal = p.palette || [];
    for (var i = 0; i < pal.length; i++) {
      (function (c) {
        var d = document.createElement('button');
        d.className = 'ff-mdot';
        d.type = 'button';
        d.title = c.label || c.key;
        d.setAttribute('aria-label', c.label || c.key);
        d.style.background = dot(c);
        if (c.key === (hl.color || 'yellow')) { d.style.boxShadow = '0 0 0 1.5px ' + (dark ? '#252528' : '#fff') + ',0 0 0 3px ' + (dark ? '#F5F5F7' : '#1D1D1F'); }
        d.addEventListener('click', function (ev) {
          if (ev && ev.stopPropagation) { ev.stopPropagation(); }
          post({ type: 'hl-update', id: hl.id, color: c.key });
          hl.color = c.key;
          render();
        });
        acts.appendChild(d);
      })(pal[i]);
    }
    var sp = document.createElement('span');
    sp.className = 'ff-sp';
    acts.appendChild(sp);
    if (!editing) {
      acts.appendChild(makeIconBtn(ICON_COPY, ui('copy'), function () { copyText(hl.quote || ''); }));
      acts.appendChild(makeIconBtn(ICON_LOCATE, ui('locate'), function () { revealHl(hl.id); }));
      acts.appendChild(makeIconBtn(ICON_EDIT, ui('edit_note'), function () {
        state.editingId = hl.id; state.editDraft = hl.note || ''; render();
      }));
      acts.appendChild(makeIconBtn(ICON_TRASH, ui('delete'), function () {
        post({ type: 'hl-delete', id: hl.id });
      }));
    }
    card.appendChild(acts);
    return card;
  }
  function post(obj) {
    try { if (window.ipc && window.ipc.postMessage) { window.ipc.postMessage(JSON.stringify(obj)); } } catch (e) {}
  }
  function makeHead(list, inSheet) {
    var head = document.createElement('div');
    head.className = inSheet ? 'ff-msheet-head' : 'ff-m-head';
    var title = document.createElement('span');
    title.textContent = ui('notes_title');
    head.appendChild(title);
    var count = document.createElement('span');
    count.className = 'ff-m-count';
    count.textContent = String(list.length);
    head.appendChild(count);
    var sp = document.createElement('span');
    sp.className = 'ff-sp';
    head.appendChild(sp);
    head.appendChild(makeIconBtn(ICON_COPY, ui('copy_all'), function () {
      var lines = [];
      for (var i = 0; i < list.length; i++) {
        var h = list[i];
        lines.push((h.quote || '') + (h.note && h.note.trim() ? '\n' + h.note : ''));
      }
      copyText(lines.join('\n\n'));
    }));
    head.appendChild(makeIconBtn(ICON_X, ui('collapse'), function () {
      state.forceOpen = null;
      post({ type: 'anno-close' });
    }));
    return head;
  }
  function renderMargin(list, map, unanchored) {
    var layer = document.createElement('div');
    layer.className = 'ff-m-layer';
    layer.appendChild(makeHead(list, false));
    state.shadow.appendChild(layer);
    var vh = window.innerHeight || 0;
    var bottomLimit = vh - 8;
    var anchored = [];
    for (var i = 0; i < list.length; i++) {
      var r = map[list[i].id];
      // 只画与当前视口相交的锚定卡：已滚出上方的旧卡不再钉在视口上沿顶住当前卡。
      if (r && r.top < bottomLimit && r.bottom > 8) { anchored.push(list[i]); }
    }
    anchored.sort(function (a, b) { return map[a.id].top - map[b.id].top; });
    var entries = [];
    for (var a = 0; a < anchored.length; a++) {
      var hl = anchored[a];
      var card = makeCard(hl, false);
      layer.appendChild(card);
      entries.push({ hl: hl, r: map[hl.id], card: card, h: card.offsetHeight || 90, editing: state.editingId === hl.id, top: 0 });
    }
    var editingEntry = null;
    for (var e0 = 0; e0 < entries.length; e0++) { if (entries[e0].editing) { editingEntry = entries[e0]; break; } }
    var prevBottom = 36;
    if (editingEntry) {
      var etop = Math.max(36, Math.min(editingEntry.r.top, bottomLimit - editingEntry.h));
      etop = Math.max(36, etop);
      editingEntry.top = etop;
      editingEntry.card.style.top = etop + 'px';
      prevBottom = Math.max(prevBottom, etop + editingEntry.h);
    }
    for (var i2 = 0; i2 < entries.length; i2++) {
      var e = entries[i2];
      if (e === editingEntry) { continue; }
      var top = Math.max(e.r.top, prevBottom + GAP_Y);
      if (editingEntry && top < editingEntry.top + editingEntry.h + GAP_Y && top + e.h > editingEntry.top) {
        top = Math.max(top, editingEntry.top + editingEntry.h + GAP_Y);
      }
      if (top + e.h > bottomLimit + 0.5) {
        var cand = Math.max(36, bottomLimit - e.h);
        var hitsEditing = editingEntry && cand < editingEntry.top + editingEntry.h + GAP_Y && cand + e.h > editingEntry.top;
        if (cand >= prevBottom + GAP_Y && !hitsEditing) { top = cand; }
        else { e.card.remove(); continue; }
      }
      e.top = top;
      e.card.style.top = top + 'px';
      prevBottom = Math.max(prevBottom, top + e.h);
    }
    if (unanchored.length) {
      var gy = prevBottom + 18;
      if (gy + 18 > bottomLimit) { gy = 36; }
      var group = document.createElement('div');
      group.className = 'ff-mgroup';
      group.style.top = gy + 'px';
      group.textContent = ui('snapshot_only') + ' · ' + unanchored.length;
      layer.appendChild(group);
      var y = gy + 18;
      for (var u = 0; u < unanchored.length; u++) {
        var uc = makeCard(unanchored[u], true);
        layer.appendChild(uc);
        var uh = uc.offsetHeight || 90;
        if (y + uh > bottomLimit + 0.5) { uc.remove(); continue; }
        uc.style.top = y + 'px';
        y += uh + GAP_Y;
      }
    }
  }
  function badgeGroups(anchored, map) {
    var groups = [];
    for (var i = 0; i < anchored.length; i++) {
      var hl = anchored[i];
      var r = map[hl.id];
      if (!r) { continue; }
      var node = r.node;
      var container = null;
      try {
        container = node && node.closest ? node.closest('p,li,blockquote,h1,h2,h3,h4,figcaption,td,th,dd') : null;
      } catch (e) { container = null; }
      var found = null;
      for (var g = 0; g < groups.length; g++) {
        var grp = groups[g];
        if (container && grp.container === container) { found = grp; break; }
        if (!container && !grp.container && Math.abs(grp.top - r.top) < 14) { found = grp; break; }
      }
      if (!found) {
        found = { container: container, top: r.top, bottom: r.bottom, ids: [] };
        groups.push(found);
      }
      found.ids.push(hl.id);
      found.top = Math.min(found.top, r.top);
      found.bottom = Math.max(found.bottom, r.bottom);
    }
    groups.sort(function (a, b) { return a.top - b.top; });
    var vh = window.innerHeight || 0;
    var prevBottom = 4;
    for (var k = 0; k < groups.length; k++) {
      var grp = groups[k];
      var center = (grp.top + grp.bottom) / 2 - 9;
      var top = Math.max(4, center, prevBottom);
      var maxTop = Math.max(4, vh - 22);
      if (top > maxTop) { top = maxTop; }
      if (top < prevBottom) { top = Math.min(maxTop, prevBottom); }
      grp.y = top;
      prevBottom = top + 18 + 4;
    }
    return groups;
  }
  function renderBadges(anchored, map) {
    var layer = document.createElement('div');
    layer.className = 'ff-m-layer';
    var badges = document.createElement('div');
    badges.className = 'ff-mbadges';
    var groups = badgeGroups(anchored, map);
    for (var i = 0; i < groups.length; i++) {
      (function (grp) {
        var b = document.createElement('button');
        b.className = 'ff-mbadge';
        b.type = 'button';
        b.tabIndex = 0;
        b.textContent = String(grp.ids.length);
        b.title = ui('notes_title') + ' · ' + grp.ids.length;
        b.setAttribute('aria-label', ui('notes_title') + ' · ' + grp.ids.length);
        b.style.top = grp.y + 'px';
        b.addEventListener('click', function (ev) {
          if (ev && ev.stopPropagation) { ev.stopPropagation(); }
          state.forceOpen = true;
          post({ type: 'anno-open' });
          render();
        });
        badges.appendChild(b);
      })(groups[i]);
    }
    layer.appendChild(badges);
    state.shadow.appendChild(layer);
  }
  function renderSheet(list, unanchored) {
    var p = state.payload || {};
    var sheet = document.createElement('div');
    sheet.className = 'ff-msheet' + (p.dark ? ' ff-dark' : '');
    sheet.appendChild(makeHead(list, true));
    var body = document.createElement('div');
    body.className = 'ff-msheet-list';
    for (var i = 0; i < list.length; i++) {
      var hl = list[i];
      var isUn = false;
      for (var k = 0; k < unanchored.length; k++) { if (unanchored[k].id === hl.id) { isUn = true; break; } }
      if (isUn) { continue; }
      body.appendChild(makeCard(hl, false));
    }
    if (unanchored.length) {
      var group = document.createElement('div');
      group.className = 'ff-msheet-group';
      group.textContent = ui('snapshot_only') + ' · ' + unanchored.length;
      body.appendChild(group);
      for (var u = 0; u < unanchored.length; u++) { body.appendChild(makeCard(unanchored[u], true)); }
    }
    sheet.appendChild(body);
    state.shadow.appendChild(sheet);
  }
  function render() {
    var p = state.payload;
    if (!p || p.notes_open === undefined) { return; }
    if (!window.innerWidth || !document.body) { return; }
    ensureHost();
    clearRoots();
    var list = p.highlights || [];
    var map = nodeMap();
    var anchored = [];
    var unanchored = [];
    for (var i = 0; i < list.length; i++) {
      if (map[list[i].id]) { anchored.push(list[i]); } else { unanchored.push(list[i]); }
    }
    var notesOpen = state.forceOpen !== null ? state.forceOpen : !!p.notes_open;
    if (!list.length) { setShift(0); return; }
    setShift(0);
    var vw = window.innerWidth || 0;
    var content = measureContent();
    var cardLeft = vw - RIGHT - CARD_W;
    var shift = Math.max(0, content.right + GAP - cardLeft);
    var canMargin = vw >= 960 && content.width > 0 && content.width + CARD_W + GAP + RIGHT + LEFT_MIN <= vw && (content.left - shift) >= LEFT_MIN;
    if (!canMargin) {
      if (notesOpen) { renderSheet(list, unanchored); }
      else { renderBadges(anchored, map); }
      return;
    }
    if (!notesOpen) { setShift(0); return; }
    setShift(shift);
    renderMargin(list, map, unanchored);
  }
  function schedule() {
    if (state.editingId) { return; }
    if (state.raf) { return; }
    var raf = window.requestAnimationFrame || function (fn) { return setTimeout(fn, 16); };
    state.raf = raf(function () { state.raf = 0; try { render(); } catch (e) {} });
  }
  var origSync = window.__ffAnno.sync;
  window.__ffAnno.sync = function (payload) {
    var r = origSync.call(window.__ffAnno, payload);
    state.payload = payload || {};
    state.forceOpen = null;
    if (state.editingId) {
      var exists = false;
      var list = state.payload.highlights || [];
      for (var i = 0; i < list.length; i++) { if (list[i].id === state.editingId) { exists = true; break; } }
      if (!exists) { state.editingId = null; state.editDraft = ''; }
    }
    try { render(); } catch (e) {}
    return r;
  };
  window.__ffAnno.__ffMarginWrapped = true;
  window.__ffMargin = { sync: window.__ffAnno.sync, render: render, _badgeGroups: badgeGroups };
  if (window.addEventListener) {
    window.addEventListener('scroll', schedule, { passive: true });
    window.addEventListener('resize', schedule);
    window.addEventListener('load', schedule);
    document.addEventListener('load', schedule, true);
  }
})();"##;
