# X / 小红书剪藏质量离线样本库

基线：`bfdab58`。范围覆盖 Fullfold 浏览器扩展的 X、小红书与多站点（少数派 / 掘金 / CSDN / B 站 / Unsplash / 微博 / 通用技术博客 / 知乎 / 微信公众号 / YouTube 通用路径）剪藏质量检查；不改 popup、版本文件或桌面应用，真实样本暴露的提取器缺陷会同步修复并固化回归。样本均为合成、去隐私化最小 DOM / 主世界状态；离线自动检查在 jsdom 中运行，真扩展入口联调在隔离 headless Chromium 中经本地样本服务器进入隔离桥与临时图库。两条线都不访问真实站点、不读取真实账户、不把截图或私人数据写入 git。

## 三条验证线严格分开

| 验证线 | 含义 | 入口 | 当前状态 |
|---|---|---|---|
| 离线自动检查 | 合成最小样本 + 现有 Vitest 断言，覆盖正文、作者、媒体顺序、快照与载荷 | `./test/capture-quality/run.sh` | 全量通过（`scripts/check.py` 覆盖，2026-12-20 复核） |
| 真扩展入口本地样本链路 | 当前工作树真实扩展构建 + popup 主按钮 + 后台保存任务 + 隔离桥与临时图库；页面与图片由本地服务器提供 | `node --experimental-strip-types extension/test/capture-quality/real-entry.e2e.mjs`（在仓库根执行） | 10/10 通过（2026-12-20，退出码 0），**不是实网核对** |
| 实网核对 | 真站样本；必须先在授权清单登记授权与隐私复核，单独执行 | `real-network-authorized.json`（离线测试不读取、不执行） | 0 个已执行；清单为空，最小待授权样本见下 |

`scenarios.ts` 中每个场景都显式标记 `offlineCheck: 'automated-vitest'`、`realWebCheck: 'pending-authorization'`、`network: false`。原 11 个场景的离线自动化断言已于 2026-12-17 通过；本轮按复核反馈新增长文章快照 Copy 独立已知缺口失败用例，并定向复验受影响 X 用例。真扩展入口联调覆盖 10 个可抓取场景（`common-payload-contract` 由两份成功样本横向校验）；X 长文章快照的代码块 `Copy` 噪音已在 v9 快照清洗中修复并通过，现 10/10 全部通过；任何本地样本通过都不代表真站当前 DOM、图片 CDN 或登录状态已核对，真站结果不得混入离线或本地链路结论。

## 场景矩阵

| 场景 ID | 平台 | 最小样本 | 离线检查重点 | 实网核对 |
|---|---|---|---|---|
| `x-single-multi-image` | X | 单帖 4 图 + 头像/表情/互动条/评论/侧栏 | 原图升级与 4 图顺序、正文/作者/时间、去噪快照、下载清单同序、载荷 cover→inline | 待授权 |
| `x-thread-truncation` | X | 同作者 31 条 + 他人回复，穿插多图与引用图 | 30 条截断提示与编号、混合媒体/引用顺序、快照 30 节且不含第 31 条/评论、载荷顺序 | 待授权 |
| `x-quote-media-attribution` | X | 主帖 2 图 + 引用推 2 图 | 主/引文字与配图归属、引用作者/时间/原帖链接、快照 DOM 分区、载荷顺序 | 待授权 |
| `x-article-longform` | X | 长文章：封面/标题/列表/代码块/行内图/引用图/噪音 | 元数据 title 与可见唯一 h1 分离、正文不重复标题、代码缩进与媒体 URL 保护、引用图所在块归属、快照输出与下载清单、载荷；快照不含代码块 `Copy` 噪音 | 待授权 |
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

### 一键跑公开网址清单（抓取 → 提取体检）

会通过 `ego-browser` 逐个打开 `live-urls.json` 的公开页面（`omitted` 字段说明未收录的平台与原因），把活页 DOM 写到系统临时目录（仓库外），再调用 `test/testset.real.test.ts` 产出每站 `baseline/result.json` 与 `baseline/content.md`，最后写出 `report.md` 与 `summary.json`：

```bash
cd extension
node test/capture-quality/run-live-urls.mjs
# 单条复跑：
node test/capture-quality/run-live-urls.mjs --only zhihu-question
# 指定仓库外输出目录：
node test/capture-quality/run-live-urls.mjs --out /tmp/fullfold-live-check
```

- 遇到验证码、登录墙或反爬提示会标记 `skipped-gated` 并继续下一条，**不点击、不绕过、不等待验证**。
- 输出目录默认是系统临时目录且强制位于仓库外，验收后可直接删除；不要把真实抓取产物提交进 git。
- Pinterest 单页会跳转到登录态首页（登录墙），公开清单未收录；飞书公开文档需登录且属于门禁私有协作域名，未纳入公开清单。小红书笔记详情需要短时效分享参数（去掉会跳 404），按不把 Token 写入仓库的红线未写入 `live-urls.json`，保留在离线样本与既有 `x.quality.test.ts` / `xiaohongshu.quality.test.ts` 覆盖。

### 一键推送到隔离 Fullfold Dev 库（可选）

在提取体检之外，把提取出的真实文章载荷批量 `POST` 到隔离的 Fullfold Dev 桥（只允许 `47810–47819`，拒绝正式版 `47800–47809`；令牌只从环境变量/参数读取，不落盘、不打印；不读写真实设置目录）：

```bash
cd extension
FULLFOLD_DEV_BRIDGE_PORT=47810 \
FULLFOLD_DEV_BRIDGE_TOKEN='<从 Fullfold Dev 设置里取得的一次性配对令牌>' \
  node test/capture-quality/run-live-urls.mjs --push-dev
```

也可用 `--dev-port 47810 --dev-token ...` 传入；同样支持 `--only` / `--out`。推送结果会追加写到同一份 `report.md` / `summary.json`，随后在 Fullfold Dev 中直接打开条目肉眼验收排版。

## 真扩展入口本地样本联调（非实网）

这条线用于回答“从用户真实剪藏入口进去，期望能否落到图库落盘证据”，不替代实网核对。

### 前置与运行

```bash
# 仓库根目录；以下是构建步骤，已构建可跳过
(cd extension && npm ci && npm run build)
cargo build --example bridge_harness --manifest-path crates/bridge/Cargo.toml --locked

# 后台运行，无窗口；默认证据写入 .skill-work/real-entry-e2e/evidence
node --experimental-strip-types extension/test/capture-quality/real-entry.e2e.mjs
```

可用环境变量覆盖输入输出：`FULLFOLD_REAL_ENTRY_EVIDENCE`（证据目录）、`FULLFOLD_REAL_ENTRY_HARNESS`（`bridge_harness` 路径）、`FULLFOLD_REAL_ENTRY_EXT`（扩展构建目录）、`FULLFOLD_CHROME`（Chrome 路径）、`FULLFOLD_REAL_ENTRY_DEV_PORT`（优先使用的隔离 Dev 端口，默认 `47810`，占用时自动在 `47810–47819` 选空闲端口）。脚本退出码为 0 仅当全部场景通过；已知产品缺口记为 `failed-known-gap`，当前基线因此以非 0 退出并在 `summary.json.knownGaps` 单独列出，不会混进通过计数；任一场失败或未跑完也会写出 `summary.json` 以便复核。

### 哪些是真实链路，哪些是本地产物

- **真实链路**：`extension/dist` 构建产物（`chrome-extension://.../popup.html`、`background.js`、`extract-page.js`）经 CDP `Extensions.loadUnpacked` 装载；脚本点击 popup 主按钮触发连接请求并由 `bridge_harness` 批准配对，再点保存触发后台 save-task、页面提取、图片字节读取、桥投递；当前工作树 Rust 桥与核心库把结果写入临时图库的 `item.json`、`files/content.md`、`files/snapshot.html`、`files/inline/*.png`、`files/videos/v1.png`、`video.json`；场景断言直接读这些落盘文件与 popup 实际提示。
- **本地合成**：页面内容来自 `x-fixtures.ts` / `xhs-fixtures.ts` 的去隐私化样本，由 `127.0.0.1:5177` 本地服务器提供；Chrome 用 `--host-resolver-rules` 把 `x.com`、`pbs.twimg.com`、`abs.twimg.com`、`www.xiaohongshu.com` 映射到本机并改写图片 URL；图片是确定性 8×8 PNG，便于核对哈希与顺序；小红书样本注入主世界 `__INITIAL_STATE__` 以覆盖真实 `readMainWorldState` 分支，本地样本 URL 去掉 token 类查询参数，落盘 `item.json` 不带任何 token 字段。
- **隔离与边界**：Chrome 与 `bridge_harness` 都由 `sandbox-exec` 限制只能访问本地回环端口（扩展只探测所选 Dev 端口 `47810–47819` 上的临时转发器 → 随机端口隔离桥；样本服务器 `5177`）；`bridge_harness` 使用独立临时 HOME/APPDATA/LOCALAPPDATA/XDG、`FULLFOLD_BRIDGE_EDITION=dev`、一次性配对码与临时图库；不接触正式桥 `47800–47809`、真实图库、V9 工作树或外网；配对令牌在证据中脱敏，不写入 git。
- **没有覆盖**：真实站点 DNS/TLS、CDN 防盗链与 UA/Cookie、登录态、当前线上 DOM 变化、真实用户桌面端 GPUI 界面或系统选文件夹；小红书本地图片 hosted 在 `127.0.0.1` 而非 `xhscdn`，因此水印参数清洗只在离线用例覆盖，真链条目只覆盖排序、去重与跳过缺图。部分成功里的第 4 张图由本地服务器返回 404 模拟，覆盖扩展抓取失败 + 核心兜底请求失败后的反馈与入库结果。

### 逐场景结果（2026-12-18 CST，9 通过 + 1 已知缺口失败）

脚本入口记录与每个场景的完整断言见 `.skill-work/real-entry-e2e/evidence/summary.json`、`run.log` 及 `<场景ID>/`。本轮只定向跑受影响的 X 离线用例（4 通过 + 1 已知缺口失败），未重跑原 14 项。

| 场景 ID | 计划 | 本次真扩展入口落盘与反馈证据 |
|---|---|---|
| `x-single-multi-image` | 真实入口单个样本 | 通过：标题/作者/时间/来源 URL 与 `item.json` 一致；4 张内联图按规范顺序落盘，`content.md` 与 `snapshot.html` 顺序一致，封面为首图；popup `已保存文章`、`新增 1，图片 4，已写入 Fullfold。` |
| `x-thread-truncation` | 真实入口单个样本 | 通过：快照 30 个分节，含第 30 条标记、无第 31 条与评论噪音；截断提示存在；5 张图按序落盘与引用；popup 计数 5。 |
| `x-quote-media-attribution` | 真实入口单个样本 | 通过：`content.md` 保留引用头 `> **引用 Bob (@bob)** · 2026-12-05 · [查看原帖](...)`；DOM 校验快照 `article[data-testid="tweet"]` 主帖正文块仅含主帖 2 图，`[data-testid="quoteTweet"]` 引用块及其 `tweetPhoto` 仅含引用 2 图且持有引用正文/作者，不只查全局顺序；popup 计数 4。 |
| `x-article-longform` | 真实入口单个样本 | **失败（已知产品缺口，`failed-known-gap`）**：元数据 `item.json.title`、可见唯一 `h1`（`visibleH1Count=1`、`visibleH1Text` 一致、正文标题只出现一次）与 `<head><title>` 已分开断言；代码围栏/`NotAnImage` URL 保护、快照引用块图片归属（`twitterArticleReadView` 内 `quoteTweet` 仅含 QuotePost，正文块另 3 图）、4 图落盘/顺序与 popup 计数 4 均通过；但快照仍保留 `<span role="button">Copy</span>`，`content.md` 已剔除，作为独立已知缺口失败场景不计完全去噪通过。 |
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
- 证据目录：`.skill-work/real-entry-e2e/evidence/`（本地临时产物，不入 git）。`summary.json` 含 `environment`（扩展构建版本/清单/文件列表、桥二进制哈希、隔离说明；本机路径与一次性配对码已脱敏）、`realNetworkAuthorization`（授权清单快照与 0 样本状态）、`steps`（unpaired → paired popup 状态与脱敏存储）、10 个场景的 `checks`、`files` 清单、`outputHashes`、`itemJsonSha256`/`itemJsonBytes`、`itemJsonPrivacyAudit`、`knownGaps`、`privacyAudit`、`logs` 与 `harnessStderr`。
- 原始产物保留：9 个实际写出条目的场景各在 `<场景ID>/` 保存真实落盘的 `item.json` 原文件（登录受限场景按设计不写入条目、无 `item.json`），并同步保存 `content.md`、`snapshot.html`、`scenario-summary.json`。`privacyAudit` 与逐场景 `itemJsonPrivacyAudit` 核对 9 份 `item.json` 及全部证据文本：均通过“无 token/凭证、无真实账号、无私人路径”，`rawBridgeSecretsChecked` 记录了内存中核对过的实际桥凭证数（不落盘）；原始 `item.json` 哈希和全部输出文件哈希均在 `checks`/`files` 中。

## 实网样本授权核对与最小待授权清单

**本轮核对结论（2026-12-18）**：`real-network-authorized.json` 当前 `enabled: false`、`samples: []`；在当前工作树与仓库文档/测试内未发现其它明确授权或可复用的两站公开样本。本轮未对真实 X / 小红书发起任何访问，未打开私人账号，未抓取未授权样本；实网核对执行数为 0，11 个场景仍全部待授权。

离线目录下不放任何真实链接或截图。后续需要实网核对时：

1. 先取得页面作者或站点的明确授权，并在 `real-network-authorized.json` 的 `samples` 中登记 `id`、`platform`、`scenarioId`、`publicUrl`、`authorization`（`approved`、`authorizedBy`、`authorizedAt`、`scope`）、`privacyReview`、`screenshotLocationOutsideGit`；字段清单见 `requiredSampleFields`。
2. 实网样本使用公开、非私密内容；不记录真实账户、Cookie、Token、私人内容，不把截图或抓取产物写入 git（证据放仓库外临时目录）。
3. 实网结果单独报告，不回写“离线已验证”结论，也不由离线测试自动读取或触发。

最小待授权样本需求已同步写入 `real-network-authorized.json` 的 `pendingMinimalSamples`（全部为 `pending`，不含真实链接）：

| 待授权 ID | 平台 | 覆盖场景 | 最小样本要求（公开、无登录、无需 Cookie/私人账号） |
|---|---|---|---|
| `pending-x-single-multi-image` | X | `x-single-multi-image`、`common-payload-contract` | 单帖 ≥4 张原图，含作者/时间/正文及互动、评论噪音 |
| `pending-x-thread` | X | `x-thread-truncation` | 同作者 ≥31 条长串，穿插多图或引用并带他人回复 |
| `pending-x-quote-images` | X | `x-quote-media-attribution` | 主帖与引用推各 ≥2 图，带引用作者/时间/原帖链接 |
| `pending-x-long-article` | X | `x-article-longform` | 长文章含封面/标题/列表/代码块/行内图/引用图 |
| `pending-xhs-single` | 小红书 | `xhs-single-image` | 单图笔记含标题、正文、作者、日期、标签与评论/推荐噪音 |
| `pending-xhs-multi` | 小红书 | `xhs-multi-image-order-missing`、`common-partial-success`、`common-payload-contract` | ≥4 图公开笔记；缺图/部分失败由授权范围内可控阻断单张图请求或单独授权的破图样本触发，不修改线上内容 |
| `pending-xhs-untitled` | 小红书 | `xhs-untitled` | 无标题笔记，正文多段且有配图 |
| `pending-xhs-video` | 小红书 | `xhs-video-dom-fallback` | 公开视频笔记，可观测 poster/视频 DOM 与 blob 直链 |
| `pending-xhs-login-wall` | 小红书 | `xhs-login-restricted` | 无登录访问即出现登录墙的公开页面；严禁登录私人账号或读取 Cookie |

这些是“最小待授权”样本画像，不是已批准的抓取清单；授权落实前不访问对应页面。

## 最近一次检查记录

### 离线定向检查（本轮只跑受影响 X 用例）

- 时间：2026-12-18 01:29 CST。
- 命令：`cd extension && ./node_modules/.bin/vitest run test/capture-quality/x.quality.test.ts --reporter=verbose`。
- 结果：1 个测试文件、5 个用例：4 通过 + 1 已知产品缺口失败（`Copy` 断言失败；其余新增的元数据 title/唯一 h1、引用块归属断言均通过）；日志见 `.skill-work/real-entry-e2e/offline-x-quality.log`。
- 范围与说明：只定向跑受影响 X 用例；原 14 个离线用例未重跑（2026-12-17 记录为 3 文件 14 用例通过）。未改动任何生产提取器、popup、版本文件或桌面应用；新增的已知缺口用例稳定复现快照 `Copy` 残留，供生产提取批次修复后转绿。

### 真扩展入口本地样本联调

- 时间：2026-12-18 01:30 CST（后台 headless，无前台窗口；首次因本机 47810 被其它进程占用启动失败，脚本改为在 47810–47819 自动选空闲端口后一次跑完十场景）。
- 命令：`node --experimental-strip-types extension/test/capture-quality/real-entry.e2e.mjs`（当前工作树真实 `extension/dist` 与 `bridge_harness`）。
- 结果：9 通过 + 1 已知产品缺口失败（`x-article-longform` 记为 `failed-known-gap`），退出码 1 为当前基线预期；`summary.json.checks` 明确 `passed=9, failed=0, failedKnownGap=1`，`knownGaps` 单独列出 Copy 残留，未把长文章算作完全去噪通过。
- 范围：仅本地合成样本 + 隔离桥 + 临时图库；未运行全量测试，未访问外网、正式桥、正式图库或 V9 工作树，未提交/合并/推送；结束后进程、端口与临时目录均已清理。
- 证据要点：长文章元数据 `item.json.title` 与可见唯一 `h1` 分开断言；引用快照按主帖/引用 DOM 块校验所属图片；9 份真实写出的 `item.json`、`itemJsonSha256` 与全部输出哈希已保留，逐项与全局隐私审计通过，未出现 token、真实账号或私人路径。
