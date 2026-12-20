/**
 * 离线剪藏质量场景清单（单一事实源，供定向检查与 README 对照）。
 *
 * 所有条目的 offlineCheck 只代表「合成最小样本的自动检查」；
 * realWebCheck 恒为 pending-authorization，真站核对必须另走 real-network-authorized.json。
 */

export type CaptureQualityPlatform =
  | 'x'
  | 'xiaohongshu'
  | 'common'
  | 'sspai'
  | 'juejin'
  | 'csdn'
  | 'bilibili'
  | 'unsplash'
  | 'weibo'
  | 'zhihu'
  | 'wechat'
  | 'generic';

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
  {
    id: 'multisite-sspai-article',
    platform: 'sspai',
    title: '少数派长文',
    testFile: 'multisite.quality.test.ts',
    offlineSample: '合成少数派文章：img.ss__user__avatar 头像、懒加载正文图、充电卡片/评论/延伸阅读噪音',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '现网头像节点形态、日期/正文图提取、充电卡片与评论噪音隔离',
  },
  {
    id: 'multisite-juejin-article',
    platform: 'juejin',
    title: '掘金文章与代码块',
    testFile: 'multisite.quality.test.ts',
    offlineSample: '合成掘金文章：代码块折叠/复制 UI、签名配图、现网评论容器与文末操作条噪音',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '代码块语言与正文、jj-comment-list-container/action-bar 噪音隔离',
  },
  {
    id: 'multisite-csdn-article',
    platform: 'csdn',
    title: 'CSDN 官方博客布局',
    testFile: 'multisite.quality.test.ts',
    offlineSample: '合成 CSDN 官方博客布局：income-author 头像/时间、blockquote 标题、嵌套加粗、固定作者条与红包弹层',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '新版作者头像与时间提取、章节标题与加粗结构清洗、隐藏弹层噪音隔离',
  },
  {
    id: 'multisite-bilibili-video',
    platform: 'bilibili',
    title: 'B 站视频页',
    testFile: 'multisite.quality.test.ts',
    offlineSample: '合成 B 站视频页：主世界 video 字段、UP 主头像、播放器错误提示浮层与评论噪音',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '主世界元数据与封面、正文 Markdown 隔离播放器错误提示与评论噪音',
  },
  {
    id: 'multisite-bilibili-opus',
    platform: 'bilibili',
    title: 'B 站 opus 图文',
    testFile: 'multisite.quality.test.ts',
    offlineSample: '合成 B 站 opus：opus-detail 外壳与 opus-module-content 正文、标题/作者/话题/版权条/投币弹窗',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '正文只取内容容器，外壳文案与投币弹窗噪音隔离',
  },
  {
    id: 'multisite-unsplash-photo',
    platform: 'unsplash',
    title: 'Unsplash 照片',
    testFile: 'multisite.quality.test.ts',
    offlineSample: '合成 Unsplash 照片页：JSON-LD 摄影师、主图、头像与相关推荐噪音',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '单张主图升级、摄影师/头像提取、相关推荐隔离',
  },
  {
    id: 'multisite-weibo-video',
    platform: 'weibo',
    title: '微博移动端视频帖',
    testFile: 'multisite.quality.test.ts',
    offlineSample: '合成微博移动端：card-video/mwb-video 视频卡、h5 图标、短日期与评论噪音',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '视频卡识别与封面、h5 静态图标过滤、12-18 短日期解析',
  },
  {
    id: 'multisite-generic-blog',
    platform: 'generic',
    title: '通用技术博客',
    testFile: 'multisite.quality.test.ts',
    offlineSample: '合成通用技术博客：标题/摘要/代码块与页头页脚图标噪音',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '标题干净、段落与代码块顺序稳定、站点图标不进正文 Markdown',
  },
  {
    id: 'multisite-zhihu-question',
    platform: 'zhihu',
    title: '知乎问题页',
    testFile: 'multisite.quality.test.ts',
    offlineSample: '合成知乎新布局问题页：通知前缀标题、零宽作者字符、懒加载原图与评论噪音',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '标题通知前缀剥离、作者零宽字符清理、原图升级与评论区隔离',
  },
  {
    id: 'multisite-wechat-article',
    platform: 'wechat',
    title: '微信公众号长文',
    testFile: 'multisite.quality.test.ts',
    offlineSample: '合成公众号长文：懒加载正文图、底部广告/工具栏与摘要 URL 噪音',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '摘要剥离图片/链接 URL，元信息/懒加载图与正文提取',
  },
  {
    id: 'multisite-youtube-video',
    platform: 'generic',
    title: 'YouTube 视频页（通用路径边界）',
    testFile: 'multisite.quality.test.ts',
    offlineSample: '合成 YouTube 视频页：JSON-LD VideoObject、author span、无文字简介、iframe 播放器',
    offlineCheck: 'automated-vitest',
    realWebCheck: 'pending-authorization',
    network: false,
    addedCoverage: '通用路径保留标题/作者/日期元数据且不崩溃；无简介时正文为空属已知边界',
  },
] as const;
