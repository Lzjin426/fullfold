import { afterEach, describe, expect, it, vi } from 'vitest';
import { DIAG_EVENTS, type DiagLogger } from '../src/lib/log';
import type { VideoJob, VideoJobState } from '../src/lib/videoJob';
import { downloadVideoJob, runVideoJob } from '../src/lib/videoJob';

const job: VideoJob = {
  id: 'job_1',
  videoUrl: 'https://cdn.example.com/clip.mp4',
  pageUrl: 'https://example.com/post',
  pageTitle: '文章',
  port: 47801,
  token: 'token-123',
};

function recorder(): DiagLogger & { events: string[] } {
  const events: string[] = [];
  return {
    events,
    info: (event) => events.push(event),
    warn: (event) => events.push(event),
    error: (event) => events.push(event),
  };
}

function videoResponse(bytesLength = 4): Response {
  return new Response(new Uint8Array(bytesLength).fill(1), {
    status: 200,
    headers: { 'content-type': 'video/mp4', 'content-length': String(bytesLength) },
  });
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('视频任务（videoJob）', () => {
  it('下载超限：任务进入 error 并标记 skip_reason=too_large，不暂存', async () => {
    const logger = recorder();
    const states: VideoJobState[] = [];
    const { state, downloaded } = await downloadVideoJob(job, {
      fetchImpl: async () =>
        new Response(new Uint8Array(4), {
          headers: { 'content-type': 'video/mp4', 'content-length': String(2 * 1024 * 1024 * 1024) },
        }),
      logger,
      onUpdate: (next) => states.push(next),
    });
    expect(downloaded).toBeNull();
    expect(state.phase).toBe('error');
    expect(state.skipReason).toBe('too_large');
    expect(state.message).toContain('1GB');
    expect(states.at(-1)?.phase).toBe('error');
    expect(logger.events).toContain(DIAG_EVENTS.downloadStart);
    expect(logger.events).toContain(DIAG_EVENTS.tooLarge);
  });

  it('下载失败时不发起上传请求', async () => {
    const upload = vi.fn();
    vi.stubGlobal('fetch', upload);
    const logger = recorder();
    const state = await runVideoJob(job, {
      fetchImpl: async () => new Response('nope', { status: 403 }),
      logger,
      onUpdate: () => {},
    });
    expect(state.phase).toBe('error');
    expect(state.message).toContain('403');
    expect(upload).not.toHaveBeenCalled();
  });

  it('下载成功后整段上传本地桥：带 Bearer 与 X-Fullfold-Meta，done 时带回报告', async () => {
    const upload = vi.fn(
      async (_input: RequestInfo | URL, _init?: RequestInit) =>
        new Response(JSON.stringify({ accepted: 1, duplicates: 0, failed: [], items: ['cap_1'] }), {
          status: 200,
          headers: { 'content-type': 'application/json' },
        }),
    );
    vi.stubGlobal('fetch', upload);
    const logger = recorder();
    const states: VideoJobState[] = [];
    const state = await runVideoJob(job, {
      fetchImpl: async () => videoResponse(4),
      logger,
      onUpdate: (next) => states.push(next),
    });

    expect(state.phase).toBe('done');
    expect(state.message).toBe('已保存视频');
    expect(state.report).toEqual({ accepted: 1, duplicates: 0, failed: [], items: ['cap_1'] });
    expect(states.at(-1)?.phase).toBe('done');
    const phases = new Set(states.map((entry) => entry.phase));
    expect(phases).toEqual(new Set(['downloading', 'uploading', 'done']));
    expect(logger.events).toEqual(
      expect.arrayContaining([
        DIAG_EVENTS.downloadStart,
        DIAG_EVENTS.downloadDone,
        DIAG_EVENTS.uploadStart,
        DIAG_EVENTS.uploadDone,
      ]),
    );

    expect(upload).toHaveBeenCalledTimes(1);
    const [url, init] = upload.mock.calls[0] as [string, RequestInit];
    expect(url).toBe('http://127.0.0.1:47801/v1/capture/video');
    const headers = init.headers as Record<string, string>;
    expect(headers.Authorization).toBe('Bearer token-123');
    expect(headers['Content-Type']).toBe('video/mp4');
    const meta = JSON.parse(
      Buffer.from(headers['X-Fullfold-Meta']!, 'base64').toString('utf8'),
    ) as Record<string, unknown>;
    expect(meta).toMatchObject({
      page_url: 'https://example.com/post',
      page_title: '文章',
      video_url: 'https://cdn.example.com/clip.mp4',
    });
  });
});
