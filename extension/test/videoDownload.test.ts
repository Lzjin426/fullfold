import { describe, expect, it, vi } from 'vitest';
import { VideoDownloadError, downloadVideo } from '../src/lib/videoDownload';

/** 用可控的 ReadableStream 模拟流式响应；`cancel` 会记录是否被调用。 */
function streamResponse(
  chunks: Uint8Array[],
  options: { contentType?: string; contentLength?: number; status?: number; cancel?: () => void } = {},
): Response {
  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(chunk);
      controller.close();
    },
    cancel() {
      options.cancel?.();
    },
  });
  const headers = new Headers();
  if (options.contentType !== undefined) headers.set('content-type', options.contentType);
  if (options.contentLength !== undefined) headers.set('content-length', String(options.contentLength));
  return new Response(stream, { status: options.status ?? 200, headers });
}

function bytes(length: number, fill = 7): Uint8Array {
  return new Uint8Array(length).fill(fill);
}

async function failure(promise: Promise<unknown>): Promise<VideoDownloadError> {
  try {
    await promise;
  } catch (error) {
    expect(error).toBeInstanceOf(VideoDownloadError);
    return error as VideoDownloadError;
  }
  throw new Error('预期下载失败，但实际成功');
}

describe('视频下载（videoDownload）', () => {
  it('流式读取完整字节、上报进度并推断 MIME', async () => {
    const progress: Array<{ received: number; total: number }> = [];
    const result = await downloadVideo('https://cdn.example.com/clip', {
      fetchImpl: async () =>
        streamResponse([bytes(3, 1), bytes(3, 2)], {
          contentType: 'application/octet-stream',
          contentLength: 6,
        }),
      onProgress: (received, total) => progress.push({ received, total }),
    });
    expect(result.bytes).toBe(6);
    // 没有 video/* 响应头时按 URL 兜底：猜不出后缀默认 video/mp4。
    expect(result.mime).toBe('video/mp4');
    expect(new Uint8Array(await result.blob.arrayBuffer())).toEqual(
      new Uint8Array([1, 1, 1, 2, 2, 2]),
    );
    expect(progress.length).toBeGreaterThan(0);
    expect(progress.at(-1)).toEqual({ received: 6, total: 6 });
    expect(result.ms).toBeGreaterThanOrEqual(0);
  });

  it('Content-Length 超过上限时直接拒绝并取消响应体', async () => {
    const cancel = vi.fn();
    const error = await failure(
      downloadVideo('https://cdn.example.com/big.mp4', {
        fetchImpl: async () =>
          streamResponse([bytes(1)], { contentType: 'video/mp4', contentLength: 11, cancel }),
        maxBytes: 10,
      }),
    );
    expect(error.info).toEqual({ kind: 'too_large', bytes: 11 });
    expect(cancel).toHaveBeenCalled();
  });

  it('流式读取中途超限时立即报 too_large', async () => {
    const error = await failure(
      downloadVideo('https://cdn.example.com/big.mp4', {
        fetchImpl: async () =>
          streamResponse([bytes(4), bytes(4)], { contentType: 'video/mp4' }),
        maxBytes: 5,
      }),
    );
    expect(error.info).toEqual({ kind: 'too_large', bytes: 8 });
  });

  it('下载到 HTML/JSON 错误页时按 not_video 拒绝', async () => {
    const error = await failure(
      downloadVideo('https://cdn.example.com/clip.mp4', {
        fetchImpl: async () =>
          streamResponse([bytes(10)], { contentType: 'text/html; charset=utf-8' }),
      }),
    );
    expect(error.info).toEqual({ kind: 'not_video', contentType: 'text/html' });
  });

  it('HTTP 状态错误保留状态码（403 给出签名过期提示）', async () => {
    const error = await failure(
      downloadVideo('https://cdn.example.com/clip.mp4', {
        fetchImpl: async () => new Response(null, { status: 403 }),
      }),
    );
    expect(error.info).toEqual({ kind: 'http', status: 403 });
    expect(error.message).toContain('403');
  });

  it('空响应体按 empty 拒绝', async () => {
    const error = await failure(
      downloadVideo('https://cdn.example.com/clip.mp4', {
        fetchImpl: async () =>
          streamResponse([], { contentType: 'video/mp4', contentLength: 0 }),
      }),
    );
    expect(error.info).toEqual({ kind: 'empty' });
  });

  it('fetch 抛错（断网 / 跨域）按 network 拒绝', async () => {
    const error = await failure(
      downloadVideo('https://cdn.example.com/clip.mp4', {
        fetchImpl: async () => {
          throw new TypeError('Failed to fetch');
        },
      }),
    );
    expect(error.info).toEqual({ kind: 'network', message: 'Failed to fetch' });
  });

  it('长时间收不到数据会主动中止（idle timeout）', async () => {
    const error = await failure(
      downloadVideo('https://cdn.example.com/clip.mp4', {
        idleTimeoutMs: 10,
        fetchImpl: (_input, init) =>
          new Promise<Response>((_resolve, reject) => {
            init?.signal?.addEventListener('abort', () => reject(new Error('aborted')));
          }),
      }),
    );
    expect(error.info.kind).toBe('network');
    expect(error.info).toMatchObject({ message: 'aborted' });
  });

  it('没有流式 body 时退回 arrayBuffer，并同样执行上限检查', async () => {
    const legacy = (payload: Uint8Array): Response =>
      ({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'video/x-m4v' }),
        body: null,
        arrayBuffer: async () => payload.buffer,
      }) as unknown as Response;

    const ok = await downloadVideo('https://cdn.example.com/clip.m4v', {
      fetchImpl: async () => legacy(bytes(4)),
    });
    expect(ok.bytes).toBe(4);
    expect(ok.mime).toBe('video/x-m4v');

    const error = await failure(
      downloadVideo('https://cdn.example.com/clip.m4v', {
        maxBytes: 3,
        fetchImpl: async () => legacy(bytes(4)),
      }),
    );
    expect(error.info).toEqual({ kind: 'too_large', bytes: 4 });
  });
});
