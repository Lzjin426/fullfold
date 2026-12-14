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
        return clone({ noteId, entry: null, video: null }) as AnyRecord | null;
      }
      // 视频笔记只回传少量纯字段：H.264 无水印 masterUrl、时长与尺寸。
      // 绝不把整棵 media/stream 树复制给隔离世界，避免消息体随清晰度档位膨胀。
      const rawVideo = note?.video as AnyRecord | undefined;
      let video: AnyRecord | null = null;
      if (rawVideo) {
        const media = rawVideo.media as AnyRecord | undefined;
        const stream = media?.stream as AnyRecord | undefined;
        const pickStream = (codec: string): AnyRecord | undefined => {
          const list = stream?.[codec];
          return Array.isArray(list) ? (list[0] as AnyRecord | undefined) : undefined;
        };
        const h264 = pickStream('h264');
        const direct = media?.video as AnyRecord | undefined;
        const capa = rawVideo.capa as AnyRecord | undefined;
        video = {
          masterUrl: h264?.masterUrl ?? pickStream('h265')?.masterUrl ?? pickStream('av1')?.masterUrl ?? null,
          duration: capa?.duration ?? direct?.duration ?? h264?.duration ?? null,
          width: direct?.width ?? h264?.width ?? null,
          height: direct?.height ?? h264?.height ?? null,
        };
      }
      return clone({ noteId, entry: note, video }) as AnyRecord | null;
    }
    if (siteId === 'wechat') {
      // 公众号把元信息挂在 window 全局上（部分模板在 cgiData 里）。
      // 只读取、只克隆纯字段：拿不到就返回 null，交给调用方降级 DOM。
      // 旧模板挂 cgiData，新版小绿书挂 cgiDataNew：两个都读，拿不到再降级 DOM。
      const cgi = (win.cgiData as AnyRecord | undefined) ?? (win.cgiDataNew as AnyRecord | undefined);
      const pictures =
        win.picture_page_info_list ??
        cgi?.picture_page_info_list ??
        null;
      return clone({
        msg_title: win.msg_title ?? null,
        msg_desc: win.msg_desc ?? null,
        msg_cdn_url: win.msg_cdn_url ?? null,
        nickname: win.nickname ?? null,
        author: win.author ?? null,
        // 不同模板分别挂 ct / oriCreateTime / create_time，按秒级时间戳统一收口。
        ct: win.ct ?? win.oriCreateTime ?? win.create_time ?? cgi?.ori_create_time ?? null,
        msg_link: win.msg_link ?? null,
        item_show_type: win.item_show_type ?? cgi?.item_show_type ?? null,
        picture_page_info_list: pictures,
      }) as AnyRecord | null;
    }
    if (siteId === 'bilibili') {
      const state = win.__INITIAL_STATE__ as AnyRecord | undefined;
      // 专栏/动态的发布时间只在 SPA 状态里（`detail.modules` 的 MODULE_TYPE_AUTHOR），
      // 只读一个秒级时间戳，绝不把整棵状态树克隆给隔离世界。
      let opusPubTs: unknown = null;
      const modules = (state?.detail as AnyRecord | undefined)?.modules;
      if (Array.isArray(modules)) {
        for (const module of modules) {
          const author = (module as AnyRecord | undefined)?.module_author as AnyRecord | undefined;
          if (author?.pub_ts) {
            opusPubTs = author.pub_ts;
            break;
          }
        }
      }
      // 老版专栏页把发布时间挂在 readInfo.publish_time。
      const readInfo = state?.readInfo as AnyRecord | undefined;
      const readPubTs = readInfo?.publish_time ?? readInfo?.publish_time_text ?? null;
      // 视频页（/video/BV*）只回传卡片与正文需要的纯字段，绝不克隆整棵 videoData。
      const videoData = state?.videoData as AnyRecord | undefined;
      let video: AnyRecord | null = null;
      if (videoData) {
        const owner = videoData.owner as AnyRecord | undefined;
        const dimension = videoData.dimension as AnyRecord | undefined;
        video = {
          bvid: videoData.bvid ?? null,
          title: videoData.title ?? null,
          pic: videoData.pic ?? null,
          desc: videoData.desc ?? null,
          pubdate: videoData.pubdate ?? null,
          duration: videoData.duration ?? null,
          width: dimension?.width ?? null,
          height: dimension?.height ?? null,
          author: owner?.name ?? null,
        };
      }
      return clone({
        opusPubTs,
        readPubTs,
        video,
      }) as AnyRecord | null;
    }
  } catch {
    return null;
  }
  return null;
}
