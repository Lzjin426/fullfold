//! 网页快照正文配图右上角「加入图库」桥接脚本正文。
//!
//! 脚本只认本地 `fullfold://localhost/<本条目 id>/<真实已存相对路径>` 图片，
//! 且仅渲染宿主载荷 `images` 白名单里声明的目标；网页任意路径 / 远程图 / data
//! 图一律不创建按钮、不发送 IPC。按钮通过 Closed Shadow DOM 悬浮在图片右上角，
//! 不修改快照原 DOM，也不拦截图片本体的点击预览。

pub(super) const ADOPT_IMAGE_JS_TEMPLATE: &str = r##"(function () {
  if (window.__ffAdopt) { return; }
  var LOCAL_PREFIXES = [__LOCAL_PREFIXES__];
  var state = {
    payload: null, itemId: '', labels: {}, dark: false, images: {},
    host: null, shadow: null, buttons: [], scheduled: false,
    booted: false, observer: null
  };

  function has(obj, key) { return Object.prototype.hasOwnProperty.call(obj, key); }
  function post(obj) {
    try {
      if (window.ipc && window.ipc.postMessage) { window.ipc.postMessage(JSON.stringify(obj)); }
    } catch (e) {}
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

  function ensureHost() {
    var root = document.documentElement;
    if (!root || !document.createElement) { return false; }
    if (state.host && root.contains && root.contains(state.host)) { return true; }
    var host = document.createElement('div');
    host.setAttribute('data-ff-adopt-ui', '1');
    host.setAttribute('data-ff-adopt-host', '1');
    host.style.cssText = 'position:fixed;left:0;top:0;width:0;height:0;overflow:visible;z-index:2147483646;pointer-events:none;';
    root.appendChild(host);
    var shadow = host.attachShadow ? host.attachShadow({ mode: 'closed' }) : host;
    var style = document.createElement('style');
    style.textContent = [
      '.ff-adopt{position:absolute;display:none;align-items:center;gap:3px;height:26px;padding:0 9px;',
      'border-radius:8px;border:1px solid rgba(15,23,42,.10);background:rgba(255,255,255,.94);',
      'color:#252a31;font:500 12px/1 -apple-system,BlinkMacSystemFont,"Segoe UI","Microsoft YaHei UI",sans-serif;',
      'white-space:nowrap;cursor:pointer;box-shadow:0 1px 2px rgba(0,0,0,.05),0 4px 14px rgba(0,0,0,.10);',
      'transform:translateX(-100%);user-select:none;-webkit-user-select:none;pointer-events:auto;margin:0;}',
      '.ff-adopt[data-added="1"]{color:#5b5b62;background:rgba(255,255,255,.85);}',
      '.ff-adopt[data-dark="1"]{color:#f2f2f5;background:rgba(30,32,38,.92);border-color:rgba(255,255,255,.16);}',
      '.ff-adopt[data-dark="1"][data-added="1"]{color:#c7c7cc;background:rgba(30,32,38,.84);}',
      '.ff-adopt:hover{filter:brightness(.97);}'
    ].join('');
    shadow.appendChild(style);
    state.host = host;
    state.shadow = shadow;
    return true;
  }

  function updateEntry(entry) {
    var st = has(state.images, entry.key) ? state.images[entry.key] : null;
    if (st === null) { entry.btn.style.display = 'none'; return; }
    var added = st === 'gallery';
    var labels = state.labels || {};
    entry.btn.textContent = added
      ? String(labels.added || '✓ 已加入图库')
      : String(labels.add || '＋ 加入图库');
    entry.btn.setAttribute('data-added', added ? '1' : '0');
    entry.btn.setAttribute('data-dark', state.dark ? '1' : '0');
    entry.btn.setAttribute('data-dest', entry.key);
  }

  function createEntry(img, key) {
    var btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'ff-adopt';
    btn.setAttribute('data-ff-adopt', '1');
    var entry = { img: img, key: key, btn: btn };
    btn.addEventListener('mousedown', function (ev) {
      if (ev && ev.stopPropagation) { ev.stopPropagation(); }
    });
    btn.addEventListener('click', function (ev) {
      if (ev && ev.preventDefault) { ev.preventDefault(); }
      if (ev && ev.stopPropagation) { ev.stopPropagation(); }
      post({ type: 'adopt-image', itemId: state.itemId, dest: entry.key });
    });
    (state.shadow || state.host).appendChild(btn);
    return entry;
  }

  function rescan() {
    if (!ensureHost()) { return; }
    var imgs = document.querySelectorAll ? document.querySelectorAll('img') : [];
    var seen = [];
    for (var i = 0; i < imgs.length; i++) {
      var img = imgs[i];
      if (!img || !img.getAttribute) { continue; }
      var key = imageDest(img);
      if (!key || !has(state.images, key)) { continue; }
      var entry = null;
      for (var j = 0; j < state.buttons.length; j++) {
        if (state.buttons[j].img === img) { entry = state.buttons[j]; break; }
      }
      if (!entry) { entry = createEntry(img, key); }
      entry.key = key;
      updateEntry(entry);
      seen.push(entry);
    }
    for (var k = 0; k < state.buttons.length; k++) {
      var e = state.buttons[k];
      if (seen.indexOf(e) >= 0) { continue; }
      if (e.btn && e.btn.parentNode) { e.btn.parentNode.removeChild(e.btn); }
    }
    state.buttons = seen;
    layout();
  }

  function layout() {
    state.scheduled = false;
    for (var i = 0; i < state.buttons.length; i++) {
      var entry = state.buttons[i];
      var img = entry.img;
      if (!img || !img.getBoundingClientRect || !has(state.images, entry.key)) {
        entry.btn.style.display = 'none';
        continue;
      }
      var rect = img.getBoundingClientRect();
      if (!rect || rect.width < 120 || rect.height < 48) {
        entry.btn.style.display = 'none';
        continue;
      }
      entry.btn.style.left = (rect.right - 8) + 'px';
      entry.btn.style.top = (rect.top + 8) + 'px';
      entry.btn.style.display = 'inline-flex';
    }
  }

  function schedule() {
    if (state.scheduled) { return; }
    state.scheduled = true;
    var raf = window.requestAnimationFrame || function (fn) { return setTimeout(fn, 16); };
    raf(function () { layout(); });
  }

  function sync(payload) {
    payload = payload || {};
    state.payload = payload;
    state.itemId = typeof payload.itemId === 'string' ? payload.itemId : '';
    state.labels = payload.labels || {};
    state.dark = !!payload.dark;
    state.images = payload.images || {};
    if (state.booted) { rescan(); }
    return true;
  }

  function boot() {
    state.booted = true;
    ensureHost();
    document.addEventListener('scroll', function () { schedule(); }, true);
    window.addEventListener('resize', function () { schedule(); });
    document.addEventListener('load', function (ev) {
      var target = ev && ev.target;
      var tag = target && target.tagName ? String(target.tagName).toUpperCase() : '';
      if (tag === 'IMG') { rescan(); }
    }, true);
    if (document.body && window.MutationObserver) {
      state.observer = new MutationObserver(function () { schedule(); });
      state.observer.observe(document.body, {
        childList: true, subtree: true, attributes: true,
        attributeFilter: ['src', 'srcset', 'style', 'class']
      });
    }
    rescan();
  }

  window.__ffAdopt = { sync: sync, rescan: rescan };
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', boot, { once: true });
  } else {
    boot();
  }
})();"##;
