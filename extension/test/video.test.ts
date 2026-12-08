import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  addSniffed,
  applyNavigation,
  classifyVideoUrl,
  decodeVideoMeta,
  downloadErrorMessage,
  encodeVideoMeta,
  guessVideoMime,
  hasVideoExtension,
  isSniffCandidate,
  META_NOTE_MAX,
  META_TITLE_MAX,
  META_URL_MAX,
  mergeVideoCandidates,
  protocolSupportsVideo,
  uploadErrorMessage,
  type SniffRecord,
} from '../src/lib/video';
import {
  awaitCommittedVideos,
  awaitPrefetchedVideos,
  commitProgressText,
  prefetchProgressText,
  createHeldVideoStore,
  isTerminalPhase,
  MAX_TRACKED_JOBS,
  summarizePrefetch,
  upsertJobState,
  type VideoJobPhase,
  type VideoJobState,
  type VideoSkipReason,
} from '../src/lib/videoJob';

const ZHIHU_MP4 =
  'https://vdn3.vzuu.com/HD/6f1c2a3b-1111-2222-3333-444455556666.mp4?auth_key=1700000000-0-0-abcdef&expiration=1700003600';

describe('classifyVideoUrl / hasVideoExtension', () => {
  it('区分可下载、blob:、HLS', () => {
    expect(classifyVideoUrl(ZHIHU_MP4)).toBe('ok');
    expect(classifyVideoUrl('blob:https://www.zhihu.com/abc')).toBe('blob');
    expect(classifyVideoUrl('https://cdn.example.com/live/index.m3u8?token=1')).toBe('hls');
    expect(classifyVideoUrl('not a url')).toBe('invalid');
    expect(classifyVideoUrl('ftp://example.com/a.mp4')).toBe('invalid');
  });

  it('按 pathname 判断视频后缀，忽略查询串', () => {
    expect(hasVideoExtension(ZHIHU_MP4)).toBe(true);
    expect(hasVideoExtension('https://a.com/x.MOV')).toBe(true);
    expect(hasVideoExtension('https://a.com/play.m3u8')).toBe(true);
    expect(hasVideoExtension('https://a.com/api?file=a.mp4')).toBe(false);
    expect(hasVideoExtension('https://a.com/a.mp4.json')).toBe(false);
  });
});

describe('isSniffCandidate', () => {
  it('media 类型全收（排除音频后缀与非 tab 请求），xhr 只收视频后缀', () => {
    expect(isSniffCandidate({ type: 'media', url: 'https://a.com/stream?id=1', tabId: 3 })).toBe(true);
    expect(isSniffCandidate({ type: 'media', url: 'https://a.com/song.mp3', tabId: 3 })).toBe(false);
    expect(isSniffCandidate({ type: 'media', url: 'https://a.com/a.mp4', tabId: -1 })).toBe(false);
    expect(isSniffCandidate({ type: 'xmlhttprequest', url: ZHIHU_MP4, tabId: 3 })).toBe(true);
    expect(isSniffCandidate({ type: 'xmlhttprequest', url: 'https://a.com/api/feed', tabId: 3 })).toBe(false);
    expect(isSniffCandidate({ type: 'image', url: 'https://a.com/a.mp4', tabId: 3 })).toBe(false);
  });
});

describe('嗅探记录', () => {
  it('去重（忽略 #hash）、上限截断保留最新', () => {
    let record: SniffRecord = { pageUrl: 'https://p.com/', items: [] };
    const first = addSniffed(record, { url: 'https://a.com/1.mp4', type: 'media', at: 1 }, 3);
    expect(first.added).toBe(true);
    record = first.record;
    const dup = addSniffed(record, { url: 'https://a.com/1.mp4#t=3', type: 'media', at: 2 }, 3);
    expect(dup.added).toBe(false);
    expect(dup.record.items).toHaveLength(1);
    for (let i = 2; i <= 5; i += 1) {
      record = addSniffed(record, { url: `https://a.com/${i}.mp4`, type: 'media', at: i }, 3).record;
    }
    expect(record.items.map((v) => v.url)).toEqual(['https://a.com/3.mp4', 'https://a.com/4.mp4', 'https://a.com/5.mp4']);
  });

  it('顶层导航到不同页面时清空，仅 hash 变化时保留', () => {
    const record: SniffRecord = { pageUrl: 'https://p.com/a', items: [{ url: 'https://a.com/1.mp4', type: 'media', at: 1 }] };
    expect(applyNavigation(record, 'https://p.com/a#comment').cleared).toBe(false);
    const moved = applyNavigation(record, 'https://p.com/b');
    expect(moved.cleared).toBe(true);
    expect(moved.record).toEqual({ pageUrl: 'https://p.com/b', items: [] });
  });

  it('所属页面未知且已有条目时，导航也清空（扩展安装/更新后已打开的标签页）', () => {
    const stale = addSniffed({ pageUrl: '', items: [] }, { url: 'https://a.com/old.mp4', type: 'media', at: 1 }).record;
    expect(stale.pageUrl).toBe('');
    const moved = applyNavigation(stale, 'https://p.com/b#x');
    expect(moved.cleared).toBe(true);
    expect(moved.record).toEqual({ pageUrl: 'https://p.com/b', items: [] });
  });

  it('所属页面未知且没有条目时，只补记页面地址', () => {
    const fresh = applyNavigation({ pageUrl: '', items: [] }, 'https://p.com/a');
    expect(fresh.cleared).toBe(false);
    expect(fresh.record).toEqual({ pageUrl: 'https://p.com/a', items: [] });
  });
});

describe('mergeVideoCandidates', () => {
  it('嗅探与扫描按 URL 去重合并，扫描元数据优先，HLS 标记不支持，blob: 过滤', () => {
    const result = mergeVideoCandidates(
      [
        { url: ZHIHU_MP4, type: 'media', at: 1 },
        { url: 'https://cdn.example.com/hls/index.m3u8', type: 'xmlhttprequest', at: 2 },
        { url: 'https://cdn.example.com/only-sniffed.mp4', type: 'xmlhttprequest', at: 3 },
      ],
      [
        {
          frameId: 0,
          frameUrl: 'https://www.zhihu.com/question/1',
          videos: [
            { url: 'blob:https://www.zhihu.com/abc', poster: '', duration: 10, width: 640, height: 360 },
            { url: `${ZHIHU_MP4}#t=1`, poster: 'https://pic.zhimg.com/p.jpg', duration: 30, width: 1280, height: 720 },
          ],
        },
        { frameId: 5, frameUrl: 'https://embed.example.com/', videos: [] },
      ],
    );

    expect(result.blobs).toEqual(['blob:https://www.zhihu.com/abc']);
    expect(result.pageBlobs).toEqual(['blob:https://www.zhihu.com/abc']);
    expect(result.hls).toEqual(['https://cdn.example.com/hls/index.m3u8']);
    expect(result.candidates.map((c) => [c.url, c.status, c.sources])).toEqual([
      [ZHIHU_MP4, 'ok', ['scan', 'sniff']],
      ['https://cdn.example.com/hls/index.m3u8', 'hls', ['sniff']],
      ['https://cdn.example.com/only-sniffed.mp4', 'ok', ['sniff']],
    ]);
    expect(result.candidates[0]!.poster).toBe('https://pic.zhimg.com/p.jpg');
    expect(result.candidates[0]!.width).toBe(1280);
  });

  it('两边都为空时返回空', () => {
    expect(mergeVideoCandidates([], [])).toEqual({ candidates: [], blobs: [], hls: [], pageBlobs: [] });
  });
});

describe('错误映射', () => {
  it('下载 403 提示可能签名过期', () => {
    const msg = downloadErrorMessage({ kind: 'http', status: 403 });
    expect(msg).toContain('403');
    expect(msg).toContain('签名过期');
    expect(downloadErrorMessage({ kind: 'http', status: 404 })).toContain('404');
  });

  it('超过 1GB 给出明确提示', () => {
    const msg = downloadErrorMessage({ kind: 'too_large', bytes: 1.5 * 1024 * 1024 * 1024 });
    expect(msg).toContain('1GB');
    expect(msg).toContain('1.5 GB');
  });

  it('下载到非视频内容 / 网络异常', () => {
    expect(downloadErrorMessage({ kind: 'not_video', contentType: 'text/html' })).toContain('text/html');
    expect(downloadErrorMessage({ kind: 'network', message: 'Failed to fetch' })).toContain('Failed to fetch');
    expect(downloadErrorMessage({ kind: 'empty' })).toContain('为空');
  });

  it('上传失败按 HTTP 状态与桥错误码映射', () => {
    expect(uploadErrorMessage(401, 'bad_token')).toContain('配对');
    expect(uploadErrorMessage(409, 'no_library')).toContain('图库');
    expect(uploadErrorMessage(413, 'too_large')).toContain('1GB');
    expect(uploadErrorMessage(422, 'not_video')).toContain('不是视频');
    expect(uploadErrorMessage(422, 'unsupported_platform')).toContain('macOS');
    expect(uploadErrorMessage(400, 'missing_content_length')).toContain('Content-Length');
    expect(uploadErrorMessage(400, 'bad_meta')).toContain('元数据');
    expect(uploadErrorMessage(500, 'internal')).toContain('500');
    expect(uploadErrorMessage(undefined, undefined)).toContain('连接');
    expect(uploadErrorMessage(418, undefined)).toContain('418');
    expect(uploadErrorMessage(404, 'article_not_found')).toContain('文章已不存在');
  });
});

describe('X-Fullfold-Meta 编码', () => {
  it('UTF-8 base64，中文标题可往返解码', () => {
    const meta = {
      page_url: 'https://www.zhihu.com/question/1/answer/2',
      page_title: '如何评价「视频」？— 知乎 😀',
      video_url: ZHIHU_MP4,
      tags: ['视频', 'x'],
      folders: ['f1'],
    };
    const encoded = encodeVideoMeta(meta);
    expect(encoded).toMatch(/^[A-Za-z0-9+/]+=*$/);
    expect(decodeVideoMeta(encoded)).toEqual(meta);
    // 与 Node 的 UTF-8 base64 完全一致（桌面端按标准 base64 + UTF-8 解码）
    expect(encoded).toBe(Buffer.from(JSON.stringify(meta), 'utf8').toString('base64'));
  });

  it('超长字段在编码前截断，header 远小于桥的 64KB 上限', () => {
    const meta = {
      page_url: `https://www.zhihu.com/q?x=${'a'.repeat(100_000)}`,
      page_title: '标'.repeat(50_000),
      video_url: `${ZHIHU_MP4}&pad=${'b'.repeat(100_000)}`,
      note: '注'.repeat(50_000),
      tags: ['t'],
    };
    const encoded = encodeVideoMeta(meta);
    expect(encoded.length).toBeLessThan(48 * 1024);
    const decoded = decodeVideoMeta(encoded);
    expect(decoded.page_url.length).toBe(META_URL_MAX);
    expect(decoded.video_url.length).toBe(META_URL_MAX);
    expect(decoded.page_title.length).toBe(META_TITLE_MAX);
    expect(decoded.note!.length).toBe(META_NOTE_MAX);
    expect(decoded.page_url.startsWith('https://www.zhihu.com/q?x=')).toBe(true);
    expect(decoded.tags).toEqual(['t']);
  });

  it('截断按码点进行，不会切开代理对', () => {
    const decoded = decodeVideoMeta(encodeVideoMeta({ page_url: 'https://a.com/', page_title: '😀'.repeat(META_TITLE_MAX + 5), video_url: 'https://a.com/v.mp4' }));
    expect(Array.from(decoded.page_title)).toHaveLength(META_TITLE_MAX);
    expect(decoded.page_title).not.toContain('\uFFFD');
  });
});

describe('其他', () => {
  it('guessVideoMime：优先 video/* 响应头，其次按后缀，html/json 视为非视频', () => {
    expect(guessVideoMime(ZHIHU_MP4, 'video/mp4; charset=binary')).toBe('video/mp4');
    expect(guessVideoMime('https://a.com/a.mov', 'application/octet-stream')).toBe('video/quicktime');
    expect(guessVideoMime('https://a.com/stream', '')).toBe('video/mp4');
    expect(guessVideoMime(ZHIHU_MP4, 'text/html; charset=utf-8')).toBeNull();
    expect(guessVideoMime(ZHIHU_MP4, 'application/json')).toBeNull();
  });

  it('protocolSupportsVideo', () => {
    expect(protocolSupportsVideo(1)).toBe(false);
    expect(protocolSupportsVideo(2)).toBe(true);
    expect(protocolSupportsVideo(3)).toBe(true);
  });
});

describe('upsertJobState', () => {
  const state = (id: string, phase: VideoJobPhase, ruleId?: number): VideoJobState => ({
    id,
    videoUrl: `https://a.com/${id}.mp4`,
    pageTitle: id,
    phase,
    received: 0,
    total: 0,
    message: '',
    updatedAt: 0,
    ruleId,
  });

  it('一次超过 MAX_TRACKED_JOBS 个进行中的任务时不挤掉任何一个（ruleId 不丢）', () => {
    let list: VideoJobState[] = [];
    for (let i = 0; i < MAX_TRACKED_JOBS + 5; i += 1) {
      list = upsertJobState(list, state(`j${i}`, 'queued', 47900 + i));
    }
    expect(list).toHaveLength(MAX_TRACKED_JOBS + 5);
    expect(list[0]).toMatchObject({ id: 'j0', ruleId: 47900 });
    // 更新状态时保留已记录的 ruleId
    list = upsertJobState(list, state('j0', 'downloading'));
    expect(list[0]).toMatchObject({ id: 'j0', phase: 'downloading', ruleId: 47900 });
  });

  it('超出上限时只丢弃最旧的已结束任务', () => {
    let list: VideoJobState[] = [state('done0', 'done'), state('run1', 'downloading', 47901), state('err2', 'error')];
    for (let i = 3; i < MAX_TRACKED_JOBS; i += 1) list = upsertJobState(list, state(`d${i}`, 'done'));
    expect(list).toHaveLength(MAX_TRACKED_JOBS);
    list = upsertJobState(list, state('new', 'queued', 47950));
    expect(list).toHaveLength(MAX_TRACKED_JOBS);
    expect(list.map((s) => s.id)).not.toContain('done0');
    expect(list.map((s) => s.id)).toContain('run1');
    expect(list.map((s) => s.id)).toContain('err2');
    expect(list.at(-1)!.id).toBe('new');
  });
});

function jobState(id: string, phase: VideoJobPhase, extra: Partial<VideoJobState> = {}): VideoJobState {
  return {
    id,
    videoUrl: `https://a.com/${id}.mp4`,
    pageTitle: id,
    phase,
    received: 0,
    total: 0,
    message: '',
    updatedAt: 0,
    ...extra,
  };
}

describe('暂存视频（保存整页时先下载、后提交）', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('held 不是终态，cancelled 是终态', () => {
    expect(isTerminalPhase('held')).toBe(false);
    expect(isTerminalPhase('cancelled')).toBe(true);
  });

  it('暂存后可取出一次；取出后再取为空', () => {
    const store = createHeldVideoStore<string>({ onExpire: () => {} });
    const held = store.hold('a', jobState('a', 'downloading'), 2048, 'blob-a');
    expect(held.phase).toBe('held');
    expect(held.message).toContain('等待文章保存');
    expect(store.take('a')).toMatchObject({ bytes: 2048, payload: 'blob-a' });
    expect(store.take('a')).toBeUndefined();
  });

  it('总量超过上限的视频不暂存，标记 over_budget；释放后又能放进来', () => {
    const store = createHeldVideoStore<string>({ maxBytes: 100, onExpire: () => {} });
    expect(store.hold('a', jobState('a', 'downloading'), 60, 'a').phase).toBe('held');
    const rejected = store.hold('b', jobState('b', 'downloading'), 60, 'b');
    expect(rejected).toMatchObject({ phase: 'cancelled', skipReason: 'over_budget' });
    expect(store.take('b')).toBeUndefined();
    store.discard('a');
    expect(store.hold('c', jobState('c', 'downloading'), 60, 'c').phase).toBe('held');
  });

  it('丢弃已暂存的返回 cancelled；丢弃还没下完的会在它下完时放弃', () => {
    const store = createHeldVideoStore<string>({ onExpire: () => {} });
    store.hold('a', jobState('a', 'downloading'), 10, 'a');
    expect(store.discard('a')).toMatchObject({ phase: 'cancelled' });
    expect(store.take('a')).toBeUndefined();

    expect(store.discard('late')).toBeUndefined();
    expect(store.hold('late', jobState('late', 'downloading'), 10, 'late').phase).toBe('cancelled');
    expect(store.take('late')).toBeUndefined();

    expect(store.discard('queued')).toBeUndefined();
    expect(store.takeCancellation('queued')).toBe(true);
    expect(store.takeCancellation('queued')).toBe(false);
  });

  it('暂存超时自动释放并回报 cancelled', () => {
    vi.useFakeTimers();
    const expired: VideoJobState[] = [];
    const store = createHeldVideoStore<string>({ ttlMs: 1000, onExpire: (state) => expired.push(state) });
    store.hold('a', jobState('a', 'downloading'), 10, 'a');
    store.hold('b', jobState('b', 'downloading'), 10, 'b');
    store.take('b');
    vi.advanceTimersByTime(1000);
    expect(expired.map((state) => [state.id, state.phase])).toEqual([['a', 'cancelled']]);
    expect(store.take('a')).toBeUndefined();
  });

  it('summarizePrefetch：区分已暂存 / 进行中 / 超限跳过 / 失败 / 状态丢失', () => {
    const skip = (reason: VideoSkipReason): Partial<VideoJobState> => ({ skipReason: reason });
    const jobs = [
      jobState('h', 'held'),
      jobState('q', 'queued'),
      jobState('d', 'downloading'),
      jobState('big', 'error', skip('too_large')),
      jobState('over', 'cancelled', skip('over_budget')),
    ];
    expect(summarizePrefetch(['h', 'q', 'd', 'big', 'over'], jobs)).toEqual({
      held: ['h'],
      skipped: 2,
      pending: 2,
      failure: null,
    });
    const failed = [jobState('h', 'held'), jobState('e', 'error', { message: '视频下载失败：HTTP 403' })];
    expect(summarizePrefetch(['h', 'e'], failed).failure).toBe('视频下载失败：HTTP 403');
    expect(summarizePrefetch(['gone'], []).failure).toContain('状态丢失');
  });

  it('awaitPrefetchedVideos：等到全部暂存后返回可提交的任务', async () => {
    const snapshots = [
      [jobState('a', 'downloading', { received: 1 }), jobState('b', 'queued')],
      [jobState('a', 'held'), jobState('b', 'downloading', { received: 5 })],
      [jobState('a', 'held'), jobState('b', 'error', { skipReason: 'too_large' })],
    ];
    const discard = vi.fn(async () => {});
    const result = await awaitPrefetchedVideos(['a', 'b'], {
      loadJobs: async () => snapshots.shift() ?? [],
      waitForChange: async () => {},
      discard,
    });
    expect(result).toEqual({ ok: true, jobIds: ['a'], skipped: 1 });
    expect(discard).not.toHaveBeenCalled();
  });

  it('awaitPrefetchedVideos：任何一个失败就丢弃全部并返回失败', async () => {
    const discard = vi.fn(async () => {});
    const result = await awaitPrefetchedVideos(['a', 'b'], {
      loadJobs: async () => [jobState('a', 'held'), jobState('b', 'error', { message: '视频下载失败：HTTP 403' })],
      waitForChange: async () => {},
      discard,
    });
    expect(result).toEqual({ ok: false, message: '视频下载失败：HTTP 403', downloadFailed: true });
    expect(discard).toHaveBeenCalledWith(['a', 'b']);
  });

  it('prefetchProgressText：显示第几个和当前下载百分比', () => {
    const mb = 1024 * 1024;
    const jobs = [
      jobState('a', 'held'),
      jobState('b', 'downloading', { received: 15 * mb, total: 30 * mb }),
      jobState('other', 'downloading', { received: 1, total: 2 }),
    ];
    const text = prefetchProgressText(['a', 'b'], jobs);
    expect(text.startsWith('正在下载视频 2/2：50%')).toBe(true);
    expect(prefetchProgressText(['a', 'b'], [jobState('a', 'queued'), jobState('b', 'queued')])).toBe(
      '正在下载视频 1/2…',
    );
    const unknownSize = prefetchProgressText(['a'], [jobState('a', 'downloading', { received: 2 * mb })]);
    expect(unknownSize.startsWith('正在下载视频 1/1：')).toBe(true);
    expect(unknownSize).not.toContain('%');
  });

  it('commitProgressText：显示正在写入第几个，不超过总数', () => {
    expect(commitProgressText(['a', 'b'], [jobState('a', 'uploading'), jobState('b', 'held')])).toBe(
      '文章已保存，正在写入视频 1/2…',
    );
    expect(commitProgressText(['a', 'b'], [jobState('a', 'done'), jobState('b', 'uploading')])).toBe(
      '文章已保存，正在写入视频 2/2…',
    );
    expect(commitProgressText(['a', 'b'], [jobState('a', 'done'), jobState('b', 'done')])).toBe(
      '文章已保存，正在写入视频 2/2…',
    );
  });

  it('awaitPrefetchedVideos：每次读到状态都回报这批任务的进度', async () => {
    const snapshots = [
      [jobState('a', 'downloading', { received: 1 }), jobState('other', 'done')],
      [jobState('a', 'held'), jobState('other', 'done')],
    ];
    const seen: string[][] = [];
    await awaitPrefetchedVideos(['a'], {
      loadJobs: async () => snapshots.shift() ?? [],
      waitForChange: async () => {},
      discard: async () => {},
      onProgress: (jobs) => seen.push(jobs.map((job) => `${job.id}:${job.phase}`)),
    });
    expect(seen).toEqual([['a:downloading'], ['a:held']]);
  });

  it('awaitCommittedVideos：等全部上传结束，汇总写入和失败个数', async () => {
    const snapshots = [
      [jobState('a', 'uploading'), jobState('b', 'held')],
      [jobState('a', 'done'), jobState('b', 'uploading')],
      [jobState('a', 'done'), jobState('b', 'error', { message: '上传失败' })],
    ];
    const progress: number[] = [];
    const result = await awaitCommittedVideos(['a', 'b'], {
      loadJobs: async () => snapshots.shift() ?? [],
      waitForChange: async () => {},
      onProgress: (jobs) => progress.push(jobs.length),
    });
    expect(result).toEqual({ written: 1, failed: 1, unfinished: 0 });
    expect(progress).toEqual([2, 2, 2]);
  });

  it('awaitCommittedVideos：状态丢失算失败；长时间没进展时返回仍未结束的个数', async () => {
    const lost = await awaitCommittedVideos(['a', 'gone'], {
      loadJobs: async () => [jobState('a', 'done')],
      waitForChange: async () => {},
    });
    expect(lost).toEqual({ written: 1, failed: 1, unfinished: 0 });

    let clock = 0;
    const stalled = await awaitCommittedVideos(['a', 'b'], {
      loadJobs: async () => [jobState('a', 'done'), jobState('b', 'uploading')],
      waitForChange: async () => {
        clock += 400;
      },
      stallMs: 1000,
      now: () => clock,
    });
    expect(stalled).toEqual({ written: 1, failed: 0, unfinished: 1 });
  });

  it('awaitPrefetchedVideos：长时间没有进展判定卡死，丢弃并返回失败', async () => {
    let clock = 0;
    const discard = vi.fn(async () => {});
    const result = await awaitPrefetchedVideos(['a'], {
      loadJobs: async () => [jobState('a', 'downloading', { received: 10 })],
      waitForChange: async () => {
        clock += 400;
      },
      discard,
      stallMs: 1000,
      now: () => clock,
    });
    expect(result).toMatchObject({ ok: false, downloadFailed: true });
    if (result.ok) return;
    expect(result.message).toContain('没有进展');
    expect(discard).toHaveBeenCalledWith(['a']);
  });
});
