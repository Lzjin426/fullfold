//! 网页快照正文配图右键菜单桥接脚本正文。
//!
//! 脚本只认本地 `fullfold://localhost/<本条目 id>/<真实已存相对路径>` 图片，
//! 且仅对宿主载荷 `images` 白名单里声明的目标拦截右键；网页任意路径 / 远程图 /
//! data 图、选区状态与普通右键一律不拦截、不修改快照原 DOM，也不创建任何持久
//! 悬浮按钮或热区（悬停保持原样）。右键时只在页面内临时创建一次性菜单，关闭、
//! Esc、滚动、失焦或同步切文即移除，原图与位置保持可见。

pub(super) const ADOPT_IMAGE_JS_TEMPLATE: &str = r##"(function () {
  if (window.__ffAdopt) { return; }
  var LOCAL_PREFIXES = [__LOCAL_PREFIXES__];
  var state = {
    itemId: '', images: {}, labels: {}, dark: false, menu: null, booted: false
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
  function labelFor(value) {
    var labels = state.labels || {};
    if (value === 'gallery') { return String(labels.added || '✓ 已加入图库'); }
    if (value === 'unlinked') { return String(labels.unlinked || '补记出处'); }
    return String(labels.add || '＋ 加入图库');
  }
  function isInsideMenu(ev) {
    if (!state.menu || !state.menu.host) { return false; }
    var host = state.menu.host;
    var path = ev && ev.composedPath ? ev.composedPath() : null;
    if (path) {
      for (var i = 0; i < path.length; i++) {
        if (path[i] === host) { return true; }
      }
    }
    return !!(ev && ev.target === host);
  }
  function closeMenu() {
    var menu = state.menu;
    if (!menu) { return; }
    state.menu = null;
    if (menu.host && menu.host.parentNode) { menu.host.parentNode.removeChild(menu.host); }
    post({ type: 'adopt-image-menu-state', open: false, itemId: menu.itemId, dest: menu.dest });
  }
  function applyMenuAppearance(menu) {
    if (!menu || !menu.btn || !menu.panel) { return; }
    var value = has(state.images, menu.dest) ? state.images[menu.dest] : '';
    menu.btn.textContent = labelFor(value);
    menu.btn.setAttribute('data-added', value === 'gallery' ? '1' : '0');
    menu.panel.setAttribute('data-dark', state.dark ? '1' : '0');
  }
  function openMenu(hit, x, y) {
    closeMenu();
    var doc = document;
    var root = doc.documentElement;
    if (!root || !root.appendChild || !doc.createElement) { return false; }
    var host = doc.createElement('div');
    host.setAttribute('data-ff-menu-host', '1');
    host.style.cssText = 'position:fixed;left:0;top:0;width:0;height:0;overflow:visible;pointer-events:none;z-index:2147483646;';
    var shadow = host.attachShadow ? host.attachShadow({ mode: 'closed' }) : host;
    if (!shadow || !shadow.appendChild) { return false; }
    var style = doc.createElement('style');
    style.textContent = [
      '.ff-menu{position:fixed;box-sizing:border-box;width:224px;padding:6px;border-radius:10px;',
      'border:1px solid rgba(15,23,42,.10);background:rgba(255,255,255,.98);color:#252a31;',
      'font:500 12.5px/1.2 -apple-system,BlinkMacSystemFont,"Segoe UI","Microsoft YaHei UI",sans-serif;',
      'box-shadow:0 2px 6px rgba(0,0,0,.08),0 10px 28px rgba(0,0,0,.16);',
      'pointer-events:auto;user-select:none;-webkit-user-select:none;}',
      '.ff-menu[data-dark="1"]{background:rgba(30,32,38,.98);color:#f2f2f5;border-color:rgba(255,255,255,.16);}',
      '.ff-mi{display:flex;align-items:center;width:100%;height:30px;padding:0 9px;border:0;border-radius:7px;',
      'background:transparent;color:inherit;font:inherit;text-align:left;cursor:pointer;white-space:nowrap;box-sizing:border-box;}',
      '.ff-mi:hover,.ff-mi:focus{background:rgba(0,0,0,.06);outline:none;}',
      '.ff-menu[data-dark="1"] .ff-mi:hover,.ff-menu[data-dark="1"] .ff-mi:focus{background:rgba(255,255,255,.08);}'
    ].join('');
    shadow.appendChild(style);
    var panel = doc.createElement('div');
    panel.className = 'ff-menu';
    panel.setAttribute('role', 'menu');
    panel.setAttribute('data-dark', state.dark ? '1' : '0');
    var btn = doc.createElement('button');
    btn.type = 'button';
    btn.className = 'ff-mi';
    btn.setAttribute('role', 'menuitem');
    var dest = hit.key;
    var itemId = state.itemId;
    btn.addEventListener('mousedown', function (ev) {
      if (!ev) { return; }
      if (ev.preventDefault) { ev.preventDefault(); }
      if (ev.stopPropagation) { ev.stopPropagation(); }
    });
    btn.addEventListener('contextmenu', function (ev) {
      if (!ev) { return; }
      if (ev.preventDefault) { ev.preventDefault(); }
      if (ev.stopPropagation) { ev.stopPropagation(); }
    });
    btn.addEventListener('click', function (ev) {
      if (ev) {
        if (ev.preventDefault) { ev.preventDefault(); }
        if (ev.stopPropagation) { ev.stopPropagation(); }
      }
      var menu = state.menu;
      if (!menu || menu.dest !== dest || menu.itemId !== itemId
          || state.itemId !== itemId || !has(state.images, dest)) {
        closeMenu();
        return;
      }
      closeMenu();
      post({ type: 'adopt-image', itemId: itemId, dest: dest });
    });
    panel.appendChild(btn);
    shadow.appendChild(panel);
    var menu = { host: host, panel: panel, btn: btn, dest: dest, itemId: itemId };
    state.menu = menu;
    applyMenuAppearance(menu);
    root.appendChild(host);
    var vw = typeof window.innerWidth === 'number' && window.innerWidth > 0
      ? window.innerWidth : (root.clientWidth || 0);
    var vh = typeof window.innerHeight === 'number' && window.innerHeight > 0
      ? window.innerHeight : (root.clientHeight || 0);
    var left = x, top = y;
    if (vw > 0) { left = Math.max(8, Math.min(left, vw - 224 - 8)); }
    if (vh > 0) { top = Math.max(8, Math.min(top, vh - 42 - 8)); }
    panel.style.left = Math.round(left) + 'px';
    panel.style.top = Math.round(top) + 'px';
    post({ type: 'adopt-image-menu-state', open: true, itemId: itemId, dest: dest });
    return true;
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
    if (isInsideMenu(ev)) {
      if (ev.preventDefault) { ev.preventDefault(); }
      if (ev.stopPropagation) { ev.stopPropagation(); }
      return;
    }
    var hit = contextTarget(ev);
    if (!hit) { closeMenu(); return; }
    var x = typeof ev.clientX === 'number' ? ev.clientX : NaN;
    var y = typeof ev.clientY === 'number' ? ev.clientY : NaN;
    if (!isFinite(x) || !isFinite(y)) { closeMenu(); return; }
    var opened = false;
    try { opened = openMenu(hit, x, y); } catch (e) { closeMenu(); opened = false; }
    if (!opened) { return; }
    if (ev.preventDefault) { ev.preventDefault(); }
    if (ev.stopPropagation) { ev.stopPropagation(); }
  }
  function onMouseDown(ev) {
    if (!state.menu || isInsideMenu(ev)) { return; }
    closeMenu();
  }
  function onKeyDown(ev) {
    if (!state.menu || !ev) { return; }
    var key = ev.key || '';
    if (key === 'Escape' || key === 'Esc') {
      if (ev.preventDefault) { ev.preventDefault(); }
      if (ev.stopPropagation) { ev.stopPropagation(); }
      closeMenu();
    }
  }
  function onDismiss() { closeMenu(); }
  function sync(payload) {
    payload = payload || {};
    state.itemId = typeof payload.itemId === 'string' ? payload.itemId : '';
    state.images = payload.images || {};
    state.labels = payload.labels || {};
    state.dark = !!payload.dark;
    if (state.menu) {
      var menu = state.menu;
      if (menu.itemId !== state.itemId || !has(state.images, menu.dest)) {
        closeMenu();
      } else {
        applyMenuAppearance(menu);
      }
    }
    return true;
  }
  function boot() {
    if (state.booted) { return; }
    state.booted = true;
    document.addEventListener('contextmenu', onContextMenu, true);
    document.addEventListener('mousedown', onMouseDown, true);
    document.addEventListener('keydown', onKeyDown, true);
    document.addEventListener('scroll', onDismiss, true);
    window.addEventListener('keydown', onKeyDown, true);
    window.addEventListener('scroll', onDismiss, { passive: true });
    window.addEventListener('wheel', onDismiss, { passive: true });
    window.addEventListener('resize', onDismiss);
    window.addEventListener('blur', onDismiss);
    document.addEventListener('visibilitychange', function () {
      if (document.hidden) { closeMenu(); }
    });
  }

  window.__ffAdopt = { sync: sync, close: closeMenu };
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', boot, { once: true });
  } else {
    boot();
  }
})();"##;
