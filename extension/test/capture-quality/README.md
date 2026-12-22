# 剪藏质量离线样本库（X / 小红书 / 多站点 / 首批 17 站与特殊工况，含 main 第二批合并回归）

基线：`bfdab58`（2026-12-18 首阶段 X / 小红书）。2026-12-23 扩展首批 17 个公开站点（4 大类）与特殊工况，并合入 `origin/main` 第二批站点与最新提取元数据改动（`github.ts`/`githubUrl.ts` 统一 GitHub 适配器、知乎页内按钮、Pinterest、关键词/话题/作者/引用与阅读器信息样式）。覆盖 Fullfold 浏览器扩展的 X、小红书、少数派、掘金、CSDN、B 站（视频与 opus）、Unsplash、微博、知乎、微信公众号、YouTube 通用路径，以及 data.nlr.gov、arXiv（`/abs/` 与 `/html/`）、Nature、维基百科、GitHub（复用 main `githubSiteAdapter`）、MDN、Substack、Medium、21st.dev。样本均为合成、去隐私化最小 DOM / 主世界状态；离线自动检查在 jsdom 中运行，真扩展入口联调在隔离 headless Chromium 中经本地样本服务器进入隔离桥与临时图库，网页快照布局对照在 headless Chromium 中同视口比较原页与快照。三条验证线及独立布局门禁都不访问真实站点、不读取真实账户、不把截图或私人数据写入 git。

## 三条验证线与快照布局硬门禁

| 验证线 | 含义 | 入口 | 当前状态（2026-12-23） |
|---|---|---|---|
| 离线自动检查 | 合成最小样本 + Vitest 断言，覆盖正文、作者、媒体顺序、快照、特殊工况与载荷 | `./test/capture-quality/run.sh`（等价 `./node_modules/.bin/vitest run test/capture-quality`，随 `npm test` / `check.py --dev` 运行） | 8 文件 / 54 用例全通过；`vitest run --maxWorkers=4` 全量 88 文件通过、1 文件跳过（1009 用例通过、1 跳过） |
| 网页快照布局硬门禁（独立脚本） | headless Chromium 同视口比较「原网页 vs 网页快照」的 `body` 宽度、主容器宽度/居中偏移，并校验 print 样式不泄漏到屏幕态 | `node test/capture-quality/snapshot-layout.mjs`（需 Node.js ≥ 22 内置 WebSocket；本机 Windows Chrome 已实跑 3/3；不随 `--dev` 默认运行） | 3/3 通过，Δbody/Δmain/Δcenter 均为 0px；无浏览器/缺 Node 条件时退出码 2；启动失败与 `finally` 清理浏览器子进程 |
| 真扩展入口本地样本链路 | 当前工作树真实扩展构建 + popup 主按钮 + 后台保存任务 + 隔离桥与临时图库；页面与图片由本地服务器提供 | `node --experimental-strip-types extension/test/capture-quality/real-entry.e2e.mjs`（macOS `sandbox-exec` 隔离路径，在仓库根执行） | 2026-12-20 基线 10/10 通过；本轮未改 X / 小红书提取且 Windows 主机无 `sandbox-exec` / 未构建 dist 与桥，未重跑，**不是实网核对** |
| 实网核对 | 真站样本；必须先在授权清单登记授权与隐私复核，单独执行 | `real-network-authorized.json`（离线测试不读取、不执行） | `enabled: false`、`samples: []`，已执行 0 个；清单仅保留 `pendingMinimalSamples` |

`scenarios.ts` 中每个场景都显式标记 `offlineCheck: 'automated-vitest'`、`realWebCheck: 'pending-authorization'`、`network: false`。任何本地样本通过都不代表真站当前 DOM、图片 CDN 或登录状态已核对，真站结果不得混入离线或本地链路结论。

## 首批 17 站覆盖对照

| 类别 | 站点 | 覆盖场景 ID | 样本 / 测试文件 |
|---|---|---|---|
| 科研 / 数据 / 政府门户 | `data.nlr.gov/submissions/45` | `public-nlr-submission`、`special-print-stylesheet`、`special-long-table-carousel` | `public-research-fixtures.ts` / `public-research.quality.test.ts`、`special-fixtures.ts` / `special.quality.test.ts` |
| 科研 / 数据 / 政府门户 | arXiv | `public-arxiv-paper` | 同上 |
| 科研 / 数据 / 政府门户 | Nature | `public-nature-article` | 同上 |
| 科研 / 数据 / 政府门户 | 维基百科 | `public-wikipedia-article` | 同上 |
| 中文高频内容站 | 微信公众号 | `multisite-wechat-article`、`special-hotlink-partial-failure` | `multisite-fixtures.ts` / `multisite.quality.test.ts`、`special.quality.test.ts` |
| 中文高频内容站 | 小红书 | `xhs-single-image`、`xhs-multi-image-order-missing`、`xhs-untitled`、`xhs-video-dom-fallback`、`xhs-login-restricted` | `xhs-fixtures.ts` / `xiaohongshu.quality.test.ts` |
| 中文高频内容站 | 知乎 | `multisite-zhihu-question`、`special-zhihu-login-restricted` | `multisite.quality.test.ts`、`special.quality.test.ts` |
| 中文高频内容站 | B 站 | `multisite-bilibili-video`、`multisite-bilibili-opus` | `multisite.quality.test.ts` |
| 中文高频内容站 | 少数派 | `multisite-sspai-article` | `multisite.quality.test.ts` |
| 中文高频内容站 | 掘金 | `multisite-juejin-article` | `multisite.quality.test.ts` |
| 技术 / 海外 / 灵感图库 | X | `x-single-multi-image`、`x-thread-truncation`、`x-quote-media-attribution`、`x-article-longform` | `x-fixtures.ts` / `x.quality.test.ts` |
| 技术 / 海外 / 灵感图库 | GitHub | `public-github-readme` | 复用 main `multisite2-fixtures.ts` / `public-publishing.quality.test.ts`（`githubSiteAdapter` 单一真相源） |
| 技术 / 海外 / 灵感图库 | MDN | `public-mdn-doc` | 同上 |
| 技术 / 海外 / 灵感图库 | Substack | `public-substack-post`、`special-chrome-translate` | 同上、`special.quality.test.ts` |
| 技术 / 海外 / 灵感图库 | Medium | `public-medium-story` | 同上 |
| 技术 / 海外 / 灵感图库 | 21st.dev | `public-21st-component` | 同上 |
| 技术 / 海外 / 灵感图库 | Unsplash | `multisite-unsplash-photo` | `multisite.quality.test.ts` |

## 2026-12-23 新增场景（9 公开站 + 5 特殊工况）

| 场景 ID | 平台 | 离线样本 | 离线检查重点 |
|---|---|---|---|
| `public-nlr-submission` | data.nlr.gov | 合成提交页：screen/print 样式、表格、关键词、DOI、两图 | 标题/作者/日期、表格行/关键词/DOI 正文完整、推荐与评论隔离、print 规则只进 `@media print` |
| `public-arxiv-paper` | arXiv | 双布局：真实 `/abs/` DOM（`#abs-outer`/`.metatable`/`blockquote.abstract` + `citation_*` meta）与 `/html/` ar5iv `.ltx_document` | `/abs/` 优先与 `/html/` 均支持；多作者（含 meta content 兜底）/日期/摘要、Comments/Subjects/DOI、表格与代码缩进、导航与转换提示隔离 |
| `public-nature-article` | Nature | 合成论文页：作者/时间 DOM 与仅 `citation_*` meta 兜底两种形态、摘要/图表/代码、References/Cite DOI | 多作者/日期（含 meta content/日期兜底）、正文/表格/代码缩进、DOI 引用、分享/侧栏/页脚隔离 |
| `public-wikipedia-article` | 维基百科 | 合成 Vector 2022 条目页：信息框、正文、图/表/代码、参考 DOI、编辑链接/导航框；另含畸形 `%` 编码 URL | 标题/修改日期（含 meta/lastmod 兜底）、正文与参考 DOI、编辑链接/导航框/分类/侧栏/页脚隔离；畸形 URL 返回 null 且 `findAdapter` 不抛错 |
| `public-github-readme` | GitHub | 复用 main `multisite2-fixtures.ts`：仓库 README（`fullfold-demo`）+ Issue 讨论 | 单一 `githubSiteAdapter`/`githubUrl` 路由（保留词与路由边界由 `sites.test.ts` 锁定）、README 正文顺序/表格/图片、Issue 主帖/评论、站点外壳隔离 |
| `public-mdn-doc` | MDN | 合成 Fetch API 文档：规范/示例/表格/图片与页头/侧栏/翻页噪音 | 正文与代码/表格/图片完整、页头/侧栏/翻页/页脚隔离 |
| `public-substack-post` | Substack | 合成通讯文章：正文/图/代码/引用/表格与订阅组件/评论 | 正文与媒体顺序、代码缩进、订阅/评论/页脚隔离 |
| `public-medium-story` | Medium | 合成 Medium 长文：富文本/图/代码/表格与分享/相关推荐/站点头 | 富文本与代码/表格/图片、分享/相关推荐/站点头隔离 |
| `public-21st-component` | 21st.dev | 合成组件详情：描述/标签/预览/代码/安装/提示与站点侧栏/相关推荐，含可选第三段 variant 路径 | 描述与关键词保留、预览/代码/安装/提示完整、`/community/components/<author>/<slug>[/<variant>]` 路由、侧栏/相关推荐/头像隔离 |
| `special-chrome-translate` | Substack / 通用 | 已翻译 DOM：`html.translated-ltr`、`<font>` 壳、flex 内 `<br>`、译文标题/代码 | 译文标题/段落/代码缩进不重复不丢句、font 壳与评论噪音隔离（适配器与通用路径） |
| `special-print-stylesheet` | data.nlr.gov / 通用 | `style media=print`、`@media print`、`link media=print` 与屏幕样式 | print 规则全部包进 `@media print` 或保留 link `media="print"`、屏幕顶层不压窄、jsdom 不烘焙 print 底色 |
| `special-long-table-carousel` | data.nlr.gov | 30 行数据表 + 5 张轮播原图 + 缩略图/控制条/评论 | 30 行表格顺序完整、5 张轮播原图顺序准确、缩略图/控制条/评论隔离 |
| `special-zhihu-login-restricted` | 知乎 | 知乎登录墙：登录弹窗/侧栏插图 + 无正文 | probe、内容脚本提取与页内一键按钮（`runInlineExtraction`）都给出明确登录提示、不产出正文/图片/快照 |
| `special-hotlink-partial-failure` | 微信公众号 | 防盗链多图页 + 本地 mock fetch 403（不联网）贯通 `enrichPayloadWithImageBytes` → 部分失败报告（accepted=2, failed=1, 403） | Referer 与 `tp=webp` 降级候选、真实图像抓取链路本地 403、部分成功判 saved、逐项失败原因与重试集合清晰 |

## 原有 X / 小红书场景矩阵

| 场景 ID | 平台 | 最小样本 | 离线检查重点 | 实网核对 |
|---|---|---|---|---|
| `x-single-multi-image` | X | 单帖 4 图 + 头像/表情/互动条/评论/侧栏 | 原图升级与 4 图顺序、正文/作者/时间、去噪快照、下载清单同序、载荷 cover→inline | 待授权 |
| `x-thread-truncation` | X | 同作者 31 条 + 他人回复，穿插多图与引用图 | 30 条截断提示与编号、混合媒体/引用顺序、快照 30 节且不含第 31 条/评论、载荷顺序 | 待授权 |
| `x-quote-media-attribution` | X | 主帖 2 图 + 引用推 2 图 | 主/引文字与配图归属、引用作者/时间/原帖链接、快照 DOM 分区、载荷顺序 | 待授权 |
| `x-article-longform` | X | 长文章：封面/标题/列表/代码块/行内图/引用图/噪音 | 元数据 title 与可见唯一 h1 分离、正文不重复标题、代码缩进与媒体 URL 保护、引用图归属、快照去噪与下载清单/载荷 | 待授权 |
| `xhs-single-image` | 小红书 | 单图 + 主世界状态 + 评论/推荐/登录噪音 | 正文/作者/日期/标签、单图封面与快照、来源 URL 清洗、载荷 | 待授权 |
| `xhs-multi-image-order-missing` | 小红书 | 多图：WB_DFT/WB_PRV、缺图、重复、水印参数；另含 DOM 乱序与空 src | 排序/去重/跳过缺图/清水印参数、快照竖排补齐、DOM 降级按 slide 索引保序、载荷 | 待授权 |
| `xhs-untitled` | 小红书 | 无标题，仅正文/作者/标签/单图 | 标题按正文前 40 字兜底、正文配图与快照完整、载荷来源标题同步 | 待授权 |
| `xhs-video-dom-fallback` | 小红书 | 无主世界状态的视频笔记：blob 直链 + poster | DOM 降级识别视频、blob 丢弃、poster 封面、`<video data-ff-id>`、快照封面卡、视频载荷 | 待授权 |
| `xhs-login-restricted` | 小红书 | 登录墙 + 上一篇笔记残留主世界状态 | 登录提示、probe 提示、不产出图片/快照、不泄露陈旧状态 | 待授权 |
| `common-payload-contract` | 共同 | X 四图单帖 + 小红书多图笔记 | 正文/作者/媒体顺序一致、快照图片全在下载清单、载荷角色与来源元数据 | 待授权 |
| `common-partial-success` | 共同 | 两平台实际载荷 + `accepted > 0` 且 `failed > 0` 的入库报告 | 部分成功判 `saved`、计数文案、失败明细保留、不走离线队列 | 待授权 |

## 文件

- `scenarios.ts`：场景清单与状态（单一事实源）。
- `x-fixtures.ts` / `xhs-fixtures.ts`：去隐私化最小样本与导出预期值。
- `helpers.ts`：加载 DOM、提取、Markdown/快照图片顺序等共用断言。
- `x.quality.test.ts`：X 四个场景。
- `xiaohongshu.quality.test.ts`：小红书五个场景。
- `common.quality.test.ts`：清单/实网隔离、共同载荷与快照契约、部分成功。
- `real-entry.e2e.mjs`：真扩展入口本地样本联调脚本（隔离 headless Chromium + 隔离桥/临时图库；落盘证据保留每场景真实 `item.json`、输出哈希与隐私审计）。
- `privacy-identifiers.mjs` / `privacy-identifiers.quality.test.ts`：从运行环境与工作树路径动态提取本机用户标识（安全小写与字面匹配，不硬编码用户名），覆盖落盘 `item.json` 与证据文本两处隐私检测的离线合成检查。
- `real-network-authorized.json`：实网样本授权清单（当前 `enabled: false`、`samples: []`；含核对结论与最小待授权样本需求）。
- `run.sh`：只跑本目录离线定向检查的脚本。
- `multisite-fixtures.ts`：多站点去隐私化最小离线样本库（结构/类名/懒加载字段/主世界状态/噪音来自真实采样，文本与链接全部为 alice/bob/example 占位）。
- `multisite2-fixtures.ts`：第 5 批 5 站（GitHub 仓库/Issue、Pinterest 单图卡片/详情、B 站视频、微信公众号文章、知乎专栏/回答）去隐私化最小样本；`multisite2Exams.test.ts` 承载三道黑盒考卷，`multisite2.test.ts` 覆盖 5 站页内按钮与定向提取。
- `multisite.quality.test.ts`：多站点离线断言（少数派 / 掘金 / CSDN / B 站视频与 opus / Unsplash / 微博 / 通用技术博客 / 知乎 / 微信公众号 / YouTube 通用路径）。
- `live-urls.json`：公开可访问的实网复跑网址清单（不含 Cookie、Token、私人协作域名或私人账号凭据）。
- `run-live-urls.mjs`：一键抓取公开清单 → 提取体检（默认）/ 推送隔离 Fullfold Dev 库（`--push-dev`）。

## 重跑定向检查

```bash
cd extension
npm ci   # 仅首次缺少 extension/node_modules 时需要
./test/capture-quality/run.sh
# 等价命令：./node_modules/.bin/vitest run test/capture-quality
```

不修改 `package.json`（属于版本/脚本文件），因此不新增 npm script；脚本只调用现有 Vitest。

## 多站点离线样本库与公开网址一键复跑

### 平时离线回归（不联网，随 npm test / CI 自动跑）

```bash
cd extension
./test/capture-quality/run.sh
# 只看多站点样本：
./node_modules/.bin/vitest run test/capture-quality/multisite.quality.test.ts
```

多站点离线样本场景（`scenarios.ts` 同样登记，`offlineCheck: automated-vitest`、`network: false`）：

| 场景 ID | 平台 | 离线检查重点 |
|---|---|---|
| `multisite-sspai-article` | 少数派 | 现网 `img.ss__user__avatar` 头像、日期与懒加载正文图；充电卡片/评论/延伸阅读隔离 |
| `multisite-juejin-article` | 掘金 | 代码块语言与正文；现网 `jj-comment-list-container` 评论容器、`action-bar` 操作条与弹窗隔离 |
| `multisite-csdn-article` | CSDN | `income-author` 头像/时间；章节标题引用壳与嵌套加粗清洗；固定作者条与红包弹层过滤 |
| `multisite-bilibili-video` | B 站 | 主世界 `video` 元数据、封面/简介；播放器错误提示浮层与评论噪音不进正文 Markdown |
| `multisite-bilibili-opus` | B 站 | opus 正文只取 `.opus-module-content`；外壳标题/作者/话题/版权条与投币弹窗隔离 |
| `multisite-unsplash-photo` | Unsplash | 单张主图升级、摄影师/头像提取、相关推荐隔离（无快照） |
| `multisite-weibo-video` | 微博 | `card-video`/`mwb-video` 视频卡识别、`h5.sinaimg.cn` 静态图标过滤、`12-18` 短日期解析 |
| `multisite-generic-blog` | 通用 | 标题干净、段落与代码块顺序；页头页脚站点图标不进正文 Markdown |
| `multisite-zhihu-question` | 知乎 | 标题通知前缀剥离、作者零宽字符清理、懒加载原图升级与评论区隔离 |
| `multisite-wechat-article` | 微信公众号 | 元信息/懒加载图与正文；摘要剥离图片/链接 URL |
| `multisite-youtube-video` | 通用（YouTube） | 通用路径保留标题/作者/日期且不崩溃；无文字简介时正文为空属已知边界 |

## 文件

- `scenarios.ts`：场景清单与状态（单一事实源）。
- `x-fixtures.ts` / `xhs-fixtures.ts`、`multisite-fixtures.ts`：X / 小红书 / 既有 11 个多站点场景的去隐私化最小样本与导出预期值。
- `public-research-fixtures.ts` / `public-publishing-fixtures.ts`：首批公开站点的去隐私化最小样本（data.nlr.gov、arXiv `/abs/` 与 `/html/`、Nature、维基百科、MDN、Substack、Medium、21st.dev；GitHub 复用 main `multisite2-fixtures.ts` 与 `githubSiteAdapter`，不再维护重复 GitHub 夹具）。
- `special-fixtures.ts`：4 类特殊工况（Chrome 翻译后 DOM、print 样式页、长表格 + 多图轮播、知乎登录墙、微信防盗链图与部分失败）的离线样本。
- `helpers.ts`：加载 DOM、提取、Markdown/快照图片顺序等共用断言。
- `x.quality.test.ts` / `xiaohongshu.quality.test.ts`：X 四场景 / 小红书五场景。
- `common.quality.test.ts`：清单/实网隔离、共同载荷与快照契约、部分成功。
- `multisite.quality.test.ts`：既有通用多站点离线断言。
- `public-research.quality.test.ts` / `public-publishing.quality.test.ts`：首批公开站点的离线断言（9 个独立夹具站 + 复用 main GitHub 仓库/Issue 夹具）。
- `special.quality.test.ts`：特殊工况离线断言（含 `snapshot.ts` print 兜底泄漏回归）。
- `layout-fixtures.mjs`：快照布局对照用例（自包含原页 HTML，本地资源）。
- `snapshot-layout.mjs`：headless Chromium 同视口布局度量对照脚本（独立硬门禁，不随 `--dev` 默认运行）。
- `real-entry.e2e.mjs`：真扩展入口本地样本联调脚本（macOS 隔离 headless Chromium + 隔离桥/临时图库；落盘证据保留每场景真实 `item.json`、输出哈希与隐私审计）。
- `privacy-identifiers.mjs` / `privacy-identifiers.quality.test.ts`：运行环境与工作树路径隐私检测的离线合成检查。
- `real-network-authorized.json`：实网样本授权清单（`enabled: false`、`samples: []`；登记首批站点与特殊工况的最小待授权画像，注明 live-urls 中 Substack/Medium/21st 仅 smoke-only 不代表适配器覆盖）。
- `run.sh`：只跑本目录离线定向检查的脚本（自动纳入本目录所有 `*.test.ts`）。
- `live-urls.json`：公开可访问的实网复跑网址清单（新增站点公开 URL；Substack/Medium/21st 显式标注 `smokeOnly: true`/`adapterCoverage: false` 仅首页冒烟，不冒充分篇适配器覆盖；不含 Cookie、Token、私人协作域名或账号凭据）。
- `run-live-urls.mjs`：一键抓取公开清单 → 提取体检（默认）/ 推送隔离 Fullfold Dev 库（`--push-dev`）。

## 重跑离线定向检查

```bash
cd extension
npm ci   # 仅首次缺少 extension/node_modules 时需要
./test/capture-quality/run.sh
# 等价命令：./node_modules/.bin/vitest run test/capture-quality
# 单跑新站 / 特殊工况：
./node_modules/.bin/vitest run test/capture-quality/public-research.quality.test.ts
./node_modules/.bin/vitest run test/capture-quality/public-publishing.quality.test.ts
./node_modules/.bin/vitest run test/capture-quality/special.quality.test.ts
```

不修改 `package.json`（属于版本/脚本文件），因此不新增 npm script；脚本只调用现有 Vitest。离线检查不联网、不读取 Cookie/真实账户。

## 网页快照真浏览器布局度量对照（硬门禁，独立脚本）

```bash
cd extension
node test/capture-quality/snapshot-layout.mjs
# 指定浏览器（可选）：
FULLFOLD_CHROME="C:/Program Files/Google/Chrome/Application/chrome.exe" \
  node test/capture-quality/snapshot-layout.mjs
# 报告 JSON 写到仓库外临时目录（可选）：
node test/capture-quality/snapshot-layout.mjs --json "$TEMP/fullfold-snapshot-layout.json"
```

- **浏览器发现**：优先 `FULLFOLD_CHROME`（显式指定但路径不存在会直接报环境缺失）；亦支持 `CHROME_PATH` / `PUPPETEER_EXECUTABLE_PATH` / `EDGE_PATH` / `CHROMIUM_PATH`，以及 Windows 的 `Program Files`、`LOCALAPPDATA` 常见 Chrome / Edge / Chromium 路径、macOS 应用路径与 Linux `PATH` 中的可执行文件。
- **退出码**：`0` 全部通过；`1` 布局/print 泄漏断言失败；`2` 环境缺失（找不到浏览器、`FULLFOLD_CHROME` 路径不存在、缺少 `node_modules` 或无法加载 `src/lib/snapshot.ts`），绝不返回假绿。
- **隔离与离线**：脚本用 Vite SSR 加载当前工作树 `src/lib/snapshot.ts` 在 jsdom 中生成本地夹具快照，本地 `127.0.0.1` 随机端口同时提供原页、快照与 1×1 占位图；Chrome 以 `--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1` 阻断外网。临时 profile 与 Vite 缓存在系统临时目录，运行后清理。
- **度量口径**：同一 headless Chromium 视口 `1280×900`、DPS 1，用 `getBoundingClientRect` 读取 `body` 宽度、主容器宽度与相对 `body` 中心的居中偏移；容差 ±2px。print 夹具额外校验屏幕态标记色保持 `rgb(16, 185, 129)`（不能被 print 的 `rgb(220, 38, 38)` 覆盖），且 `body`/主栏宽度不等于 print 签名 `680px` / `480px`。
- **当前用例与实跑结果（2026-12-23，本机 Windows Chrome `C:\Program Files\Google\Chrome\Application\chrome.exe`）**：
  - `print-stylesheet`（data.nlr.gov 打印压窄复现）：原页/快照均 `body=1280`、`main=860`、`center=-142`、`marker=rgb(16, 185, 129)`，Δ 均为 0px，通过；
  - `long-table-carousel`：原页/快照均 `body=1280`、`main=860`、`center=-132`，Δ 均为 0px，通过；
  - `chrome-translate`：原页/快照均 `body=1280`、`main=760`、`center=-122`，Δ 均为 0px，通过；
  - 合计 **3/3 通过，退出码 0**；`FULLFOLD_CHROME=/no/such/chrome` 实测退出码 2 且未执行对照。该脚本不默认接入 `npm test` / `check.py --dev`，避免拖慢日常快检；发版前或改动 `snapshot.ts` 时按需执行。

## 新增站点适配器与特殊工况实现

- `crates` 未改动；仅扩展侧新增/扩展 `extension/src/lib/sites/`：
  - `researchSites.ts`：`data.nlr.gov`、arXiv（`/abs/` 优先 + `/html/`）、Nature、维基百科；严格按 URL 内容页匹配，支持多作者（`authorFromDoc` / `collectAuthorNames` / `collectMetaContents` 读取 meta `content`）、日期/摘要/DOI/表格/代码/图与快照噪音隔离；arXiv `/abs/` 保留 Comments/Subjects/DOI 并剥离 Title:/Abstract: 描述标签；维基百科 `decodeURIComponent` 异常安全返回 null。
  - `devSites.ts`：仅 MDN 与 21st.dev（移除重复 GitHub 适配器，GitHub 统一使用 main `github.ts`/`githubUrl.ts`）；保留组件描述与关键词（把被 Defuddle 误判为落地页 hero 的摘要区改成中性容器）、代码/安装命令/预览，隔离站点外壳；21st.dev 支持可选第三段 variant 路径。
  - `publishingSites.ts`：Substack、Medium；保留正文/图/代码/表格/引用，隔离订阅组件、评论、分享条、相关推荐。
  - `articleSite.ts`：新增可选 `authorFromDoc`、`titleFromDoc`、`collectAuthorNames`、`collectMetaContents` 辅助，不改变既有站点默认行为。
  - `zhihu.ts` / `inlineExtract.ts`：无正文且命中登录弹窗/提示时，probe、内容提取与页内按钮提取均给出明确登录提示并拒绝产出正文/图片/快照；中英文案已同步 `public/_locales/`，6 条新增文案说明均为站点特定描述（非泛化占位）。
  - `snapshot.ts`：`baseStyleFallback` 在无 `matchMedia` 的环境（jsdom）跳过计算样式兜底，避免把 print 规则误当屏幕底色烘焙进快照；真实浏览器行为不变，`special.quality.test.ts` 通过注入假 `matchMedia` 锁定真实浏览器分支。
- 载荷限额真相源未改动；本轮未改弹窗 UI、未升扩展版本基线。

## 一键跑公开网址清单（抓取 → 提取体检）

会通过 `ego-browser` 逐个打开 `live-urls.json` 的公开页面，把活页 DOM 写到系统临时目录（仓库外），再调用 `test/testset.real.test.ts` 产出每站 `baseline/result.json` 与 `baseline/content.md`，最后写出 `report.md` 与 `summary.json`：

```bash
cd extension
node test/capture-quality/run-live-urls.mjs
# 单条复跑：
node test/capture-quality/run-live-urls.mjs --only nlr-submission-print
# 指定仓库外输出目录：
node test/capture-quality/run-live-urls.mjs --out "$TEMP/fullfold-live-check"
```

- 2026-12-23 清单新增：`nlr-submission-print`、`arxiv-paper`、`nature-article`、`wikipedia-article`、`github-readme`、`mdn-doc`，以及显式 `smokeOnly: true`/`adapterCoverage: false` 的 `substack-home-smoke`、`medium-about-smoke`、`21st-home-smoke`（首页可达性冒烟，不验证单篇/组件适配器，待授权公开样本后替换）；仅公开 URL，不含 Cookie/Token/私人链接。
- 遇到验证码、登录墙或反爬提示会标记 `skipped-gated` 并继续下一条，**不点击、不绕过、不等待验证**。
- 输出目录默认是系统临时目录且强制位于仓库外，验收后可直接删除；不要把真实抓取产物提交进 git。
- 小红书笔记详情需要短时效分享参数、Pinterest 首屏常跳登录页、飞书公开文档通常需登录且属门禁私有协作域名，均未收录公开清单（见 `live-urls.json.omitted`）；Chrome 网页翻译与登录受限/防盗链失败态依赖本机状态或可控失败，也不写入公开清单，改由离线样本与布局脚本覆盖。

## 一键推送到隔离 Fullfold Dev 库（可选）

在提取体检之外，把提取出的真实文章载荷批量 `POST` 到隔离的 Fullfold Dev 桥（只允许 `47810–47819`，拒绝正式版 `47800–47809`；令牌只从环境变量/参数读取，不落盘、不打印；不读写真实设置目录）：

```bash
cd extension
FULLFOLD_DEV_BRIDGE_PORT=47810 \
FULLFOLD_DEV_BRIDGE_TOKEN='<从 Fullfold Dev 设置里取得的一次性配对令牌>' \
  node test/capture-quality/run-live-urls.mjs --push-dev
```

也可用 `--dev-port 47810 --dev-token ...` 传入；同样支持 `--only` / `--out`。推送结果会追加写到同一份 `report.md` / `summary.json`，随后在 Fullfold Dev 中直接打开条目肉眼验收排版。

## 真扩展入口本地样本联调（非实网）

这条线用于回答“从用户真实剪藏入口进去，期望能否落到图库落盘证据”，不替代实网核对。2026-12-20 记录：10/10 通过（X 长文章快照 `Copy` 已知缺口已于 v9 快照清洗修复）。本轮首批 17 站与特殊工况**未新增**到该脚本的本地真入口场景（脚本当前聚焦 X / 小红书两站真实构建链路，且依赖 macOS `sandbox-exec`）。

### 前置与运行

```bash
# 仓库根目录；以下是构建步骤，已构建可跳过
(cd extension && npm ci && npm run build)
cargo build --example bridge_harness --manifest-path crates/bridge/Cargo.toml --locked

# 后台运行，无窗口；默认证据写入 .skill-work/real-entry-e2e/evidence
node --experimental-strip-types extension/test/capture-quality/real-entry.e2e.mjs
```

可用环境变量覆盖输入输出：`FULLFOLD_REAL_ENTRY_EVIDENCE`（证据目录）、`FULLFOLD_REAL_ENTRY_HARNESS`（`bridge_harness` 路径）、`FULLFOLD_REAL_ENTRY_EXT`（扩展构建目录）、`FULLFOLD_CHROME`（Chrome 路径）、`FULLFOLD_REAL_ENTRY_DEV_PORT`（优先使用的隔离 Dev 端口，默认 `47810`，占用时自动在 `47810–47819` 选空闲端口）。脚本退出码为 0 仅当全部场景通过；已知产品缺口记为 `failed-known-gap`，当前基线以非 0 退出并在 `summary.json.knownGaps` 单独列出，不会混进通过计数；任一场失败或未跑完也会写出 `summary.json` 以便复核。

### 哪些是真实链路，哪些是本地产物

- **真实链路**：`extension/dist` 构建产物（`chrome-extension://.../popup.html`、`background.js`、`extract-page.js`）经 CDP `Extensions.loadUnpacked` 装载；脚本点击 popup 主按钮触发连接请求并由 `bridge_harness` 批准配对，再点保存触发后台 save-task、页面提取、图片字节读取、桥投递；当前工作树 Rust 桥与核心库把结果写入临时图库的 `item.json`、`files/content.md`、`files/snapshot.html`、`files/inline/*.png`、`files/videos/v1.png`、`video.json`；场景断言直接读这些落盘文件与 popup 实际提示。
- **本地合成**：页面内容来自 `x-fixtures.ts` / `xhs-fixtures.ts` 的去隐私化样本，由 `127.0.0.1:5177` 本地服务器提供；Chrome 用 `--host-resolver-rules` 把 `x.com`、`pbs.twimg.com`、`abs.twimg.com`、`www.xiaohongshu.com` 映射到本机并改写图片 URL；图片是确定性 8×8 PNG，便于核对哈希与顺序；小红书样本注入主世界 `__INITIAL_STATE__` 以覆盖真实 `readMainWorldState` 分支，本地样本 URL 去掉 token 类查询参数，落盘 `item.json` 不带任何 token 字段。
- **隔离与边界**：Chrome 与 `bridge_harness` 都由 `sandbox-exec` 限制只能访问本地回环端口（扩展只探测所选 Dev 端口 `47810–47819` 上的临时转发器 → 随机端口隔离桥；样本服务器 `5177`）；`bridge_harness` 使用独立临时 HOME/APPDATA/LOCALAPPDATA/XDG、`FULLFOLD_BRIDGE_EDITION=dev`、一次性配对码与临时图库；不接触正式桥 `47800–47809`、真实图库、V9 工作树或外网；配对令牌在证据中脱敏，不写入 git。
- **没有覆盖**：真实站点 DNS/TLS、CDN 防盗链与 UA/Cookie、登录态、当前线上 DOM 变化、真实用户桌面端 GPUI 界面或系统选文件夹；小红书本地图片 hosted 在 `127.0.0.1` 而非 `xhscdn`，因此水印参数清洗只在离线用例覆盖，真链条目只覆盖排序、去重与跳过缺图。部分成功里的第 4 张图由本地服务器返回 404 模拟，覆盖扩展抓取失败 + 核心兜底请求失败后的反馈与入库结果。

### 逐场景结果（2026-12-18 CST，9 通过 + 1 已知缺口；2026-12-20 v9 清洗后 10/10）

脚本入口记录与每个场景的完整断言见 `.skill-work/real-entry-e2e/evidence/summary.json`、`run.log` 及 `<场景ID>/`。以下保留 2026-12-18 本轮定向结果记录（本轮只定向跑受影响的 X 离线用例，未重跑原 14 项）：

| 场景 ID | 计划 | 本次真扩展入口落盘与反馈证据 |
|---|---|---|
| `x-single-multi-image` | 真实入口单个样本 | 通过：标题/作者/时间/来源 URL 与 `item.json` 一致；4 张内联图按规范顺序落盘，`content.md` 与 `snapshot.html` 顺序一致，封面为首图；popup `已保存文章`、`新增 1，图片 4，已写入 Fullfold。` |
| `x-thread-truncation` | 真实入口单个样本 | 通过：快照 30 个分节，含第 30 条标记、无第 31 条与评论噪音；截断提示存在；5 张图按序落盘与引用；popup 计数 5。 |
| `x-quote-media-attribution` | 真实入口单个样本 | 通过：`content.md` 保留引用头 `> **引用 Bob (@bob)** · 2026-12-05 · [查看原帖](...)`；DOM 校验快照 `article[data-testid="tweet"]` 主帖正文块仅含主帖 2 图，`[data-testid="quoteTweet"]` 引用块及其 `tweetPhoto` 仅含引用 2 图且持有引用正文/作者，不只查全局顺序；popup 计数 4。 |
| `x-article-longform` | 真实入口单个样本 | **失败（已知产品缺口，`failed-known-gap`）**：元数据 `item.json.title`、可见唯一 `h1` 与 `<head><title>` 已分开断言；代码围栏/`NotAnImage` URL 保护、快照引用块图片归属、4 图落盘/顺序与 popup 计数 4 均通过；但快照仍保留 `<span role="button">Copy</span>`，`content.md` 已剔除，作为独立已知缺口失败场景不计完全去噪通过。 |
| `xhs-single-image` | 真实入口单个样本 | 通过：标题/作者/日期/来源 URL、正文、标签与单图封面/快照一致，登录与推荐噪音未进入条目；popup `已保存小红书笔记`、`新增 1，图片 1，已写入 Fullfold。` |
| `xhs-multi-image-order-missing` | 真实入口单个样本 | 通过：主世界状态解析与排序/去重/跳过缺图生效，4 张图按序落盘，快照竖排补齐且顺序一致，popup 计数 4。 |
| `xhs-untitled` | 真实入口单个样本 | 通过：无标题场景标题按正文兜底并保持非空，正文、作者、日期、标签、单图与快照一致；popup 计数 1。 |
| `xhs-video-dom-fallback` | 真实入口单个样本 | 通过：无主世界状态时 DOM 降级识别视频，`content.md` 写入 `<video data-ff-id="v1" poster="files/videos/v1.png">`，快照含视频标记与封面卡；落盘 `files/inline/7496c07f.png`、`files/videos/v1.png`、`video.json`，无 blob 直链；popup 计数 1。 |
| `common-partial-success` | 真实入口单个样本 | 通过：4 图中第 4 张本地 404 失败，条目仍保存 3 张图；`item.json.failed_images` 保留缺失 URL，`content.md`/快照含 3 个本地路径与该 URL；popup 显示 `新增 1，图片 3，图片失败 1，已写入 Fullfold。` |
| `xhs-login-restricted` | 真实入口单个样本 | 通过：错误提示卡为 `没能提取这篇文章` / `请先登录小红书并打开具体笔记后再剪藏。`；条目数前后不变、未泄露上一篇陈旧状态、上一条保存结果未被破坏。 |
| `common-payload-contract` | 由两份成功样本横向校验 | 通过：X 单帖与小红书多图的正文/作者/媒体顺序、载荷角色与来源元数据，以及快照引用图片均能在对应落盘下载清单中找到；无独立样本。 |

### 已知产品缺口（已于 2026-12-20 修复转绿，保留历史记录）

> 2026-12-20：v9 快照清洗已移除代码块内 `<span role="button">Copy</span>`，真扩展入口联调 10/10 通过；以下为修复前记录。

- **场景 ID**：`x-article-snapshot-copy-button`（顶层 `summary.json.knownGaps` 与 `x-article-longform/checks.knownGap` 均有记录，`status: "failed"`、`productGap: true`）。
- **现状证据**：真实入口落盘快照 `x-article-longform/snapshot.html` 的代码块内仍含 `<span role="button">Copy</span>`；同一场景 `content.md` 已剔除 `Copy`。预期为快照不保留该按钮文本；目前观察为 `copyTextPresent: true`，因此 X 长文章场景标为 `failed-known-gap`，脚本退出码非 0，不计作完全去噪通过。
- **离线可重复入口**：`cd extension && ./node_modules/.bin/vitest run test/capture-quality/x.quality.test.ts -t "已知产品缺口"`；该用例在修复前稳定失败（断言快照不匹配 `<span role="button">Copy</span>`），生产提取/快照修复后应转绿，随后同步去掉 E2E 的已知缺口状态即可。本轮定向日志见 `.skill-work/real-entry-e2e/offline-x-quality.log`（同一文件 5 个 X 用例：4 通过 + 1 已知缺口失败）。

### 独立复核入口与证据位置

- 复跑命令见上节；无需真实账号，无需前台，运行约 11 秒，结束后脚本清理临时 Chrome、桥、转发器、本地服务器与临时目录。
- 证据目录：`.skill-work/real-entry-e2e/evidence/`（本地临时产物，不入 git）。`summary.json` 含 `environment`、`realNetworkAuthorization`、`steps`、场景 `checks`、`files`、`outputHashes`、`itemJsonSha256`/`itemJsonBytes`、`itemJsonPrivacyAudit`、`knownGaps`、`privacyAudit`、`logs` 与 `harnessStderr`。
- 原始产物保留：9 个实际写出条目的场景各在 `<场景ID>/` 保存真实落盘的 `item.json` 原文件（登录受限场景按设计不写入条目、无 `item.json`），并同步保存 `content.md`、`snapshot.html`、`scenario-summary.json`。`privacyAudit` 与逐场景 `itemJsonPrivacyAudit` 核对 9 份 `item.json` 及全部证据文本：均通过“无 token/凭证、无真实账号、无私人路径”，`rawBridgeSecretsChecked` 记录了内存中核对过的实际桥凭证数（不落盘）；原始 `item.json` 哈希和全部输出文件哈希均在 `checks`/`files` 中。

## 实网样本授权核对与最小待授权清单

**本轮核对结论（2026-12-23）**：`real-network-authorized.json` 仍为 `enabled: false`、`samples: []`；离线测试与布局脚本均不读取或执行授权清单，不访问真实站点、私人账号或 Cookie。首批 17 站与特殊工况仅在 `live-urls.json` 登记公开 URL / 公开页面（其中 Substack/Medium/21st 仅 `smokeOnly` 首页冒烟，不冒充分篇适配器覆盖），并在 `pendingMinimalSamples` 登记最小待授权画像；实网核对执行数为 0，全部场景仍为 `pending-authorization`。

离线目录下不放任何真实链接或截图。后续需要实网核对时：

1. 先取得页面作者或站点的明确授权，并在 `real-network-authorized.json` 的 `samples` 中登记 `id`、`platform`、`scenarioId`、`publicUrl`、`authorization`（`approved`、`authorizedBy`、`authorizedAt`、`scope`）、`privacyReview`、`screenshotLocationOutsideGit`；字段清单见 `requiredSampleFields`。
2. 实网样本使用公开、非私密内容；不记录真实账户、Cookie、Token、私人内容，不把截图或抓取产物写入 git（证据放仓库外临时目录）。
3. 实网结果单独报告，不回写“离线已验证”结论，也不由离线测试自动读取或触发。
4. 需登录站点（小红书笔记 / 知乎登录墙 / 微信公众号受限页 / Medium 会员墙 / Substack 付费墙等）单列手工核验：严禁登录私人账号或把 Cookie/登录态落盘。

最小待授权样本需求已同步写入 `real-network-authorized.json` 的 `pendingMinimalSamples`（全部为 `pending`，不含真实链接）；除原有 X / 小红书 9 项外，新增 `pending-public-nlr-print`、`pending-arxiv-paper`、`pending-nature-article`、`pending-wikipedia-article`、`pending-github-readme`、`pending-mdn-doc`、`pending-substack-post`、`pending-medium-story`、`pending-21st-component`、`pending-chrome-translate`、`pending-long-table-carousel`、`pending-zhihu-login-wall`、`pending-wechat-hotlink-failure`。

## 最近一次检查记录

### 离线自动检查（2026-12-23，Windows）

- 命令：`cd extension && ./test/capture-quality/run.sh`（等价 `vitest run test/capture-quality`）。
- 结果：**8 个测试文件、54 个用例全部通过**（2026-12-23 盲审修复后；含原有 X / 小红书 / 多站点 + 合并 main 第二批测试 + 新增公开站与特殊工况；print 兜底泄漏、假 `matchMedia` 真分支、知乎页内登录墙、本地 mock fetch 403 贯通均有独立回归用例）；耗时约 3.7 秒。
- 全量单测：`cd extension && ./node_modules/.bin/vitest run --maxWorkers=4` 通过（86 文件通过、1 文件跳过；989 用例通过、1 跳过）；类型检查 `npm run typecheck` 通过；`npm run build`（dev 0.2.12）与 `npm run build:release`（release 0.2.12，未升号）通过；仓库卫生 `python scripts/hygiene.py` 通过；`python scripts/payload_limits.py`、`python scripts/extension_version.py` 与 `python scripts/check.py --dev` 通过（未升扩展版本基线、未改载荷限额真相源）。
- 范围：仅离线合成样本与本地布局夹具；未访问真实站点、私人账号或正式库/桥。

### 快照布局硬门禁（2026-12-23，本机 Windows Chrome，Node v24.11.1）

- 命令：`cd extension && node test/capture-quality/snapshot-layout.mjs`。
- 结果：3/3 通过（`print-stylesheet`、`long-table-carousel`、`chrome-translate`），Δbody/Δmain/Δcenter 均为 0px，print 屏幕标记色保持 `rgb(16, 185, 129)`；退出码 0。
- 环境缺失验证：`FULLFOLD_CHROME=/no/such/chrome` 退出码 2，输出明确环境缺失说明，未执行布局对照；脚本启动浏览器前检查全局 `WebSocket`（Node ≥ 22），等待 DevTools 超时/启动失败会终止已启动的浏览器子进程（Windows `taskkill /T /F`），`finally` 统一清理。
- 证据：无仓库内落盘；临时 Chrome profile 与 Vite 缓存均在系统临时目录并已清理。

### 盲审阻断修复与测试结果（2026-12-23 合并 `origin/main` 后）

- 阻断 1（arXiv）：拆分为真实 `/abs/` DOM 与 `/html/` ar5iv 两套夹具；`/abs/` 优先匹配并解析 `#abs-outer`/`.metatable`/`blockquote.abstract`、`citation_author/title/date` meta；修复 `collectMetaContents` 读取 meta `content` 实现多作者兜底；新增 Nature 仅 meta 兜底测试。
- 阻断 2（GitHub）：删除我方重复的 `devSites.ts` GitHub 适配器与假夹具，统一复用 main `github.ts`/`githubUrl.ts` 单一真相源；质量测试改用 `multisite2-fixtures.ts` 的仓库 README 与 Issue 样本；`sites.test.ts` 补齐 `/blog/x`、`/dashboard/x`、`/gist/alice`、`/alice/repo` 等路由与保留词断言。
- 阻断 3（维基百科）：`decodeURIComponent` 捕获异常返回 null，`findAdapter` 对单个适配器 `matchUrl` 抛错做容错跳过；新增畸形百分号 URL 不崩溃测试。
- 非阻断项：`live-urls.json` 中 Substack/Medium/21st 显式改为 `smokeOnly: true`/`adapterCoverage: false` 并更新 ID/说明；`snapshot-layout.mjs` 补浏览器子进程清理与 Node ≥ 22 检查；`special.quality.test.ts` 补假 `matchMedia` 真实分支回归、知乎页内按钮登录墙文案、本地 mock fetch 403 端到端部分失败链路；6 条 locale 描述改为站点特定说明；21st.dev 支持可选 variant 第三段；补充 Nature/维基百科 meta 选择器与文档说明（未做真实站点联网核对）。
- 合并 `origin/main` 冲突：手工合并 `registry.ts`（21 个适配器各一次、GitHub 走 main 适配器、`findAdapter` 容错）、`types.ts`（补齐站点联合类型）、中英 locale（保留我方 6 条站点描述与 main 第二批 `ms2_*` 文案）、`extension/README.md` 与 `capture-quality/README.md`；`inlineExtract.ts`/`zhihu.ts` 合并后页内按钮登录墙路径返回明确登录文案。

### 真扩展入口本地样本联调

- 本轮未重跑：脚本依赖 macOS `sandbox-exec` 隔离且当前 Windows worktree 未构建 `bridge_harness`；沿用 2026-12-20 记录 10/10 通过。本轮改动未触及 X / 小红书核心提取逻辑（`snapshot.ts` 增加无 `matchMedia` 环境跳过计算样式兜底、`zhihu.ts` 登录墙提示与新增/合并站点适配器），X / 小红书离线用例保持通过。
- 后续需在 macOS 主机按上节命令重建并复跑，验证真实扩展入口链路仍为 10/10。
- 未验证点：所有真站（含 arXiv `/abs/`、Nature、维基百科、Substack、Medium、21st.dev、GitHub 仓库/Issue）的实时 DOM 与样式均未联网核对；Nature/维基百科真实页面 meta 选择器仅按公开页面常见结构修正，需授权样本后复核；Chrome 网页翻译真机手工核验未执行。
