const detail = document.querySelector('#detail');
const $ = selector => detail.querySelector(selector);
const text = $('#text'), marker = $('#marker'), scroll = $('.scroll');
const annotations = new Map();
let active, request, trigger;
const tr = (zh, en) => document.documentElement.lang === 'en' ? en : zh;

// Render the subset used by the curated articles. Never interpret article
// text as HTML or allow it to request resources outside the public showcase.
function inline(target, line) {
  for (const token of line.split(/(\*\*.+?\*\*|\x60[^\x60]+\x60)/)) {
    const n = token.startsWith('**') ? 2 : token.startsWith('\x60') ? 1 : 0;
    if (!n) target.append(token);
    else {
      const node = document.createElement(n === 2 ? 'strong' : 'code');
      node.textContent = token.slice(n, -n);
      target.append(node);
    }
  }
}

function renderBody(markdown) {
  const body = document.createDocumentFragment();
  let fence = '', block, table;
  for (const line of markdown.split('\n')) {
    if (fence) {
      if (line.startsWith(fence)) fence = '';
      else block.append(line + '\n');
      continue;
    }
    if (!line.trim()) { table = null; continue; }
    if (line.startsWith('|')) {
      if (/^\|[-:| ]+$/.test(line)) continue;
      if (!table) {
        table = document.createElement('table');
        body.append(table);
      }
      const row = table.insertRow();
      for (const cell of line.slice(1,-1).split('|')) inline(row.insertCell(), cell.trim());
      continue;
    }
    const picture = line.match(/^!\[([^\]]*)\]\((demo-assets\/showcase\/clips\/[\w/-]+\.webp)\)$/);
    if (picture) {
      const image = new Image();
      image.loading = 'lazy';
      image.alt = picture[1];
      image.src = '../demo/' + picture[2];
      body.append(image);
      continue;
    }
    if (/^(\x60{3}|\$\$)/.test(line)) {
      fence = line.startsWith('$') ? '$$' : '\x60\x60\x60';
      block = document.createElement('pre');
    } else {
      const kind = line.startsWith('## ') ? 'h2' : line.startsWith('### ') ? 'h3'
        : line.startsWith('> ') ? 'blockquote' : 'p';
      block = document.createElement(kind);
      inline(block, line.replace(/^(#{2,3}|>) /,'').replace(/^- /,'• '));
    }
    body.append(block);
  }
  text.replaceChildren(body);
  paint();
}

// Store character ranges in the reading's textContent. Split each touched
// text node separately so crossing headings, links or paragraphs is safe.
function paint() {
  for (const mark of text.querySelectorAll('mark')) mark.replaceWith(...mark.childNodes);
  text.normalize();
  const walker = document.createTreeWalker(text, NodeFilter.SHOW_TEXT);
  const nodes = [];
  while (walker.nextNode()) nodes.push(walker.currentNode);
  let offset = 0;
  for (const node of nodes) {
    const end = offset + node.length;
    for (const [index, [a,b]] of active.entries()) {
      if (a >= end || b <= offset) continue;
      const range = new Range();
      range.setStart(node, Math.max(0, a - offset));
      range.setEnd(node, Math.min(end, b) - offset);
      const mark = document.createElement('mark');
      mark.dataset.index = index;
      range.surroundContents(mark);
    }
    offset = end;
  }
}

function hideMarker() {
  marker.hidden = true;
  marker.onclick = null;
}

function offer(box, start, end) {
  const overlaps = ([a,b]) => a < end && b > start;
  const remove = active.some(overlaps);
  marker.textContent = remove ? tr('取消高亮','Remove highlight') : tr('添加高亮','Highlight');
  marker.hidden = false;
  const x = box.left + (box.width - marker.offsetWidth) / 2;
  const above = box.top - marker.offsetHeight - 8;
  marker.style.left = Math.max(8, Math.min(x, innerWidth - marker.offsetWidth - 8)) + 'px';
  marker.style.top = (above >= 4 ? above : Math.min(innerHeight - marker.offsetHeight - 4, box.bottom + 8)) + 'px';
  marker.onclick = () => {
    if (remove) {
      for (let i = active.length - 1; i >= 0; i--) {
        if (overlaps(active[i])) active.splice(i,1);
      }
    } else {
      active.push([start,end]);
      // Apply marks from right to left within each text node.
      active.sort((a,b) => b[0] - a[0]);
    }
    hideMarker();
    getSelection().removeAllRanges();
    paint();
    scroll.focus({preventScroll:true});
  };
}

function selected() {
  const selection = getSelection();
  if (!selection.rangeCount || !selection.toString().trim()) return;
  const range = selection.getRangeAt(0);
  if (!text.contains(range.commonAncestorContainer)) return;
  const prefix = new Range();
  prefix.selectNodeContents(text);
  prefix.setEnd(range.startContainer, range.startOffset);
  const start = prefix.toString().length;
  const box = range.getClientRects()[0];
  if (box) offer(box, start, start + range.toString().length);
}

marker.onpointerdown = e => e.preventDefault();
detail.onpointerdown = e => { if (e.target !== marker) hideMarker(); };
text.onpointerup = e => {
  if (getSelection().isCollapsed && e.target.matches('mark')) {
    offer(e.target.getBoundingClientRect(), ...active[e.target.dataset.index]);
  } else selected();
};
text.oncontextmenu = e => {
  if (!getSelection().isCollapsed || e.target.matches('mark')) {
    e.preventDefault();
    text.onpointerup(e);
  }
};
text.addEventListener('touchend', () => requestAnimationFrame(selected));
scroll.onscroll = hideMarker;
window.addEventListener('resize', hideMarker);
detail.onkeydown = e => {
  if (e.key === 'Escape' && (!marker.hidden || e.repeat)) {
    e.preventDefault();
    hideMarker();
    getSelection().removeAllRanges();
  }
  if (e.key === 'Tab') {
    const controls = [$('#back'), scroll, ...text.querySelectorAll('button')];
    if (!marker.hidden) controls.push(marker);
    const index = controls.indexOf(document.activeElement);
    e.preventDefault();
    controls[(index + (e.shiftKey ? -1 : 1) + controls.length) % controls.length].focus();
  }
};
detail.oncancel = e => { e.preventDefault(); closeDetail(); };
$('#back').onclick = closeDetail;

export function closeDetail() {
  if (!detail.open) return;
  request?.abort();
  hideMarker();
  getSelection().removeAllRanges();
  detail.close();
  trigger.focus({preventScroll:true});
}

export async function showDetail(button, card, language, tags) {
  trigger = button;
  trigger.focus({preventScroll:true});
  const photo = $('#photo');
  photo.replaceChildren();
  text.replaceChildren();
  photo.hidden = !card.asset;
  $('#title').textContent = card.title[language];
  const info = card.asset ? card.width + ' × ' + card.height : card.minutes + tr(' 分钟',' min');
  $('#meta').textContent = [card.author[language],info,...tags].join('  ·  ');
  $('#hint').textContent = card.asset ? '' : tr('划选文字添加高亮，点击高亮可取消','Select to highlight. Tap a highlight to remove it.');
  detail.showModal();
  scroll.scrollTop = 0;
  if (card.asset) {
    const image = new Image();
    image.alt = card.title[language];
    image.src = '../demo/' + card.asset;
    photo.append(image);
    return;
  }
  const key = card.id + ':' + language;
  if (!annotations.has(key)) annotations.set(key, []);
  active = annotations.get(key);
  request = new AbortController();
  const { signal } = request;
  text.textContent = tr('正在加载正文…','Loading…');
  try {
    const response = await fetch('reading/' + card.id + '.json', { signal });
    if (!response.ok) throw new Error(response.status);
    const body = await response.json();
    if (!signal.aborted) renderBody(body[language]);
  } catch {
    if (signal.aborted) return;
    const retry = document.createElement('button');
    retry.textContent = tr('正文加载失败，点击重试','Could not load the article. Retry');
    retry.onclick = () => showDetail(button, card, language, tags);
    text.replaceChildren(retry);
  }
}
