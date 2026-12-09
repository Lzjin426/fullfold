/**
 * 微信整页快照净化（在 `snapshot.ts` 克隆完成后调用）。
 *
 * 微信正文靠脚本解除 `visibility:hidden / opacity:0`，而去掉 `<script>` 的离线快照
 * 不会自己显形；这里强制恢复可见，并剔除底部推广、推荐阅读、留言、赞赏、
 * PC 扫码浮层与二维码侧栏，只保留 `#img-content` / `#js_article` 的原排版。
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
  '.qr_code_pc_outer',
  '.weui-desktop-qrcheck',
];

function unhide(root: Element): void {
  const nodes = [root, ...Array.from(root.querySelectorAll('*'))];
  for (const el of nodes) {
    if (el.hasAttribute('hidden')) el.removeAttribute('hidden');
    const style = el.getAttribute('style');
    if (!style) continue;
    const cleaned = style
      .replace(/visibility\s*:\s*hidden\s*;?/gi, '')
      .replace(/opacity\s*:\s*0(?:\.0+)?\s*;?/gi, '')
      .trim();
    if (cleaned) el.setAttribute('style', cleaned);
    else el.removeAttribute('style');
  }
}

/** 就地净化微信快照克隆；对非微信文档调用无副作用。 */
export function sanitizeWechatSnapshot(clone: Document): void {
  const content = clone.querySelector('#js_content');
  if (content) unhide(content);
  const article = clone.querySelector('#img-content, #js_article');
  if (article) unhide(article);

  for (const selector of WECHAT_NOISE_SELECTORS) {
    for (const el of Array.from(clone.querySelectorAll(selector))) el.remove();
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
