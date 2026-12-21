import { showDetail, closeDetail } from './reader.js';

const $ = selector => document.querySelector(selector);
const nav = [...document.querySelectorAll('[data-kind]')];
const grid = $('#grid'), search = $('#search'), popup = $('#popup');
const embedded = parent !== window && params.has('embed');
const tell = (type, fields = {}) => {
  if (embedded) parent.postMessage({ type, ...fields }, location.origin);
};
let language = Number(root.lang === 'en');
const tr = (zh, en) => language ? en : zh;
const scene = params.get('scene');
let kind = ['article','clips'].includes(scene) ? 'article' : scene === 'gallery' ? 'image' : 'all';
let color = -1, tag = '', catalog;
const tagName = key => language ? catalog.tags[key] : key;
const category = card => card.asset ? 'image' : 'article';
const space = () => kind === 'article' ? 'clips' : 'gallery';

const visible = new IntersectionObserver(entries => {
  for (const {target, isIntersecting} of entries) {
    if (!isIntersecting || !target.isConnected) continue;
    const image = new Image();
    image.alt = '';
    image.src = target.dataset.src;
    target.append(image);
    visible.unobserve(target);
  }
}, {root: $('main')});

// Set every width first, then measure captions together. Keep tab order in
// reading order by placing the next card at the top of the shortest column.
function layout() {
  const style = getComputedStyle(grid);
  const gap = parseFloat(style.getPropertyValue('--gap'));
  const width = grid.clientWidth;
  const columns = Math.min(10, Math.max(1, Math.floor((width + gap) / parseFloat(style.getPropertyValue('--column')))));
  const slot = (width + gap) / columns;
  const heights = Array(columns).fill(0);
  for (const tile of grid.children) tile.style.width = slot - gap + 'px';
  const sizes = Array.from(grid.children, tile => tile.offsetHeight);
  Array.from(grid.children).forEach((tile, i) => {
    const column = heights.indexOf(Math.min(...heights));
    tile.style.left = column * slot + 'px';
    tile.style.top = heights[column] + 'px';
    heights[column] += sizes[i] + gap;
  });
  grid.style.height = Math.max(...heights) + 'px';
}
new ResizeObserver(layout).observe(grid);

function menu(trigger, label, options, point) {
  trigger.focus({preventScroll:true});
  popup.replaceChildren();
  popup.setAttribute('aria-label', label);
  for (const [name, run, selected] of options) {
    const button = document.createElement('button');
    button.textContent = name;
    if (selected !== undefined) button.setAttribute('aria-pressed', selected);
    button.onclick = () => { popup.close(); run(); };
    popup.append(button);
  }
  popup.showModal();
  const box = trigger.getBoundingClientRect();
  const x = point?.clientX ?? box.left;
  const y = point?.clientY ?? box.bottom + 4;
  popup.style.left = Math.max(8, Math.min(x, innerWidth - popup.offsetWidth - 8)) + 'px';
  popup.style.top = Math.max(8, Math.min(y, innerHeight - popup.offsetHeight - 8)) + 'px';
}

popup.onclick = e => { if (e.target === popup) popup.close(); };
popup.onkeydown = e => {
  if (!['ArrowDown','ArrowUp','Tab'].includes(e.key)) return;
  e.preventDefault();
  const buttons = [...popup.children];
  const step = e.key === 'ArrowUp' || e.shiftKey ? -1 : 1;
  buttons[(buttons.indexOf(e.target) + step + buttons.length) % buttons.length].focus();
};
window.addEventListener('resize', () => popup.close());

function tagOption(key) {
  return ['# ' + tagName(key), () => {
    tag = tag === key ? '' : key;
    render();
  }, tag === key];
}

$('#tags').onclick = () => {
  if (!catalog) return;
  const counts = new Map();
  for (const card of catalog.cards) {
    if (kind !== 'all' && kind !== category(card)) continue;
    for (const key of card.tags) counts.set(key, (counts.get(key) || 0) + 1);
  }
  const top = [...counts.keys()].sort((a,b) => counts.get(b) - counts.get(a)).slice(0, 9);
  if (tag && !top.includes(tag)) top.unshift(tag);
  menu($('#tags'), tr('预设标签','Tags'), top.map(tagOption));
};

function tileFor(card) {
  const tile = document.createElement('button');
  tile.className = card.asset ? 'tile image' : 'tile clip';
  const cover = document.createElement('span');
  cover.className = 'cover';
  cover.dataset.src = 'thumbs/' + card.id + '.webp';
  if (card.asset) cover.style.aspectRatio = card.width + '/' + card.height;
  const title = document.createElement('span');
  title.textContent = card.title[language];
  tile.append(cover, title);
  if (!card.asset) {
    const meta = document.createElement('small');
    meta.textContent = card.author[language] + ' · ' + card.minutes + tr(' 分钟',' min');
    tile.append(meta);
  }
  tile.onclick = () => showDetail(tile, card, language, card.tags.map(tagName));
  tile.oncontextmenu = e => {
    e.preventDefault();
    menu(tile, title.textContent, [
      [card.asset ? tr('查看大图','View image') : tr('纯净阅读','Read clip'), tile.onclick],
      ...card.tags.map(tagOption),
    ], e);
  };
  visible.observe(cover);
  return tile;
}

function render() {
  const query = search.value.trim().toLowerCase();
  const results = catalog.cards.filter(card => {
    if (kind !== 'all' && category(card) !== kind) return false;
    if (tag && !card.tags.includes(tag)) return false;
    if (color >= 0 && !card.colors.includes(color)) return false;
    return !query || [...card.title,...card.author,...card.tags,...card.tags.map(k => catalog.tags[k])]
      .some(value => value.toLowerCase().includes(query));
  });
  for (const button of nav) button.setAttribute('aria-pressed', button.dataset.kind === kind);
  $('#tags').setAttribute('aria-pressed', Boolean(tag));
  Array.from($('#colors').children).forEach((dot,i) => dot.setAttribute('aria-pressed', i === color));
  $('.summary h1').textContent = tag ? '# ' + tagName(tag) : $('nav [aria-pressed=true] span').textContent;
  $('#count').textContent = results.length + tr(' 项', results.length === 1 ? ' item' : ' items');
  $('#empty').hidden = !!results.length;
  $('#reset').hidden = !tag && color < 0 && !query;
  visible.disconnect();
  grid.replaceChildren(...results.map(tileFor));
  $('main').scrollTop = 0;
  layout();
}

function switchKind(next) {
  closeDetail();
  popup.close();
  tag = '';
  kind = next;
  render();
  tell('landing:space-change', {space:space()});
}

function themeLabel() {
  $('#theme').title = root.classList.contains('dark') ? tr('切换浅色','Light mode') : tr('切换深色','Dark mode');
  $('#theme').setAttribute('aria-label', $('#theme').title);
}

function translate() {
  site.translate(language);
  document.title = 'Fullfold · ' + tr('在线体验','Try in browser');
  themeLabel();
  search.placeholder = tr('搜索标题、标签或作者','Search titles, tags or authors');
  search.setAttribute('aria-label', search.placeholder);
  $('#colors').setAttribute('aria-label', tr('色系筛选','Filter by color'));
  $('#colors').replaceChildren(...catalog.colors.map(([hex,zh,en],i) => {
    const dot = document.createElement('button');
    dot.style.setProperty('--tone', hex);
    dot.title = tr(zh + '色', en);
    dot.setAttribute('aria-label', dot.title);
    dot.onclick = () => { color = color === i ? -1 : i; render(); };
    return dot;
  }));
  render();
}

function init(data) {
  catalog = data;
  // The source groups images before articles. Mix them in All without
  // changing the relative order inside either collection.
  const images = data.cards.filter(card => card.asset);
  const clips = data.cards.filter(card => !card.asset);
  clips.forEach((clip, i) => images.splice(3 + i * 5, 0, clip));
  catalog.cards = images;
  for (const button of nav) {
    const key = button.dataset.kind;
    button.querySelector('small').textContent = catalog.cards.filter(card => key === 'all' || category(card) === key).length;
    button.onclick = () => switchKind(key);
  }
  search.oninput = render;
  if (embedded) $('.actions a').onclick = event => {
    event.preventDefault();
    tell('try:download');
  };
  $('#reset').onclick = () => {
    tag = search.value = '';
    color = -1;
    render();
    search.focus();
  };
  $('#lang').onclick = () => {
    language = 1 - language;
    site.language(language);
    translate();
    tell('try:language', {en:Boolean(language)});
  };
  $('#theme').onclick = () => {
    site.toggleTheme();
    themeLabel();
    tell('try:theme', {dark:root.classList.contains('dark')});
  };
  document.addEventListener('keydown', e => {
    if (e.isComposing || e.key !== 'Escape' || e.repeat || $('dialog[open]')) return;
    if (document.activeElement === search && search.value) return;
    tell('landing:escape');
  });
  window.addEventListener('message', event => {
    if (!embedded || event.origin !== location.origin || event.source !== parent) return;
    const message = event.data;
    if (message?.type === 'landing:space') switchKind(message.clips ? 'article' : 'image');
    if (message?.type === 'fullfold:set-theme') {
      root.classList.toggle('dark', message.dark);
      $('#theme').setAttribute('aria-pressed', message.dark);
      themeLabel();
    }
    if (message?.type === 'fullfold:set-locale' && language !== Number(message.locale === 'en')) {
      popup.close();
      closeDetail();
      language = Number(message.locale === 'en');
      translate();
    }
  });
  site.prepare();
  translate();
  tell('fullfold-demo-ready', {space:space()});
}

fetch('catalog.json').then(response => {
  if (!response.ok) throw new Error(response.status);
  return response.json();
}).then(init).catch(() => {
  $('#error').hidden = false;
  tell('fullfold-demo-error');
});
