/**
 * 离线剪藏质量场景清单（单一事实源，供定向检查与 README 对照）。
 *
 * 所有条目的 offlineCheck 只代表「合成最小样本的自动检查」；
 * realWebCheck 恒为 pending-authorization，真站核对必须另走 real-network-authorized.json。
 */

export type CaptureQualityPlatform = 'x' | 'xiaohongshu' | 'common';

export interface CaptureQualityScenario {
  id: string;
  platform: CaptureQualityPlatform;
  title: string;
  testFile: string;
  /** 合成、去隐私化、无网络的最小样本说明。 */
  offlineSample: string;
  offlineCheck: 'automated-vitest';
  /** 实网状态与离线结果分离：未获授权前一律待核对。 */
  realWebCheck: 'pending-authorization';
  network: false;
  /** 相对现有 x / xiaohongshu / socialSnapshots / captureFlow 测试新增的覆盖重点。 */
  addedCoverage: string;
}

export const CAPTURE_QUALITY_SCENARIOS: readonly CaptureQualityScenario[] = [
  {
    id: 'x-single-multi-image',
    platform: 'x',
    title: '单帖多图',
    testFile: 'x.quality.test.ts',
    offlineSample: '合成 X 单帖：4 张配图 + 头像/表情/互动条/评论/侧栏噪音',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '四图 orig 顺序与去重、快照下载清单同序、载荷 cover/inline 角色与来源元数据',
  },
  {
    id: 'x-thread-truncation',
    platform: 'x',
    title: '长串与截断',
    testFile: 'x.quality.test.ts',
    offlineSample: '合成 X 同作者 31 条 + 他人回复，穿插多图与引用图',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '30 条上限截断与提示、混合媒体/引用顺序、快照 30 节完整且不含第 31 条与评论',
  },
  {
    id: 'x-quote-media-attribution',
    platform: 'x',
    title: '引用图文归属',
    testFile: 'x.quality.test.ts',
    offlineSample: '合成 X 主帖 2 图 + 引用推 2 图，含双方作者/时间/原帖链接',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '主帖与引用各两张图的文字/配图归属、引用块 Markdown、快照 DOM 分区与载荷同序',
  },
  {
    id: 'x-article-longform',
    platform: 'x',
    title: '长文章',
    testFile: 'x.quality.test.ts',
    offlineSample: '合成 X 长文章：封面、标题、列表、代码块（含媒体 URL 与 Copy 按钮）、行内图、引用图、噪音',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '标题不重复、代码缩进与媒体 URL 保护、引用配图归属、快照去噪与下载清单/载荷顺序',
  },
  {
    id: 'xhs-single-image',
    platform: 'xiaohongshu',
    title: '单图',
    testFile: 'xiaohongshu.quality.test.ts',
    offlineSample: '合成小红书单图笔记：主世界状态 + 活 DOM + 评论/推荐/登录噪音',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '单图封面与正文/作者/日期/标签、快照只留笔记主体、来源 URL 清洗与载荷一致',
  },
  {
    id: 'xhs-multi-image-order-missing',
    platform: 'xiaohongshu',
    title: '多图顺序与缺图',
    testFile: 'xiaohongshu.quality.test.ts',
    offlineSample: '合成小红书多图：WB_DFT/WB_PRV、缺图条目、重复图、水印参数；另含 DOM 乱序与空 src',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '主世界全图排序与缺图跳过、水印清理、快照竖排补齐、DOM 降级按 slide 索引保序',
  },
  {
    id: 'xhs-untitled',
    platform: 'xiaohongshu',
    title: '无标题',
    testFile: 'xiaohongshu.quality.test.ts',
    offlineSample: '合成小红书无标题笔记：仅有正文、作者、标签与一张图',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '标题按正文前 40 字兜底、正文/配图/快照完整、载荷来源标题同步兜底',
  },
  {
    id: 'xhs-video-dom-fallback',
    platform: 'xiaohongshu',
    title: '视频',
    testFile: 'xiaohongshu.quality.test.ts',
    offlineSample: '合成小红书视频笔记：无主世界状态，DOM 含 blob 播放直链与 poster',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: 'DOM 降级识别视频、blob 丢弃、poster 封面与 `<video data-ff-id>`、快照封面卡、视频载荷',
  },
  {
    id: 'xhs-login-restricted',
    platform: 'xiaohongshu',
    title: '登录受限',
    testFile: 'xiaohongshu.quality.test.ts',
    offlineSample: '合成小红书登录墙 + 上一篇笔记残留的主世界状态',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '登录提示、probe 提示、拒绝产出图片/快照、陈旧主世界状态不泄露',
  },
  {
    id: 'common-payload-contract',
    platform: 'common',
    title: '正文/作者/媒体顺序/快照一致性',
    testFile: 'common.quality.test.ts',
    offlineSample: 'X 四图单帖与小红书多图笔记的提取结果',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '跨平台统一检查正文/作者/媒体顺序、快照图片全在下载清单且载荷角色顺序正确',
  },
  {
    id: 'common-partial-success',
    platform: 'common',
    title: '部分成功',
    testFile: 'common.quality.test.ts',
    offlineSample: 'X / 小红书实际载荷 + 桌面端部分失败报告（accepted > 0 且 failed > 0）',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '部分成功判 saved、计数文案与失败明细保留、不走离线队列、不误报全失败',
  },
] as const;
