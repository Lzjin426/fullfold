import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  chooseOriginalImageUrl,
  isXiaohongshuImageHost,
  largestFromSrcset,
  parseSrcset,
  resolveOriginalImageUrl,
  upgradeWeiboImageUrl,
  upgradeXImageUrl,
  upgradeXiaohongshuImageUrl,
} from '../src/lib/imageResolve';
import {
  CAPTURE_MIN_INTERVAL_MS,
  CAPTURE_RETRY_DELAYS_MS,
  captureWaitMs,
  captureWithThrottle,
  isCaptureRateLimitError,
  nextCaptureRetryDelay,
} from '../src/lib/captureThrottle';
import {
  allGalleryVisibleSelected,
  filterGalleryImages,
  GALLERY_HD_MIN_EDGE,
  invertGallerySelection,
  selectAllGalleryVisible,
  selectedGalleryImages,
  toggleGallerySelection,
} from '../src/lib/gallery';
import {
  dockHot,
  dockVisible,
  initialDragState,
  reduceDragState,
} from '../src/lib/dragState';
import {
  computeCropRect,
  normalizeRect,
  nudgeRect,
  outputScaleFor,
  pickSmartSnapRect,
  placeFullPageSegment,
  planFullPageCapture,
  resizeRectByHandle,
} from '../src/lib/screenshotGeometry';
import type { CollectedPageImage } from '../src/lib/collect';

describe('原图 URL 解析', () => {
  it('srcset 取最大宽度候选，缺失宽度时退回密度描述符', () => {
    expect(
      largestFromSrcset(
        'a-400.jpg 400w, a-1600.jpg 1600w, a-800.jpg 800w',
        'https://example.com/post',
      ),
    ).toEqual({ url: 'https://example.com/a-1600.jpg', score: 1600, unit: 'w' });
    expect(largestFromSrcset('a.jpg, b.jpg 2x, c.jpg 1x', 'https://example.com/')).toEqual({
      url: 'https://example.com/b.jpg',
      score: 2,
      unit: 'x',
    });
    expect(largestFromSrcset('', 'https://example.com/')).toBeNull();
  });

  it('srcset 解析保留含逗号的 Cloudinary URL，不因逗号切碎候选', () => {
    const srcset =
      'https://res.cloudinary.com/demo/image/upload/c_fill,f_auto,q_auto,w_800/sample.jpg 800w, ' +
      'https://res.cloudinary.com/demo/image/upload/c_fill,f_auto,q_auto,w_1600/sample.jpg 1600w';
    expect(parseSrcset(srcset).map((candidate) => candidate.url)).toEqual([
      'https://res.cloudinary.com/demo/image/upload/c_fill,f_auto,q_auto,w_800/sample.jpg',
      'https://res.cloudinary.com/demo/image/upload/c_fill,f_auto,q_auto,w_1600/sample.jpg',
    ]);
    expect(largestFromSrcset(srcset)).toEqual({
      url: 'https://res.cloudinary.com/demo/image/upload/c_fill,f_auto,q_auto,w_1600/sample.jpg',
      score: 1600,
      unit: 'w',
    });
    // 无描述符时 URL 末尾逗号作为分隔符；URL 内逗号仍保留。
    expect(
      parseSrcset('https://cdn.example.com/a,b.jpg, https://cdn.example.com/c.jpg 2x').map(
        (candidate) => candidate.url,
      ),
    ).toEqual(['https://cdn.example.com/a,b.jpg', 'https://cdn.example.com/c.jpg']);
  });

  it('picture > source[srcset] 与 img[srcset] 共同参与，优先最高清候选', () => {
    const chosen = chooseOriginalImageUrl({
      baseUrl: 'https://blog.example.com/post',
      currentSrc: 'https://blog.example.com/small.jpg',
      src: '/small.jpg',
      srcset: 'mid.jpg 800w, big.jpg 1600w',
      pictureSrcsets: ['huge.jpg 2400w'],
      lazySources: ['lazy.jpg'],
    });
    expect(chosen).toBe('https://blog.example.com/huge.jpg');
  });

  it('没有 srcset 时依次回退 preferred / 懒加载属性 / currentSrc', () => {
    expect(
      chooseOriginalImageUrl({
        baseUrl: 'https://example.com/a',
        currentSrc: 'https://example.com/small.jpg',
        lazySources: ['https://example.com/real.jpg'],
        preferred: 'https://example.com/original.jpg',
      }),
    ).toBe('https://example.com/original.jpg');
    expect(
      chooseOriginalImageUrl({
        baseUrl: 'https://example.com/a',
        currentSrc: 'https://example.com/small.jpg',
        lazySources: ['//cdn.example.com/real.jpg'],
      }),
    ).toBe('https://cdn.example.com/real.jpg');
    expect(
      chooseOriginalImageUrl({
        baseUrl: 'https://example.com/a',
        currentSrc: 'https://example.com/current.jpg',
      }),
    ).toBe('https://example.com/current.jpg');
  });

  it('各站点原图规则：X orig、微博 orj、小红书去水印、微信保留签名、B 站去后缀、Unsplash 去裁切', () => {
    expect(isXiaohongshuImageHost('sns-webpic-qc.xhscdn.com')).toBe(true);
    expect(isXiaohongshuImageHost('ci.xiaohongshu.com')).toBe(true);
    expect(isXiaohongshuImageHost('evil-xhscdn.com')).toBe(false);
    expect(upgradeXImageUrl('https://pbs.twimg.com/media/Abc?format=jpg&name=small')).toBe(
      'https://pbs.twimg.com/media/Abc?format=jpg&name=orig',
    );
    expect(upgradeWeiboImageUrl('https://wx2.sinaimg.cn/mw690/abc.jpg')).toBe(
      'https://wx2.sinaimg.cn/orj/abc.jpg',
    );
    expect(upgradeXiaohongshuImageUrl('https://sns-webpic-qc.xhscdn.com/a.jpg?imageView2/2/w/800')).toBe(
      'https://sns-webpic-qc.xhscdn.com/a.jpg',
    );
    expect(
      resolveOriginalImageUrl(
        'https://mmbiz.qpic.cn/mmbiz_jpg/a/640?wx_fmt=jpeg&tp=webp',
        'https://mp.weixin.qq.com/s/x',
      ),
    ).toBe('https://mmbiz.qpic.cn/mmbiz_jpg/a/640?wx_fmt=jpeg');
    expect(
      resolveOriginalImageUrl('https://i0.hdslb.com/bfs/a.jpg@100w_100h.webp', 'https://www.bilibili.com/video/1'),
    ).toBe('https://i0.hdslb.com/bfs/a.jpg');
    expect(
      resolveOriginalImageUrl(
        'https://images.unsplash.com/photo-1?ixid=x&w=800&crop=faces&q=50',
        'https://unsplash.com/photos/1',
      ),
    ).toBe('https://images.unsplash.com/photo-1?ixid=x&q=95');
  });

  it('小红书去水印规则严格限定在 xhscdn.com / xiaohongshu.com，不误伤其它域名', () => {
    const ordinary = 'https://cdn.example.com/photo.jpg?imageView2/2/w/800&watermark=1';
    expect(upgradeXiaohongshuImageUrl(ordinary)).toBe(ordinary);
    expect(upgradeXiaohongshuImageUrl('//cdn.example.com/a.jpg?wm=1')).toBe('//cdn.example.com/a.jpg?wm=1');
    const lookalike = 'https://notxiaohongshu.com/a.jpg?imageView2=1';
    expect(upgradeXiaohongshuImageUrl(lookalike)).toBe(lookalike);
    expect(resolveOriginalImageUrl(ordinary, 'https://example.com/post')).toBe(ordinary);
    expect(
      upgradeXiaohongshuImageUrl('https://sns-webpic-qc.xhscdn.com/a.jpg?imageView2/2/w/800&watermark=1'),
    ).toBe('https://sns-webpic-qc.xhscdn.com/a.jpg');
    expect(
      upgradeXiaohongshuImageUrl('https://ci.xiaohongshu.com/a.jpg?wm=1'),
    ).toBe('https://ci.xiaohongshu.com/a.jpg');
  });

  it('过滤 data/blob 等不可保存协议并去掉锚点', () => {
    expect(resolveOriginalImageUrl('data:image/png;base64,AA==', 'https://example.com')).toBe('');
    expect(resolveOriginalImageUrl('blob:https://example.com/1', 'https://example.com')).toBe('');
    expect(resolveOriginalImageUrl('/a.jpg#frag', 'https://example.com/post')).toBe(
      'https://example.com/a.jpg',
    );
  });
});

describe('挑图画廊过滤与多选', () => {
  const img = (
    url: string,
    width: number,
    height: number,
    alt = '',
  ): CollectedPageImage => ({ url, alt, caption: '', width, height });

  it('自动过滤 1×1 追踪像素、极小图标与重复 URL，保留信息更完整的一条', () => {
    const list: CollectedPageImage[] = [
      img('https://example.com/a.jpg#top', 800, 600, 'first'),
      img('https://example.com/a.jpg#bottom', 1600, 1200, ''),
      img('https://example.com/pixel.gif', 1, 1),
      img('https://example.com/icon.png', 16, 16),
      img('https://example.com/photo.jpg', 1200, 900, 'photo'),
    ];
    const all = filterGalleryImages(list, 0);
    expect(all.map((i) => i.url)).toEqual([
      'https://example.com/a.jpg',
      'https://example.com/photo.jpg',
    ]);
    expect(all[0]).toMatchObject({ width: 1600, height: 1200, alt: 'first' });
    expect(filterGalleryImages(list, GALLERY_HD_MIN_EDGE)).toHaveLength(2);
  });

  it('仅高清图模式要求已知尺寸且最长边 ≥ 阈值；全部图片模式保留未知尺寸', () => {
    const list = [
      img('https://example.com/hd.jpg', 400, 300),
      img('https://example.com/short.jpg', 399, 300),
      img('https://example.com/unknown.jpg', 0, 0),
      img('https://example.com/portrait.jpg', 900, 1600),
    ];
    expect(filterGalleryImages(list, 400).map((i) => i.url)).toEqual([
      'https://example.com/hd.jpg',
      'https://example.com/portrait.jpg',
    ]);
    expect(filterGalleryImages(list, 0)).toHaveLength(4);
  });

  it('支持逐张多选、全选与反选，且只保存勾选项', () => {
    const images = [
      img('https://example.com/1.jpg', 800, 600),
      img('https://example.com/2.jpg', 800, 600),
      img('https://example.com/3.jpg', 800, 600),
    ];
    let selected = new Set<string>();
    selected = toggleGallerySelection(selected, images[0]!.url);
    selected = toggleGallerySelection(selected, images[1]!.url);
    expect(selectedGalleryImages(images, selected).map((i) => i.url)).toEqual([
      images[0]!.url,
      images[1]!.url,
    ]);
    selected = toggleGallerySelection(selected, images[0]!.url);
    expect(selected.has(images[0]!.url)).toBe(false);
    selected = selectAllGalleryVisible(images);
    expect(allGalleryVisibleSelected(selected, images)).toBe(true);
    selected = invertGallerySelection(selected, images);
    expect(selected.size).toBe(0);
    selected = invertGallerySelection(new Set([images[0]!.url]), images);
    expect([...selected].sort()).toEqual([images[1]!.url, images[2]!.url].sort());
  });

  it('数量上限保护', () => {
    const many = Array.from({ length: 10 }, (_, i) => img(`https://example.com/${i}.jpg`, 800, 600));
    expect(filterGalleryImages(many, 0, 4)).toHaveLength(4);
  });
});

describe('拖拽存原图状态机', () => {
  it('普通拖拽与取消时保持零浮层', () => {
    let state = initialDragState();
    state = reduceDragState(state, { type: 'dragstart-other' });
    expect(state.phase).toBe('idle');
    expect(dockVisible(state)).toBe(false);
    state = reduceDragState(state, { type: 'dock-enter' });
    expect(state.phase).toBe('idle');
    state = reduceDragState(state, { type: 'drop' });
    expect(state.phase).toBe('idle');
  });

  it('图片拖拽浮现胶囊 → 拖入高亮 → 拖出恢复 → 松手/取消归零', () => {
    let state = reduceDragState(initialDragState(), { type: 'dragstart-image' }, 'https://example.com/a.jpg');
    expect(state).toEqual({ phase: 'armed', url: 'https://example.com/a.jpg' });
    expect(dockVisible(state)).toBe(true);
    expect(dockHot(state)).toBe(false);
    state = reduceDragState(state, { type: 'dock-enter' });
    expect(state.phase).toBe('over');
    expect(dockHot(state)).toBe(true);
    state = reduceDragState(state, { type: 'dock-leave' });
    expect(state.phase).toBe('armed');
    state = reduceDragState(state, { type: 'drop' });
    expect(state).toEqual({ phase: 'idle', url: '' });
    state = reduceDragState(
      reduceDragState(initialDragState(), { type: 'dragstart-image' }, 'https://example.com/b.jpg'),
      { type: 'dragend' },
    );
    expect(dockVisible(state)).toBe(false);
    expect(dockVisible(reduceDragState(initialDragState(), { type: 'dragstart-image' }, 'x'))).toBe(
      true,
    );
  });

  it('新的图片拖拽会重置 URL，空 URL 不接受拖拽', () => {
    const s1 = reduceDragState(initialDragState(), { type: 'dragstart-image' }, 'https://a/1.jpg');
    const s2 = reduceDragState(s1, { type: 'dragstart-image' }, 'https://a/2.jpg');
    expect(s2.url).toBe('https://a/2.jpg');
    expect(reduceDragState(s1, { type: 'dragstart-image' }, '').phase).toBe('idle');
    expect(reduceDragState(s1, { type: 'cancel' }).phase).toBe('idle');
  });
});

describe('截图裁剪与整页拼接几何', () => {
  const bounds = { x: 0, y: 0, width: 1200, height: 800 };

  it('归一化与边界裁切', () => {
    expect(normalizeRect(300, 200, 100, 50)).toEqual({ x: 100, y: 50, width: 200, height: 150 });
    expect(normalizeRect(-10, -20, 1500, 900, bounds)).toEqual({
      x: 0,
      y: 0,
      width: 1200,
      height: 800,
    });
  });

  it('四角拖拽微调保持最小尺寸并限制在视口内', () => {
    const base = { x: 100, y: 100, width: 200, height: 100 };
    expect(resizeRectByHandle(base, 'se', 50, 30, bounds)).toEqual({
      x: 100,
      y: 100,
      width: 250,
      height: 130,
    });
    expect(resizeRectByHandle(base, 'nw', -50, -30, bounds)).toEqual({
      x: 50,
      y: 70,
      width: 250,
      height: 130,
    });
    // 缩到极小：保底 8px
    const tiny = resizeRectByHandle(base, 'ne', -500, 500, bounds);
    expect(tiny.width).toBe(8);
    expect(tiny.height).toBe(8);
  });

  it('方向键 1px 微调不越界', () => {
    const rect = { x: 0, y: 0, width: 100, height: 100 };
    expect(nudgeRect(rect, -5, -5, bounds)).toEqual({ x: 0, y: 0, width: 100, height: 100 });
    expect(nudgeRect(rect, 1, 0, bounds)).toEqual({ x: 1, y: 0, width: 100, height: 100 });
  });

  it('智能吸附跳过行内与碎小节点，优先非行内且够大的内容块', () => {
    const picked = pickSmartSnapRect(
      [
        { rect: { x: 10, y: 10, width: 60, height: 14 }, inline: true },
        { rect: { x: 10, y: 10, width: 12, height: 12 } },
        { rect: { x: 20, y: 30, width: 420, height: 180 } },
        { rect: { x: 0, y: 0, width: 1200, height: 800 } },
      ],
      bounds,
    );
    expect(picked).toEqual({ x: 20, y: 30, width: 420, height: 180 });
    expect(pickSmartSnapRect([], bounds)).toEqual(bounds);
  });

  it('CSS 选区映射到设备像素截图并裁切（含 2x 屏幕）', () => {
    const crop = computeCropRect({
      rect: { x: 100, y: 50, width: 300, height: 200 },
      viewportCssWidth: 1000,
      viewportCssHeight: 600,
      imageWidth: 2000,
      imageHeight: 1200,
    });
    expect(crop).toEqual({ x: 200, y: 100, width: 600, height: 400 });
    const clamped = computeCropRect({
      rect: { x: -20, y: -10, width: 2000, height: 2000 },
      viewportCssWidth: 1000,
      viewportCssHeight: 600,
      imageWidth: 2000,
      imageHeight: 1200,
    });
    expect(clamped).toEqual({ x: 0, y: 0, width: 2000, height: 1200 });
  });

  it('整页分段规划：最后一段从截图顶部裁掉重叠，且不与前段重复', () => {
    const plan = planFullPageCapture(2500, 1000);
    expect(plan.truncated).toBe(false);
    expect(plan.totalHeightCss).toBe(2500);
    expect(plan.segments).toEqual([
      { index: 0, targetScrollY: 0, cropTopCss: 0, heightCss: 1000 },
      { index: 1, targetScrollY: 1000, cropTopCss: 0, heightCss: 1000 },
      { index: 2, targetScrollY: 1500, cropTopCss: 500, heightCss: 500 },
    ]);
    // 每段覆盖的页面 Y 区间首尾相接、无缝无重叠。
    let cursor = 0;
    for (const seg of plan.segments) {
      expect(seg.targetScrollY + seg.cropTopCss).toBe(cursor);
      cursor += seg.heightCss;
    }
    expect(cursor).toBe(2500);
  });

  it('整页高度与段数上限保护：段数截断时总高与画布高度同步收敛，不留空块', () => {
    const plan = planFullPageCapture(50000, 1000, { maxHeight: 4500, maxSegments: 10 });
    expect(plan.truncated).toBe(true);
    expect(plan.totalHeightCss).toBe(4500);
    expect(plan.segments).toHaveLength(5);

    const capped = planFullPageCapture(20000, 1000, { maxSegments: 3 });
    expect(capped.segments).toHaveLength(3);
    expect(capped.truncated).toBe(true);
    expect(capped.totalHeightCss).toBe(3000);
    // 画布高度按 totalHeightCss * 设备缩放计算，恰好等于实际段覆盖高度（2x 下为 6000px）。
    expect(Math.round(capped.totalHeightCss * 2)).toBe(6000);
    const covered = capped.segments.reduce(
      (bottom, seg) => Math.max(bottom, seg.targetScrollY + seg.cropTopCss + seg.heightCss),
      0,
    );
    expect(capped.totalHeightCss).toBe(covered);

    const bothCapped = planFullPageCapture(50000, 1000, { maxHeight: 4500, maxSegments: 2 });
    expect(bothCapped.segments).toHaveLength(2);
    expect(bothCapped.totalHeightCss).toBe(2000);
    expect(bothCapped.truncated).toBe(true);
  });

  it('按实际 scrollY 计算裁切与粘贴坐标（与计划位置一致/有偏差都不错位）', () => {
    const plan = planFullPageCapture(2500, 1000);
    const last = plan.segments[2]!;
    expect(placeFullPageSegment(last, 1500, 1000)).toEqual({
      destTopCss: 2000,
      sourceTopCss: 500,
      sourceHeightCss: 500,
    });
    // 实际滚动未到位（少 100px）：裁切上移 100px，可用高度相应减少，粘贴仍落在页面坐标 2000。
    expect(placeFullPageSegment(last, 1400, 1000)).toEqual({
      destTopCss: 2000,
      sourceTopCss: 600,
      sourceHeightCss: 400,
    });
    // 实际滚动超出段首：按实际页面坐标粘贴，不从错误位置开始。
    expect(placeFullPageSegment(plan.segments[1]!, 1100, 1000)).toEqual({
      destTopCss: 1100,
      sourceTopCss: 0,
      sourceHeightCss: 900,
    });
  });

  it('输出画布超出像素上限时等比缩小', () => {
    expect(outputScaleFor(1000, 1000)).toBe(1);
    const scale = outputScaleFor(8000, 12000);
    expect(scale).toBeLessThan(1);
    expect(scale * 12000).toBeLessThanOrEqual(32000);
  });
});

describe('截图捕获节流与限频重试', () => {
  it('最小捕获间隔 ≥ 550ms，任意两次请求发起间隔不低于阈值', async () => {
    expect(CAPTURE_MIN_INTERVAL_MS).toBeGreaterThanOrEqual(550);
    let now = 10_000;
    const sleeps: number[] = [];
    const starts: number[] = [];
    const state = { lastCaptureAt: 0 };
    const run = () =>
      captureWithThrottle({
        state,
        now: () => now,
        sleep: async (ms) => {
          sleeps.push(ms);
          now += ms;
        },
        request: async () => {
          starts.push(now);
          return { ok: true, dataUrl: 'data:image/png;base64,AA' };
        },
      });
    await run();
    await run();
    await run();
    expect(starts).toHaveLength(3);
    expect(starts[1]! - starts[0]!).toBeGreaterThanOrEqual(550);
    expect(starts[2]! - starts[1]!).toBeGreaterThanOrEqual(550);
    expect(sleeps).toEqual([550, 550]);
    expect(captureWaitMs(1000, 1200)).toBe(350);
    expect(captureWaitMs(1000, 2000)).toBe(0);
  });

  it('命中 Chrome 限频错误时按 650ms / 1300ms 退避最多重试 2 次', async () => {
    expect(CAPTURE_RETRY_DELAYS_MS).toEqual([650, 1300]);
    let now = 1000;
    const sleeps: number[] = [];
    const starts: number[] = [];
    const state = { lastCaptureAt: 0 };
    let attempts = 0;
    const result = await captureWithThrottle({
      state,
      now: () => now,
      sleep: async (ms) => {
        sleeps.push(ms);
        now += ms;
      },
      request: async () => {
        starts.push(now);
        attempts += 1;
        if (attempts === 1) {
          return {
            ok: false,
            error: "Failed to execute 'captureVisibleTab' on 'Tabs': This request exceeds the MAX_CAPTURE_VISIBLE_TAB_CALLS_PER_SECOND quota.",
          };
        }
        if (attempts === 2) {
          return { ok: false, error: "captureVisibleTab quota exceeded" };
        }
        return { ok: true, dataUrl: 'data:image/png;base64,AA' };
      },
    });
    expect(result).toEqual({ ok: true, dataUrl: 'data:image/png;base64,AA' });
    expect(attempts).toBe(3);
    expect(sleeps).toEqual([650, 1300]);
    expect(starts[1]! - starts[0]!).toBeGreaterThanOrEqual(550);
    expect(starts[2]! - starts[1]!).toBeGreaterThanOrEqual(550);
  });

  it('限频重试有界（最多 2 次），非限频错误立即返回不重试', async () => {
    let now = 5000;
    let attempts = 0;
    const sleeps: number[] = [];
    const exhausted = await captureWithThrottle({
      now: () => now,
      sleep: async (ms) => {
        sleeps.push(ms);
        now += ms;
      },
      request: async () => {
        attempts += 1;
        return { ok: false, error: 'MAX_CAPTURE_VISIBLE_TAB_CALLS_PER_SECOND quota' };
      },
    });
    expect(exhausted.ok).toBe(false);
    expect(attempts).toBe(3);
    expect(sleeps).toEqual([650, 1300]);

    let otherAttempts = 0;
    const otherSleeps: number[] = [];
    const failed = await captureWithThrottle({
      sleep: async (ms) => {
        otherSleeps.push(ms);
      },
      request: async () => {
        otherAttempts += 1;
        return { ok: false, error: 'Cannot access contents of the page' };
      },
    });
    expect(failed).toEqual({ ok: false, error: 'Cannot access contents of the page' });
    expect(otherAttempts).toBe(1);
    expect(otherSleeps).toEqual([]);
    expect(isCaptureRateLimitError('Cannot access contents of the page')).toBe(false);
    expect(isCaptureRateLimitError('MAX_CAPTURE_VISIBLE_TAB_CALLS_PER_SECOND')).toBe(true);
    expect(nextCaptureRetryDelay('MAX_CAPTURE_VISIBLE_TAB_CALLS_PER_SECOND', 2)).toBeNull();
  });
});

describe('popup 静态文案双语完整性', () => {
  const root = existsSync(resolve(process.cwd(), 'public/_locales'))
    ? process.cwd()
    : resolve(process.cwd(), 'extension');
  const zh = JSON.parse(
    readFileSync(resolve(root, 'public/_locales/zh_CN/messages.json'), 'utf8'),
  ) as Record<string, { message: string }>;
  const en = JSON.parse(
    readFileSync(resolve(root, 'public/_locales/en/messages.json'), 'utf8'),
  ) as Record<string, { message: string }>;

  it('popup.html 中每条 data-i18n 文案都在中英词典里有译文', () => {
    const html = readFileSync(resolve(root, 'popup.html'), 'utf8');
    const sources = new Set(
      Array.from(html.matchAll(/data-i18n(?:-placeholder|-title|-aria-label)?="([^"]+)"/g)).map(
        (match) => match[1]!,
      ),
    );
    expect(sources.size).toBeGreaterThan(10);
    const zhMessages = new Set(Object.values(zh).map((entry) => entry.message));
    for (const source of sources) {
      expect(zhMessages.has(source), `缺少中文文案：${source}`).toBe(true);
    }
    // 每一条源文案都能经 i18n 逆向索引找到非空英文译文。
    const zhToEn = new Map<string, string>();
    for (const [key, entry] of Object.entries(zh)) {
      if (!zhToEn.has(entry.message)) zhToEn.set(entry.message, en[key]?.message ?? '');
    }
    for (const source of sources) {
      const translated = zhToEn.get(source) ?? '';
      expect(translated.trim().length, `缺少英文译文：${source}`).toBeGreaterThan(0);
      expect(translated, `英文译文仍含中文：${translated}`).not.toMatch(/[一-鿿]/);
    }
  });

  it('页面内浮层文案（无预览 / 限频提示）走 i18n，styles.ts 不再硬编码中文', () => {
    const styles = readFileSync(resolve(root, 'src/content/styles.ts'), 'utf8');
    expect(styles).not.toContain('"无预览"');
    expect(styles).toContain('attr(data-empty-label)');
    const gallerySource = readFileSync(resolve(root, 'src/content/gallery.ts'), 'utf8');
    expect(gallerySource).toContain("t('无预览')");
    const zhToEn = new Map<string, string>();
    for (const [key, entry] of Object.entries(zh)) {
      if (!zhToEn.has(entry.message)) zhToEn.set(entry.message, en[key]?.message ?? '');
    }
    expect(zhToEn.get('无预览')).toBe('No preview');
    expect(zhToEn.get('截图请求太频繁，请稍后重试。')).toMatch(/too frequent/i);
  });
});
