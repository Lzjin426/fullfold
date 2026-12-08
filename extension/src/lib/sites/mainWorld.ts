/**
 * 两段式只读采样：在页面主世界读取 SPA 实时状态，克隆成纯 JSON 再交给隔离世界解析。
 * 这里只允许读取，绝不写页面、不调用有副作用的接口。
 */
import type { SiteId } from './types';

type AnyRecord = Record<string, unknown>;

/** 在主世界执行；必须是自包含函数（executeScript 序列化）。 */
export function readMainWorldState(siteId: SiteId): AnyRecord | null {
  const clone = (value: unknown): unknown => {
    try {
      return JSON.parse(JSON.stringify(value));
    } catch {
      return null;
    }
  };
  try {
    const win = window as unknown as AnyRecord;
    if (siteId === 'xiaohongshu') {
      const match = location.pathname.match(
        /\/(?:explore|discovery\/item)\/([0-9a-f]{16,32})|\/user\/profile\/[^/]+\/([0-9a-f]{16,32})/i,
      );
      const noteId = match ? match[1] || match[2] || '' : '';
      const state = win.__INITIAL_STATE__ as AnyRecord | undefined;
      const noteRoot = state?.note as AnyRecord | undefined;
      const map = noteRoot?.noteDetailMap as AnyRecord | undefined;
      const entry = noteId && map ? (map[noteId] as AnyRecord | undefined) : undefined;
      const note = (entry?.note ?? null) as AnyRecord | null;
      // 状态里的 noteId 若存在且与 URL 不一致，宁可让调用方降级 DOM，也不串上一篇。
      if (note?.noteId && String(note.noteId) !== noteId) {
        return clone({ noteId, entry: null }) as AnyRecord | null;
      }
      return clone({ noteId, entry: note }) as AnyRecord | null;
    }
    if (siteId === 'bilibili') {
      const state = win.__INITIAL_STATE__ as AnyRecord | undefined;
      const player = win.player as AnyRecord | undefined;
      let currentTime: number | null = null;
      try {
        const value = player?.getCurrentTime;
        if (typeof value === 'function') {
          const sec = Number((value as () => unknown).call(player));
          if (Number.isFinite(sec)) currentTime = sec;
        }
      } catch {
        currentTime = null;
      }
      return clone({
        bvid: state?.bvid ?? null,
        epId: state?.epId ?? (state?.epInfo as AnyRecord | undefined)?.id ?? null,
        videoData: state?.videoData ?? null,
        epInfo: state?.epInfo ?? null,
        mediaInfo: state?.mediaInfo ?? null,
        tags: state?.tags ?? null,
        currentTime,
      }) as AnyRecord | null;
    }
  } catch {
    return null;
  }
  return null;
}
