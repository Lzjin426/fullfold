// Apply the visitor's preferences before the first paint.
const site = (() => {
  const root = document.documentElement;
  const byId = id => document.getElementById(id);
  function save(key, value) {
    try { localStorage.setItem(key, value); } catch {}
  }
  try {
    if (localStorage.getItem('fullfold-theme') === 'dark') root.classList.add('dark');
    if (localStorage.getItem('fullfold-language') === 'en') {
      root.lang = 'en';
      root.classList.add('translating');
      window.addEventListener('DOMContentLoaded', () => root.classList.remove('translating'));
    }
  } catch {}

  function toggleTheme() {
    const dark = root.classList.toggle('dark');
    save('fullfold-theme', dark ? 'dark' : 'light');
    byId('theme').setAttribute('aria-pressed', String(dark));
  }

  function prepare() {
    byId('theme').setAttribute('aria-pressed', String(root.classList.contains('dark')));
    document.querySelectorAll('[data-en]').forEach(el => el.dataset.cn = el.innerHTML);
  }

  function translate(en) {
    root.lang = en ? 'en' : 'zh-CN';
    document.querySelectorAll('[data-en]').forEach(el => {
      el.innerHTML = en ? el.dataset.en : el.dataset.cn;
    });
    byId('lang').textContent = en ? '中文' : 'EN';
    byId('lang').setAttribute('aria-label', en ? '简体中文' : 'English');
    root.classList.remove('translating');
  }

  function closeMenu() {
    byId('menu').setAttribute('aria-expanded', 'false');
    byId('nav').classList.remove('open');
  }

  function navigation() {
    const button = byId('menu');
    const nav = byId('nav');
    button.onclick = () => {
      const open = nav.classList.toggle('open');
      button.setAttribute('aria-expanded', String(open));
      if (open) nav.querySelector('a').focus();
    };
    document.addEventListener('click', event => {
      if (!button.contains(event.target)) closeMenu();
    });
    document.addEventListener('keydown', event => {
      if (event.key === 'Escape' && nav.classList.contains('open')) {
        closeMenu();
        button.focus();
      }
    });
    matchMedia('(max-width: 1080px)').addEventListener('change', closeMenu);
  }

  function language(en) {
    save('fullfold-language', en ? 'en' : 'zh-CN');
  }

  function documentPage() {
    navigation();
    prepare();
    translate(root.lang === 'en');
    byId('theme').onclick = toggleTheme;
    byId('lang').onclick = () => {
      const en = root.lang !== 'en';
      language(en);
      translate(en);
    };
  }
  return { navigation, prepare, translate, language, toggleTheme, documentPage };
})();
