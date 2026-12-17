//! 网页快照正文配图右键菜单桥接脚本正文。
//!
//! 脚本只认本地 `fullfold://localhost/<本条目 id>/<真实已存相对路径>` 图片，
//! 且仅对宿主载荷 `images` 白名单里声明的目标拦截右键；网页任意路径 / 远程图 /
//! data 图、选区状态与普通右键一律不拦截、不修改快照原 DOM，也不创建任何悬浮
//! 按钮或热区（悬停保持原样）。

pub(super) const ADOPT_IMAGE_JS_TEMPLATE: &str = r##"(function () {
  if (window.__ffAdopt) { return; }
  var LOCAL_PREFIXES = [__LOCAL_PREFIXES__];
  var state = {
    itemId: '', images: {}, booted: false
  };

  function has(obj, key) { return Object.prototype.hasOwnProperty.call(obj, key); }
  function post(obj) {
    try {
      if (window.ipc && window.ipc.postMessage) {
        window.ipc.postMessage(JSON.stringify(obj));
        return true;
      }
    } catch (e) {}
    return false;
  }
  function decodeSafe(raw) {
    try { return decodeURIComponent(raw); } catch (e) { return raw; }
  }
  function destFromLocal(raw) {
    var src = String(raw || '').trim();
    if (!src) { return null; }
    var lower = src.toLowerCase();
    var tail = null;
    for (var i = 0; i < LOCAL_PREFIXES.length; i++) {
      if (lower.indexOf(LOCAL_PREFIXES[i]) === 0) { tail = src.slice(LOCAL_PREFIXES[i].length); break; }
    }
    if (tail === null) { return null; }
    tail = tail.split('#')[0].split('?')[0];
    var parts = tail.split('/');
    if (parts.length < 2) { return null; }
    if (!state.itemId || parts[0] !== state.itemId) { return null; }
    var rel = decodeSafe(parts.slice(1).join('/')).replace(/^\/+/, '');
    if (!rel || rel === '.' || rel.indexOf('\0') >= 0 || rel.indexOf('\\') >= 0) { return null; }
    if (rel === '..' || rel.indexOf('../') === 0 || rel.indexOf('/../') >= 0 || rel.slice(-3) === '/..') { return null; }
    return 'files/' + rel;
  }
  function destFromRelative(attr) {
    var raw = String(attr || '').trim();
    if (!raw || raw.indexOf('://') >= 0 || raw.charAt(0) === '/' || raw.charAt(0) === '#') { return null; }
    raw = raw.split('#')[0].split('?')[0];
    var rel = decodeSafe(raw).replace(/^\.\//, '').replace(/^files\//, '');
    if (!rel || rel.indexOf('..') >= 0 || rel.indexOf('\0') >= 0 || rel.indexOf('\\') >= 0) { return null; }
    if (!/^(inline\/|cover\.)/.test(rel)) { return null; }
    return 'files/' + rel;
  }
  function imageDest(img) {
    var fromProp = destFromLocal(img.currentSrc || img.src || '');
    if (fromProp) { return fromProp; }
    var attr = img.getAttribute ? img.getAttribute('src') : '';
    if (!attr) { return null; }
    var fromAttr = destFromLocal(attr);
    if (fromAttr) { return fromAttr; }
    return destFromRelative(attr);
  }
  function selectionActive() {
    try {
      var sel = window.getSelection ? window.getSelection()
        : (document.getSelection ? document.getSelection() : null);
      if (sel && !sel.isCollapsed) {
        var text = sel.toString ? sel.toString() : '';
        if (String(text).trim()) { return true; }
      }
    } catch (e) {}
    return false;
  }
  function contextTarget(ev) {
    if (!ev || ev.defaultPrevented) { return null; }
    if (ev.button !== undefined && ev.button !== 2) { return null; }
    if (selectionActive()) { return null; }
    var el = ev.target;
    if (!el) { return null; }
    var img = el.tagName && String(el.tagName).toUpperCase() === 'IMG'
      ? el
      : (el.closest ? el.closest('img') : null);
    if (!img) { return null; }
    var key = imageDest(img);
    if (!key || !has(state.images, key)) { return null; }
    return { img: img, key: key };
  }
  function onContextMenu(ev) {
    var hit = contextTarget(ev);
    if (!hit) { return; }
    var x = typeof ev.clientX === 'number' ? ev.clientX : NaN;
    var y = typeof ev.clientY === 'number' ? ev.clientY : NaN;
    if (!isFinite(x) || !isFinite(y)) { return; }
    if (!post({ type: 'adopt-image-menu', itemId: state.itemId, dest: hit.key, x: x, y: y })) {
      return;
    }
    if (ev.preventDefault) { ev.preventDefault(); }
    if (ev.stopPropagation) { ev.stopPropagation(); }
  }
  function sync(payload) {
    payload = payload || {};
    state.itemId = typeof payload.itemId === 'string' ? payload.itemId : '';
    state.images = payload.images || {};
    return true;
  }
  function boot() {
    if (state.booted) { return; }
    state.booted = true;
    document.addEventListener('contextmenu', onContextMenu, true);
  }

  window.__ffAdopt = { sync: sync };
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', boot, { once: true });
  } else {
    boot();
  }
})();"##;
