//! 快照页内查找脚本正文（独立文件，保持宿主 Rust 插件体量红线内）。

pub(super) const FIND_JS: &str = r#"(function () {
  if (window.__ffFind) { return; }
  var STYLE_ID = 'ff-find-style';
  var MARK_CLASS = 'ff-find-mark';
  var ACTIVE_CLASS = 'ff-find-active';
  var state = { query: '', total: 0, active: 0, marks: {} };

  function post(obj) {
    try { if (window.ipc && window.ipc.postMessage) { window.ipc.postMessage(JSON.stringify(obj)); } } catch (e) {}
  }
  function ensureStyle() {
    if (document.getElementById(STYLE_ID)) { return; }
    var style = document.createElement('style');
    style.id = STYLE_ID;
    style.textContent =
      'mark.' + MARK_CLASS + '{background:rgba(250,204,21,0.42) !important;color:inherit !important;padding:0 !important;border-radius:2px !important;box-shadow:none !important;}' +
      'mark.' + MARK_CLASS + '.' + ACTIVE_CLASS + '{background:rgba(249,115,22,0.58) !important;box-shadow:0 0 0 1px rgba(249,115,22,0.55) !important;}';
    (document.head || document.documentElement).appendChild(style);
  }
  function unwrapMarks() {
    var nodes = document.querySelectorAll('mark.' + MARK_CLASS);
    for (var i = nodes.length - 1; i >= 0; i--) {
      var el = nodes[i];
      var parent = el.parentNode;
      if (!parent) { continue; }
      while (el.firstChild) { parent.insertBefore(el.firstChild, el); }
      parent.removeChild(el);
      if (parent.normalize) { parent.normalize(); }
    }
    state.marks = {};
    state.total = 0;
    state.active = 0;
  }
  function clear() {
    unwrapMarks();
    state.query = '';
    post({ type: 'snapshot-find', query: '', total: 0, active: 0 });
  }
  function skipParent(node) {
    var SKIP = { SCRIPT: 1, STYLE: 1, NOSCRIPT: 1, TEXTAREA: 1, SELECT: 1, OPTION: 1, IFRAME: 1, SVG: 1, CANVAS: 1, INPUT: 1 };
    var el = node.parentElement;
    while (el) {
      if (SKIP[el.tagName]) { return true; }
      if (el.id === STYLE_ID) { return true; }
      if (el.hasAttribute && el.hasAttribute('data-ff-anno-ui')) { return true; }
      el = el.parentElement;
    }
    return false;
  }
  function blockOf(node) {
    var el = node.parentElement;
    if (!el) { return document.body; }
    var block = el.closest
      ? el.closest('p,div,li,h1,h2,h3,h4,h5,h6,td,th,blockquote,pre,section,article,figcaption,header,footer,nav,main,ul,ol,dl,table,tr')
      : null;
    return block || document.body;
  }
  function collect() {
    var nodes = [];
    if (!document.body) { return { nodes: nodes, text: '' }; }
    var walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT, {
      acceptNode: function (node) {
        if (!node.nodeValue || !node.nodeValue.length) { return NodeFilter.FILTER_REJECT; }
        return skipParent(node) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT;
      }
    });
    var text = '';
    var lastBlock = null;
    var node = walker.nextNode();
    while (node) {
      var el = node.parentElement;
      if (el) {
        var cs = window.getComputedStyle(el);
        if (cs && (cs.display === 'none' || cs.visibility === 'hidden')) { node = walker.nextNode(); continue; }
      }
      var block = blockOf(node);
      if (nodes.length && block !== lastBlock) { text += '\u0000'; }
      lastBlock = block;
      nodes.push({ node: node, start: text.length, end: text.length + node.nodeValue.length });
      text += node.nodeValue;
      node = walker.nextNode();
    }
    return { nodes: nodes, text: text };
  }
  function escapeRegExp(s) { return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'); }
  function applyActive() {
    var all = document.querySelectorAll('mark.' + MARK_CLASS + '.' + ACTIVE_CLASS);
    for (var i = 0; i < all.length; i++) { all[i].classList.remove(ACTIVE_CLASS); }
    var marks = state.marks[state.active] || [];
    var first = null;
    for (var j = 0; j < marks.length; j++) {
      if (!marks[j].isConnected) { continue; }
      marks[j].classList.add(ACTIVE_CLASS);
      if (!first) { first = marks[j]; }
    }
    if (first && first.scrollIntoView) {
      try { first.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'auto' }); } catch (e) { first.scrollIntoView(); }
    }
  }
  function search(query) {
    ensureStyle();
    unwrapMarks();
    state.query = String(query || '');
    var q = state.query.trim();
    if (!q) {
      post({ type: 'snapshot-find', query: state.query, total: 0, active: 0 });
      return;
    }
    var data = collect();
    var nodes = data.nodes;
    var pattern = q.split(/\s+/).map(escapeRegExp).join('[\\s]+');
    var rx;
    try { rx = new RegExp(pattern, 'gi'); } catch (e) {
      post({ type: 'snapshot-find', query: state.query, total: 0, active: 0 });
      return;
    }
    var rangesByNode = new Map();
    var total = 0;
    var cursor = 0;
    var m;
    while ((m = rx.exec(data.text)) !== null) {
      if (m[0].length === 0) { rx.lastIndex++; continue; }
      var s = m.index;
      var e = m.index + m[0].length;
      var sep = data.text.indexOf('\u0000', s);
      if (sep !== -1 && sep < e) { continue; }
      while (cursor < nodes.length && nodes[cursor].end <= s) { cursor += 1; }
      var i = cursor;
      var segments = [];
      while (i < nodes.length && nodes[i].start < e) {
        var a = Math.max(s, nodes[i].start) - nodes[i].start;
        var b = Math.min(e, nodes[i].end) - nodes[i].start;
        if (b > a) { segments.push({ node: nodes[i].node, a: a, b: b }); }
        i += 1;
      }
      if (!segments.length) { continue; }
      var idx = total;
      total += 1;
      for (var t = 0; t < segments.length; t++) {
        var seg = segments[t];
        if (!rangesByNode.has(seg.node)) { rangesByNode.set(seg.node, []); }
        rangesByNode.get(seg.node).push({ start: seg.a, end: seg.b, idx: idx });
      }
    }
    state.total = total;
    state.active = 0;
    state.marks = {};
    rangesByNode.forEach(function (ranges, node) {
      ranges.sort(function (x, y) { return y.start - x.start; });
      for (var r = 0; r < ranges.length; r++) {
        var item = ranges[r];
        if (!node.parentNode) { continue; }
        var target = node;
        if (item.end < target.nodeValue.length) { target.splitText(item.end); }
        if (item.start > 0) { target = target.splitText(item.start); }
        var mark = document.createElement('mark');
        mark.className = MARK_CLASS;
        mark.setAttribute('data-ff-find', String(item.idx));
        target.parentNode.insertBefore(mark, target);
        mark.appendChild(target);
        if (!state.marks[item.idx]) { state.marks[item.idx] = []; }
        state.marks[item.idx].push(mark);
      }
    });
    if (total > 0) { applyActive(); }
    post({ type: 'snapshot-find', query: state.query, total: state.total, active: state.active });
  }
  function step(delta) {
    if (!state.total) {
      post({ type: 'snapshot-find', query: state.query, total: 0, active: 0 });
      return;
    }
    var n = state.total;
    state.active = ((state.active + (delta | 0)) % n + n) % n;
    applyActive();
    post({ type: 'snapshot-find', query: state.query, total: state.total, active: state.active });
  }
  window.__ffFind = { search: search, step: step, clear: clear };
})();"#;
