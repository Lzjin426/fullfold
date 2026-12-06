import { describe, expect, it } from 'vitest';
import { downloadVideo, VideoDownloadError } from '../src/lib/videoDownload';

const URL_MP4 = 'https://vdn3.vzuu.com/HD/abc.mp4?auth_key=1&expiration=2';

function streamOf(chunks: Uint8Array[]): ReadableStream<Uint8Array> {
  return new ReadableStream({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(chunk);
      controller.close();
    },
  });
}

function fetchReturning(response: Response): typeof fetch {
  return (async () => response) as unknown as typeof fetch;
}

async function captureError(promise: Promise<unknown>): Promise<VideoDownloadError> {
  try {
    await promise;
  } catch (error) {
    if (error instanceof VideoDownloadError) return error;
    throw error;
  }
  throw new Error('预期抛出 VideoDownloadError');
}

describe('downloadVideo', () => {
  it('流式读取并汇报进度，返回 Blob 与 MIME', async () => {
    const chunks = [new Uint8Array(4).fill(1), new Uint8Array(6).fill(2)];
    const progress: Array<[number, number]> = [];
    const result = await downloadVideo(URL_MP4, {
      fetchImpl: fetchReturning(
        new Response(streamOf(chunks), { status: 200, headers: { 'Content-Type': 'video/mp4', 'Content-Length': '10' } }),
      ),
      onProgress: (received, total) => progress.push([received, total]),
      progressIntervalMs: 0,
    });
    expect(result.bytes).toBe(10);
    expect(result.blob.size).toBe(10);
    expect(result.mime).toBe('video/mp4');
    expect(result.blob.type).toBe('video/mp4');
    expect(progress.at(-1)).toEqual([10, 10]);
  });

  it('HTTP 403 抛出带状态码的错误', async () => {
    const error = await captureError(
      downloadVideo(URL_MP4, { fetchImpl: fetchReturning(new Response('denied', { status: 403 })) }),
    );
    expect(error.info).toEqual({ kind: 'http', status: 403 });
    expect(error.message).toContain('签名过期');
  });

  it('Content-Length 超限时不读取正文直接报错', async () => {
    const error = await captureError(
      downloadVideo(URL_MP4, {
        maxBytes: 8,
        fetchImpl: fetchReturning(
          new Response(streamOf([new Uint8Array(4)]), { status: 200, headers: { 'Content-Length': '100' } }),
        ),
      }),
    );
    expect(error.info).toEqual({ kind: 'too_large', bytes: 100 });
  });

  it('无 Content-Length 时边读边检查上限', async () => {
    const error = await captureError(
      downloadVideo(URL_MP4, {
        maxBytes: 8,
        fetchImpl: fetchReturning(new Response(streamOf([new Uint8Array(5), new Uint8Array(5)]), { status: 200 })),
      }),
    );
    expect(error.info.kind).toBe('too_large');
  });

  it('下载到 HTML 页面视为非视频', async () => {
    const error = await captureError(
      downloadVideo(URL_MP4, {
        fetchImpl: fetchReturning(
          new Response('<html>expired</html>', { status: 200, headers: { 'Content-Type': 'text/html' } }),
        ),
      }),
    );
    expect(error.info).toEqual({ kind: 'not_video', contentType: 'text/html' });
  });

  it('网络异常包装为 network 错误', async () => {
    const error = await captureError(
      downloadVideo(URL_MP4, {
        fetchImpl: (async () => {
          throw new TypeError('Failed to fetch');
        }) as unknown as typeof fetch,
      }),
    );
    expect(error.info).toEqual({ kind: 'network', message: 'Failed to fetch' });
  });

  it('空正文报错', async () => {
    const error = await captureError(
      downloadVideo(URL_MP4, {
        fetchImpl: fetchReturning(new Response(streamOf([]), { status: 200, headers: { 'Content-Type': 'video/mp4' } })),
      }),
    );
    expect(error.info).toEqual({ kind: 'empty' });
  });
});
