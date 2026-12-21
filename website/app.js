(() => {
  const root = document.documentElement;
  const topbar = document.getElementById('topbar');
  const langToggle = document.getElementById('langToggle');
  const themeToggle = document.getElementById('themeToggle');
  const toastEl = document.getElementById('toast');
  const reduceMotion = matchMedia('(prefers-reduced-motion: reduce)');
  const description = document.querySelector('meta[name="description"]');
  const englishDescription = document.querySelector('meta[name="description-en"]');
  const chineseDescription = description?.content;
  const isEnglish = () => root.lang === 'en';
  const currentLocale = () => (isEnglish() ? 'en' : 'zh');

  /* 0. Toast */
  let toastTimer = null;
  function showToast(msg) {
    if (!toastEl) return;
    toastEl.textContent = msg;
    toastEl.classList.add('show');
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => toastEl.classList.remove('show'), 2100);
  }

  /* 1. 浅/深双模式切换（同步切换静态截图浅/深版本与在线试玩主题） */
  let reloadLiveDemoForTheme = null;
  function syncHeroSlidesTheme() {
    const dark = root.dataset.theme === 'dark';
    document.querySelectorAll('.window-slide[data-light][data-dark]').forEach(img => {
      const next = dark ? img.dataset.dark : img.dataset.light;
      if (next && img.getAttribute('src') !== next) img.setAttribute('src', next);
    });
  }
  function setTheme(theme, persist) {
    if (theme === 'dark') {
      root.dataset.theme = 'dark';
    } else {
      delete root.dataset.theme;
    }
    syncHeroSlidesTheme();
    if (themeToggle) themeToggle.setAttribute('aria-pressed', theme === 'dark' ? 'true' : 'false');
    if (persist) {
      try { localStorage.setItem('fullfold-theme', theme); } catch {}
    }
    if (typeof reloadLiveDemoForTheme === 'function') reloadLiveDemoForTheme();
  }
  syncHeroSlidesTheme();
  if (themeToggle) {
    themeToggle.setAttribute('aria-pressed', root.dataset.theme === 'dark' ? 'true' : 'false');
    themeToggle.addEventListener('click', () => {
      setTheme(root.dataset.theme === 'dark' ? 'light' : 'dark', true);
    });
  }
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', e => {
    try {
      if (!localStorage.getItem('fullfold-theme')) setTheme(e.matches ? 'dark' : 'light', false);
    } catch {}
  });

  /* 2. 首屏滚动驱动（4 张小点缀卡轻柔汇入，主窗口保持绝对平正无斜度） */
  let ticking = false;
  function onScroll() {
    ticking = false;
    const y = window.scrollY;
    if (topbar) topbar.classList.toggle('scrolled', y > 48);
    if (reduceMotion.matches) {
      root.style.setProperty('--sp', '0');
      return;
    }
    const sp = Math.min(1, Math.max(0, y / 460));
    root.style.setProperty('--sp', sp.toFixed(4));
  }
  window.addEventListener('scroll', () => {
    if (!ticking) {
      ticking = true;
      requestAnimationFrame(onScroll);
    }
  }, { passive: true });
  onScroll();

  let refreshHome;
  /* 中英双语切换 */
  const translations = [...document.querySelectorAll('[data-en]')].map(el => {
    const key = el.tagName === 'IMG' ? 'alt' : 'innerHTML';
    return { el, key, zh: el[key] };
  });

  const tooltips = [...document.querySelectorAll('[data-title-en]')].map(el => ({
    el, zh: el.title,
  }));

  function setLanguage(locale) {
    const en = locale === 'en';
    root.lang = locale;
    if (description && englishDescription) {
      description.content = en ? englishDescription.content : chineseDescription;
    }
    for (const { el, zh } of tooltips) el.title = en ? el.dataset.titleEn : zh;
    for (const { el, key, zh } of translations) {
      el[key] = en ? el.dataset.en : zh;
    }
    if (langToggle) langToggle.textContent = en ? '中文' : 'EN';
    refreshHome?.();
  }

  if (langToggle) {
    langToggle.addEventListener('click', () => {
      const next = isEnglish() ? 'zh-CN' : 'en';
      setLanguage(next);
      try { localStorage.setItem('fullfold-language', next); } catch {}
    });
  }

  if (isEnglish()) setLanguage('en');
  root.classList.remove('translating');
  const heroEl = document.getElementById('hero');
  if (!heroEl) return;

  /* 桌面首屏轻柔指针视差（仅作用于 4 张点缀卡） */
  if (matchMedia('(pointer: fine)').matches) {
    let tx = 0, ty = 0, cx = 0, cy = 0, rafId = null;
    function stepParallax() {
      if (reduceMotion.matches) {
        rafId = null;
        root.style.setProperty('--mx', '0');
        root.style.setProperty('--my', '0');
        return;
      }
      cx += (tx - cx) * 0.1;
      cy += (ty - cy) * 0.1;
      root.style.setProperty('--mx', cx.toFixed(4));
      root.style.setProperty('--my', cy.toFixed(4));
      if (Math.abs(tx - cx) > 0.002 || Math.abs(ty - cy) > 0.002) {
        rafId = requestAnimationFrame(stepParallax);
      } else {
        rafId = null;
      }
    }
    heroEl.addEventListener('pointermove', e => {
      if (reduceMotion.matches) return;
      const rect = heroEl.getBoundingClientRect();
      tx = ((e.clientX - rect.left) / rect.width - 0.5) * 2;
      ty = ((e.clientY - rect.top) / Math.max(1, Math.min(rect.height, 640)) - 0.5) * 2;
      if (!rafId) rafId = requestAnimationFrame(stepParallax);
    }, { passive: true });
    heroEl.addEventListener('pointerleave', () => {
      tx = 0; ty = 0;
      if (!rafId) rafId = requestAnimationFrame(stepParallax);
    });
  }

  /* 3. 三端平等下载按钮（不标版本号） */
  const plat = navigator.platform || '';
  const detectedOs = plat.startsWith('Win') ? 'win' : plat.startsWith('Linux') ? 'linux' : 'mac';
  document.querySelectorAll('.dl-btn[data-os]').forEach(btn => {
    btn.classList.toggle('is-current', btn.dataset.os === detectedOs);
  });

  /* 4. 首屏真软件视图切换 + 浏览器实时在线试玩（桌面端自动无缝切入） */
  const heroStage = document.getElementById('heroStage');
  const heroSwitcher = document.getElementById('heroSwitcher');
  const liveDemoFrame = document.getElementById('liveDemoFrame');

  let demoState = 'idle'; // idle | loading | ready | static
  let currentHeroView = 'gallery';

  function supportsLiveDemo() {
    if (location.protocol !== 'http:' && location.protocol !== 'https:') return false;
    if (window.innerWidth < 960) return false;
    try {
      const c = document.createElement('canvas');
      return !!(c.getContext('webgl2') || c.getContext('webgl'));
    } catch {
      return false;
    }
  }

  function buildDemoUrl(view, embed) {
    const p = new URLSearchParams();
    p.set('v', 'f02d8f5a22da');
    if (embed) p.set('embed', '1');
    p.set('theme', root.dataset.theme === 'dark' ? 'dark' : 'light');
    p.set('lang', currentLocale());
    if (view === 'clips') p.set('scene', 'article');
    return `demo/index.html?${p.toString()}`;
  }

  /* 语言切换不刷新 iframe：postMessage 通知 wasm 原地切换 Locale 并同步演示内容。 */
  function postDemoLocale() {
    if (!liveDemoFrame || demoState === 'idle' || demoState === 'static') return;
    try {
      liveDemoFrame.contentWindow?.postMessage(
        { type: 'fullfold:set-locale', locale: currentLocale() },
        '*'
      );
    } catch {}
  }

  function syncDemoUi() {
    if (!heroStage) return;
    heroStage.dataset.demo = demoState;
  }

  /* 首屏软件窗口四周拖拽缩放（左/右/下可见拖动栏 + 四角热区，双击边缘或点按钮还原） */
  const heroWindowShell = document.getElementById('heroWindowShell');
  const heroWindowFrame = document.getElementById('heroWindowFrame');
  const resetSizeBtn = document.getElementById('resetSizeBtn');

  function resetHeroWindowSize() {
    if (!heroStage || !heroWindowFrame) return;
    heroStage.classList.remove('is-resized');
    heroStage.style.maxWidth = '';
    heroWindowFrame.style.height = '';
    if (resetSizeBtn) resetSizeBtn.hidden = true;
  }

  if (heroStage && heroWindowShell && heroWindowFrame) {
    heroWindowShell.querySelectorAll('.resize-handle').forEach(handle => {
      handle.addEventListener('dblclick', resetHeroWindowSize);
      handle.addEventListener('pointerdown', e => {
        if (window.innerWidth < 960 || e.button !== 0) return;
        e.preventDefault();
        const dir = handle.dataset.resize || '';
        const startX = e.clientX;
        const startY = e.clientY;
        const rect = heroWindowFrame.getBoundingClientRect();
        const startW = rect.width;
        const startH = rect.height;
        const maxW = Math.min(1320, window.innerWidth - 64);
        const minW = 720;
        const maxH = 860;
        const minH = 440;

        document.body.classList.add('is-resizing');
        handle.classList.add('is-active');
        heroStage.classList.add('is-resized');
        heroStage.style.maxWidth = `${Math.round(startW)}px`;
        heroWindowFrame.style.height = `${Math.round(startH)}px`;
        if (resetSizeBtn) resetSizeBtn.hidden = false;

        try { handle.setPointerCapture(e.pointerId); } catch {}

        function onMove(ev) {
          const dx = ev.clientX - startX;
          const dy = ev.clientY - startY;
          if (dir.includes('e')) {
            const nextW = Math.max(minW, Math.min(maxW, startW + dx * 2));
            heroStage.style.maxWidth = `${Math.round(nextW)}px`;
          } else if (dir.includes('w')) {
            const nextW = Math.max(minW, Math.min(maxW, startW - dx * 2));
            heroStage.style.maxWidth = `${Math.round(nextW)}px`;
          }
          if (dir.includes('s')) {
            const nextH = Math.max(minH, Math.min(maxH, startH + dy));
            heroWindowFrame.style.height = `${Math.round(nextH)}px`;
          } else if (dir.includes('n')) {
            const nextH = Math.max(minH, Math.min(maxH, startH - dy));
            heroWindowFrame.style.height = `${Math.round(nextH)}px`;
          }
        }

        function onUp() {
          document.body.classList.remove('is-resizing');
          handle.classList.remove('is-active');
          window.removeEventListener('pointermove', onMove);
          window.removeEventListener('pointerup', onUp);
          window.removeEventListener('pointercancel', onUp);
        }

        window.addEventListener('pointermove', onMove);
        window.addEventListener('pointerup', onUp);
        window.addEventListener('pointercancel', onUp);
      });
    });
  }

  if (resetSizeBtn) {
    resetSizeBtn.addEventListener('click', resetHeroWindowSize);
  }

  let demoFallbackTimer = null;

  /* 首屏试玩离屏休眠：iframe 滚出视口或页面切到后台时，通知 wasm 暂停动画帧回路，
     滚回首屏/回到前台立即唤醒。只发变化，静止时零消息、零主线程占用。 */
  let demoInView = !("IntersectionObserver" in window);
  let demoVisibleSent = null;
  const demoOrigin =
    location.origin && location.origin !== "null" ? location.origin : "*";

  function postDemoVisibility(force) {
    if (!liveDemoFrame || demoState === "idle" || demoState === "static") return;
    const visible = demoInView && document.visibilityState !== "hidden";
    if (!force && visible === demoVisibleSent) return;
    demoVisibleSent = visible;
    try {
      liveDemoFrame.contentWindow?.postMessage(
        { type: "fullfold-demo-visibility", visible },
        demoOrigin
      );
    } catch {}
  }

  if (liveDemoFrame && "IntersectionObserver" in window) {
    const demoObserver = new IntersectionObserver(
      entries => {
        for (const entry of entries) {
          demoInView = entry.isIntersecting && entry.intersectionRatio > 0;
        }
        postDemoVisibility(false);
      },
      { threshold: [0, 0.01] }
    );
    demoObserver.observe(liveDemoFrame);
  }
  document.addEventListener("visibilitychange", () => postDemoVisibility(false));

  function startLiveDemo(view) {
    if (!liveDemoFrame || !supportsLiveDemo()) return;
    clearTimeout(demoFallbackTimer);
    demoState = 'loading';
    demoVisibleSent = null;
    syncDemoUi();
    liveDemoFrame.src = buildDemoUrl(view || currentHeroView, true);
    demoFallbackTimer = setTimeout(() => {
      if (demoState === 'loading') {
        demoState = 'static';
        syncDemoUi();
      }
    }, 18000);
  }

  reloadLiveDemoForTheme = () => {
    if (demoState === 'ready' || demoState === 'loading') {
      startLiveDemo(currentHeroView);
    } else {
      syncDemoUi();
    }
  };

  window.addEventListener('message', e => {
    if (!e || !e.data) return;
    if (e.data.type === 'fullfold-demo-ready' && (demoState === 'loading' || demoState === 'ready')) {
      clearTimeout(demoFallbackTimer);
      demoState = 'ready';
      syncDemoUi();
      // 首帧刚就绪，按当前视口状态补发一次：离屏加载的 iframe 立刻休眠。
      postDemoVisibility(true);
      // 首帧就绪前若用户已切换语言，这里补发当前语言，避免丢失。
      postDemoLocale();
    } else if (e.data.type === 'fullfold-demo-error') {
      clearTimeout(demoFallbackTimer);
      demoState = 'static';
      syncDemoUi();
    }
  });

  function setHeroView(view) {
    if (!heroStage || !heroSwitcher) return;
    currentHeroView = view;
    heroStage.dataset.view = view;
    heroSwitcher.dataset.active = view === 'clips' ? '1' : '0';
    heroSwitcher.querySelectorAll('button').forEach(b => {
      const on = b.dataset.t === view;
      b.classList.toggle('active', on);
      b.setAttribute('aria-selected', on ? 'true' : 'false');
    });
    heroStage.querySelectorAll('.window-slide').forEach(img => {
      img.classList.toggle('active', img.dataset.s === view);
    });
    if (demoState === 'ready' || demoState === 'loading') {
      startLiveDemo(view);
    } else {
      syncDemoUi();
    }
  }
  if (heroSwitcher) {
    heroSwitcher.querySelectorAll('button').forEach(btn => {
      btn.addEventListener('click', () => setHeroView(btn.dataset.t));
    });
  }
  document.querySelectorAll('[data-hero-jump]').forEach(card => {
    card.addEventListener('click', () => {
      const targetId = card.dataset.heroJump === 'clips' ? 'readerDemo' : 'galleryDemo';
      const targetEl = document.getElementById(targetId);
      if (targetEl) targetEl.scrollIntoView({ behavior: 'smooth', block: 'center' });
    });
  });

  /* 桌面端零延迟立即启动在线试玩；小屏或不支持 WebGL 时回退静态截图 */
  if (supportsLiveDemo()) {
    startLiveDemo(currentHeroView);
  } else {
    demoState = 'static';
    syncDemoUi();
  }

  /* 5. 网页剪藏卡片：纯净阅读 ↔ 离线快照 + 5 色划词 */
  const readerDemo = document.getElementById('readerDemo');
  const rdSeg = document.getElementById('rdSeg');
  function setReaderMode(mode) {
    if (!readerDemo) return;
    readerDemo.dataset.mode = mode;
    if (rdSeg) rdSeg.dataset.active = mode === 'snapshot' ? '1' : '0';
    readerDemo.querySelectorAll('[data-rmode]').forEach(b => {
      const on = b.dataset.rmode === mode;
      b.classList.toggle('active', on);
      b.setAttribute('aria-selected', on ? 'true' : 'false');
    });
    readerDemo.querySelectorAll('[data-rpane]').forEach(p => {
      p.classList.toggle('active', p.dataset.rpane === mode);
    });
  }
  if (readerDemo) {
    readerDemo.querySelectorAll('[data-rmode]').forEach(btn => {
      btn.addEventListener('click', () => setReaderMode(btn.dataset.rmode));
    });
    readerDemo.querySelectorAll('.rd-sw').forEach(dot => {
      dot.addEventListener('click', () => {
        const c = dot.dataset.hl;
        readerDemo.dataset.hl = c;
        readerDemo.querySelectorAll('.rd-sw').forEach(d => {
          const on = d.dataset.hl === c;
          d.classList.toggle('active', on);
          d.setAttribute('aria-pressed', on ? 'true' : 'false');
        });
      });
    });
  }

  /* 6. 视觉图库卡片：12 色主色板 + 空格透明快看 */
  const paletteSamples = [
    {
      img: 'assets/glass.webp',
      hex: '#2672B2',
      exif: '1200 × 896 · WEBP · 79 KB',
      zh: '钴蓝玻璃 · 1200 × 896',
      en: 'Cobalt glass · 1200 × 896',
      ribbon: ['#0E2C59', '#194985', '#2672B2', '#3F8ED0', '#6AB0E5', '#A7CEE8', '#D7D1C5', '#C2B8A6', '#9D9280', '#706557', '#4B443B', '#25221E'],
    },
    {
      img: 'assets/grid.webp',
      hex: '#C35C41',
      exif: '1280 × 714 · WEBP · 138 KB',
      zh: '几何配色 · 1280 × 714',
      en: 'Bauhaus geometry · 1280 × 714',
      ribbon: ['#9B3D26', '#C35C41', '#D97B5E', '#E8B39A', '#1E3C72', '#2E589E', '#5783C4', '#A8BEDD', '#EFE8DC', '#DFD5C3', '#B6AA97', '#4A4640'],
    },
    {
      img: 'assets/botanical.webp',
      hex: '#EFE4CE',
      exif: '896 × 1200 · WEBP · 321 KB',
      zh: '博物插画 · 896 × 1200',
      en: 'Botanical plate · 896 × 1200',
      ribbon: ['#FAF4E6', '#EFE4CE', '#E2D2B4', '#CEBC9B', '#B09C7C', '#8F846D', '#6D7A67', '#4F6154', '#4B5B73', '#354459', '#2A3342', '#1C222B'],
    },
    {
      img: 'assets/arch.webp',
      hex: '#98C8E9',
      exif: '896 × 1200 · WEBP · 59 KB',
      zh: '极简建筑 · 896 × 1200',
      en: 'Aegean arch · 896 × 1200',
      ribbon: ['#3E8AC7', '#66A7DB', '#98C8E9', '#BEDDF3', '#E4EFF7', '#F6F4EF', '#EAE5DC', '#D8D1C6', '#BFB7AA', '#9B9386', '#726B61', '#3E3B36'],
    },
  ];
  const galleryDemo = document.getElementById('galleryDemo');
  const gdRibbon = document.getElementById('gdRibbon');
  const gdExif = document.getElementById('gdExif');
  const paletteHex = document.getElementById('paletteHex');
  const copyHexDot = document.getElementById('copyHexDot');
  const gdQlImg = document.getElementById('gdQlImg');
  const gdQlTitle = document.getElementById('gdQlTitle');
  const gdQuicklook = document.getElementById('gdQuicklook');
  let activeGalleryIdx = 0;

  function renderGalleryItem(idx, filterMode) {
    activeGalleryIdx = idx;
    const item = paletteSamples[idx];
    if (!item) return;
    document.querySelectorAll('#gdGrid .gd-tile').forEach(tile => {
      const i = Number(tile.dataset.idx);
      tile.classList.toggle('active', i === idx);
      tile.classList.toggle('dimmed', filterMode !== undefined && filterMode !== 'all' && i !== Number(filterMode));
    });
    if (paletteHex) paletteHex.textContent = item.hex;
    if (copyHexDot) copyHexDot.style.background = item.hex;
    if (gdExif) gdExif.textContent = item.exif;
    if (gdQlImg) gdQlImg.src = item.img;
    if (gdQlTitle) gdQlTitle.textContent = isEnglish() ? item.en : item.zh;
    if (gdRibbon) {
      if (gdRibbon.children.length !== 12) {
        gdRibbon.innerHTML = item.ribbon.map(c => `<i style="background:${c}"></i>`).join('');
      } else {
        [...gdRibbon.children].forEach((bar, i) => { bar.style.background = item.ribbon[i]; });
      }
    }
  }

  function setQuickLook(open) {
    if (!galleryDemo) return;
    galleryDemo.dataset.quicklook = open ? 'true' : 'false';
    if (gdQuicklook) gdQuicklook.setAttribute('aria-hidden', open ? 'false' : 'true');
  }

  document.querySelectorAll('[data-gfilter]').forEach(btn => {
    btn.addEventListener('click', () => {
      const val = btn.dataset.gfilter;
      document.querySelectorAll('[data-gfilter]').forEach(b => b.classList.toggle('active', b === btn));
      setQuickLook(false);
      renderGalleryItem(val === 'all' ? activeGalleryIdx : Number(val), val);
    });
  });

  document.querySelectorAll('#gdGrid .gd-tile').forEach(tile => {
    tile.addEventListener('click', () => {
      renderGalleryItem(Number(tile.dataset.idx), 'all');
      document.querySelectorAll('[data-gfilter]').forEach(b => b.classList.toggle('active', b.dataset.gfilter === 'all'));
      setQuickLook(true);
    });
  });

  const gdSpaceBtn = document.getElementById('gdSpaceBtn');
  if (gdSpaceBtn) {
    gdSpaceBtn.addEventListener('click', () => {
      setQuickLook(galleryDemo && galleryDemo.dataset.quicklook !== 'true');
    });
  }
  const gdQlClose = document.getElementById('gdQlClose');
  if (gdQlClose) gdQlClose.addEventListener('click', () => setQuickLook(false));
  if (gdQuicklook) {
    gdQuicklook.addEventListener('click', e => {
      if (e.target === gdQuicklook) setQuickLook(false);
    });
  }
  document.addEventListener('keydown', e => {
    if (e.key === 'Escape' && galleryDemo && galleryDemo.dataset.quicklook === 'true') {
      setQuickLook(false);
    }
  });

  const copyHexBtn = document.getElementById('copyHexBtn');
  if (copyHexBtn) {
    copyHexBtn.addEventListener('click', () => {
      const hex = paletteSamples[activeGalleryIdx].hex;
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(hex).catch(() => {});
      }
      showToast(isEnglish() ? `Copied ${hex}` : `已复制色值 ${hex}`);
    });
  }

  /* 7. 性能实测横条：macOS / Windows 切换 */
  const benchData = {
    mac: {
      launch: '232',
      search: '15.7',
      hz: '120',
      footZh: 'Apple M5 · 万条库 221 MB 内存',
      footEn: '10,000-item library · Apple M5 · 221 MB peak RAM',
    },
    win: {
      launch: '602',
      search: '27.1',
      hz: '144',
      footZh: 'Windows 11 · 万条库 449 MB 内存',
      footEn: '10,000-item library · Windows 11 · 449 MB peak RAM',
    },
  };
  let activeBench = 'mac';
  const benchSwitch = document.getElementById('benchSwitch');
  function renderBench(key) {
    activeBench = key;
    const d = benchData[key];
    if (!d) return;
    if (benchSwitch) {
      benchSwitch.dataset.active = key === 'win' ? '1' : '0';
      benchSwitch.querySelectorAll('button').forEach(b => {
        const on = b.dataset.bench === key;
        b.classList.toggle('active', on);
        b.setAttribute('aria-selected', on ? 'true' : 'false');
      });
    }
    const setT = (id, v) => { const el = document.getElementById(id); if (el) el.textContent = v; };
    setT('metricLaunch', d.launch);
    setT('metricSearch', d.search);
    setT('metricHz', d.hz);
    setT('benchFootnote', isEnglish() ? d.footEn : d.footZh);
  }
  if (benchSwitch) {
    benchSwitch.querySelectorAll('button').forEach(btn => {
      btn.addEventListener('click', () => renderBench(btn.dataset.bench));
    });
  }

  /* 8. 本地文件一体卡切换 + CLI 复制 */
  function renderFileTab(key) {
    document.querySelectorAll('.ftab[data-file]').forEach(tab => {
      const on = tab.dataset.file === key;
      tab.classList.toggle('active', on);
      tab.setAttribute('aria-selected', on ? 'true' : 'false');
    });
    document.querySelectorAll('.fpane[data-fpane]').forEach(pane => {
      pane.classList.toggle('active', pane.dataset.fpane === key);
    });
  }
  document.querySelectorAll('.ftab[data-file]').forEach(tab => {
    tab.addEventListener('click', () => renderFileTab(tab.dataset.file));
  });

  const copyCliBtn = document.getElementById('copyCliBtn');
  if (copyCliBtn) {
    copyCliBtn.addEventListener('click', () => {
      const cmd = 'fullfold search "液态玻璃" --json';
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(cmd).catch(() => {});
      }
      showToast(isEnglish() ? 'Copied CLI command' : '已复制命令行指令');
    });
  }

  /* 9. 原生无障碍弹窗（平滑进场 + 离场） */
  const triggerMap = new WeakMap();
  const zoomImg = document.querySelector('#zoom img');

  function openModal(dialog) {
    if (!dialog || dialog.open) return;
    dialog.showModal();
    requestAnimationFrame(() => dialog.classList.add('is-open'));
    const closeBtn = dialog.querySelector('.modal-close');
    if (closeBtn) closeBtn.focus();
  }

  function closeModal(dialog) {
    if (!dialog || !dialog.open) return;
    if (reduceMotion.matches) {
      dialog.classList.remove('is-open');
      dialog.close();
      return;
    }
    dialog.classList.remove('is-open');
    let closed = false;
    const finish = () => {
      if (closed) return;
      closed = true;
      dialog.removeEventListener('transitionend', onEnd);
      if (dialog.open) dialog.close();
    };
    const onEnd = e => { if (e.target === dialog) finish(); };
    dialog.addEventListener('transitionend', onEnd);
    setTimeout(finish, 2500);
  }

  document.querySelectorAll('[data-open]').forEach(btn => {
    btn.addEventListener('click', () => {
      const dialog = document.getElementById(btn.dataset.open);
      if (!dialog) return;
      triggerMap.set(dialog, btn);
      if (dialog.id === 'zoom' && heroStage) {
        const activeImg = heroStage.querySelector('.window-slide.active');
        if (activeImg && zoomImg) {
          zoomImg.src = activeImg.src;
          zoomImg.alt = activeImg.alt;
        }
      }
      openModal(dialog);
    });
  });

  document.querySelectorAll('dialog.modal').forEach(dialog => {
    const closeForm = dialog.querySelector('form[method="dialog"]');
    if (closeForm) {
      closeForm.addEventListener('submit', e => {
        e.preventDefault();
        closeModal(dialog);
      });
    }
    dialog.addEventListener('cancel', e => {
      e.preventDefault();
      closeModal(dialog);
    });
    dialog.addEventListener('click', event => {
      if (event.target !== dialog) return;
      const rect = dialog.getBoundingClientRect();
      if (
        event.clientX < rect.left || event.clientX > rect.right ||
        event.clientY < rect.top || event.clientY > rect.bottom
      ) {
        closeModal(dialog);
      }
    });
    dialog.addEventListener('close', () => {
      dialog.classList.remove('is-open');
      const prev = triggerMap.get(dialog);
      if (prev && typeof prev.focus === 'function') prev.focus();
    });
  });

  /* 10. 静默同步 GitHub 最新 Release 链接（页面绝不显示版本号） */
  const releasePatterns = {
    'mac-arm64': /macos-arm64\.dmg$/i,
    'mac-x64': /macos-x86_64\.dmg$/i,
    'win-setup': /windows-x64-setup\.exe$/i,
    'win-portable': /windows-x64\.zip$/i,
    linux: /linux-x86_64\.tar\.gz$/i,
    extension: /extension-chromium.*\.zip$/i,
  };
  async function hydrateLatestRelease() {
    if (location.hostname === '127.0.0.1' || location.hostname === 'localhost') return;
    try {
      let release = null;
      try { release = JSON.parse(sessionStorage.getItem('fullfold-latest-release') || 'null'); } catch {}
      if (!release) {
        const res = await fetch('https://api.github.com/repos/Lzjin426/fullfold/releases/latest');
        if (!res.ok) return;
        release = await res.json();
        try { sessionStorage.setItem('fullfold-latest-release', JSON.stringify(release)); } catch {}
      }
      const assets = release.assets || [];
      for (const link of document.querySelectorAll('[data-download]')) {
        const pat = releasePatterns[link.dataset.download];
        const hit = pat && assets.find(a => pat.test(a.name));
        if (hit && hit.browser_download_url) link.href = hit.browser_download_url;
      }
    } catch {}
  }

  /* 初始化 */
  setReaderMode('clean');
  renderGalleryItem(0, 'all');
  renderBench('mac');
  renderFileTab('md');
  refreshHome = () => {
    syncDemoUi();
    postDemoLocale();
    renderGalleryItem(activeGalleryIdx);
    renderBench(activeBench);
  };
  hydrateLatestRelease();
})();
