/**
 * 微信整页快照净化（在 `snapshot.ts` 克隆完成后调用）。
 *
 * 微信正文靠脚本解除 `visibility:hidden / opacity:0`，而去掉 `<script>` 的离线快照
 * 不会自己显形；这里只解除正文容器自身的隐藏（绝不递归子孙，避免把本来隐藏的
 * 浮层/控件一起炸出来），并剔除底部推广、推荐阅读、留言、赞赏、PC 扫码浮层与
 * 二维码侧栏，只保留 `#img-content` / `#js_article` 的原排版。
 */

/** 与正文无关、离线打开时只会添乱或发请求的区块。 */
const WECHAT_NOISE_SELECTORS = [
  '#js_pc_qr_code',
  '.qr_code_pc_outer',
  '.qr_code_pc',
  '#js_bottom_ad_area',
  '#js_cmt_container',
  '#js_comment_container',
  '#content_bottom_area',
  '#js_toobar3',
  '.rich_media_tool',
  '.more_read_box',
  '.reward_area',
  '.reward_qrcode_area',
  '.wx_follow_context',
  '#js_tags',
  '#js_article_comment',
  '.discuss_container',
  '.js_ad_link',
  '.rich_media_area_extra',
  '.page_share',
  '.share_notice',
  '#js_article_bottom_bar',
  '#js_article_bottom_area',
  '.weui-desktop-qrcheck',
];

/**
 * 微信评论/表情面板的雪碧图（`.we-emoji__Smile` 等，128×128 PNG）是隐藏 UI 装饰，
 * 不属于文章配图：它们只出现在页面样式表的 `background-image` 里，若照单全收
 * 会白占上百张下载名额。
 */
const WECHAT_UI_ASSET_RE =
  /\/t\/wx_fed\/we-emoji\/|\/we-emoji\/|\/assets\/expression\/expression_\d+/i;

/** 判断一个图片地址是否是微信页面 UI 装饰资源（表情面板、图标雪碧图）。 */
export function isWechatUiAsset(url: string): boolean {
  return WECHAT_UI_ASSET_RE.test(url);
}

/** 脚本靠这些声明隐藏正文；只认「值恰好是 0 / hidden / none」的声明。 */
function isHiddenDeclaration(declaration: string): boolean {
  const index = declaration.indexOf(':');
  if (index < 0) return false;
  const name = declaration.slice(0, index).trim().toLowerCase();
  const value = declaration
    .slice(index + 1)
    .replace(/!important/i, '')
    .trim()
    .toLowerCase();
  if (name === 'visibility') return value === 'hidden';
  if (name === 'display') return value === 'none';
  // `opacity: 0` 才算隐藏；`0.5` / `0.05` 必须原样保留。
  if (name === 'opacity') return value !== '' && Number(value) === 0;
  return false;
}

/** 按分号边界精确去掉隐藏声明，其余声明（含 opacity:0.5）原样保留。 */
export function stripWechatHiddenStyle(style: string): string {
  const kept: string[] = [];
  for (const raw of style.split(';')) {
    const declaration = raw.trim();
    if (!declaration || isHiddenDeclaration(declaration)) continue;
    kept.push(declaration);
  }
  return kept.join('; ');
}

/** 只解除容器自身：正文内部本来隐藏的浮层/控件保持原样。 */
export function unhideWechatContainer(element: Element): void {
  if (element.hasAttribute('hidden')) element.removeAttribute('hidden');
  const style = element.getAttribute('style');
  if (!style) return;
  const cleaned = stripWechatHiddenStyle(style);
  if (cleaned) element.setAttribute('style', cleaned);
  else element.removeAttribute('style');
}

/** 就地净化微信快照克隆；对非微信文档调用无副作用。 */
export function sanitizeWechatSnapshot(clone: Document): void {
  for (const selector of ['#js_content', '#img-content', '#js_article']) {
    for (const element of Array.from(clone.querySelectorAll(selector))) {
      unhideWechatContainer(element);
    }
  }

  for (const selector of WECHAT_NOISE_SELECTORS) {
    for (const el of Array.from(clone.querySelectorAll(selector))) el.remove();
  }

  // 懒加载壳的尺寸标记对离线展示没有意义，只在微信快照里清掉，不侵扰普通网站。
  for (const img of Array.from(
    clone.querySelectorAll('#js_content img, #img_list img, .img_swiper_area img'),
  )) {
    for (const attr of ['data-ratio', 'data-w', 'data-h']) img.removeAttribute(attr);
  }

  // 原页面样式表可能仍带隐藏规则，追加一条最高优先级的覆盖保证正文可见。
  const head = clone.head ?? clone.querySelector('head');
  if (head) {
    const style = clone.createElement('style');
    style.setAttribute('data-fullfold-wechat', '1');
    style.textContent =
      '#js_content,#img-content{visibility:visible!important;opacity:1!important;height:auto!important;overflow:visible!important;display:block!important}';
    head.appendChild(style);
  }
}
