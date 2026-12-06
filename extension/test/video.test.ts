import { describe, expect, it } from 'vitest';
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
import { MAX_TRACKED_JOBS, upsertJobState, type VideoJobPhase, type VideoJobState } from '../src/lib/videoJob';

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
    expect(mergeVideoCandidates([], [])).toEqual({ candidates: [], blobs: [], hls: [] });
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
