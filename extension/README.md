# Fullfold浏览器捕获扩展

Manifest V3 + TypeScript + Vite 的 Chrome/Edge 扩展，配合 Fullfold 桌面端的本地桥
（同源协议常量见 `crates/bridge/src/lib.rs`，载荷限额多处同步，以 `scripts/payload_limits.py` 为准）。

- 右键图片「存入 Fullfold」：带页面标题、URL、alt、figure 图注、宽高。
- 右键「存视频」（协议 4）：秒存**封面 + 元数据**，视频字节由桌面端在用户手动点击下载时获取；
  载荷只有 `page_url / media_url? / title / poster? / platform / captured_at`，<16KB，
  `blob:` / `data:` 直链一律丢弃。菜单只在桌面端 `/v1/health` 广播
  `capabilities.video_capture = true` 时出现（旧桌面端 / 未启动不显示）。
- 小红书一次性登录态：仅当桌面端对某次视频受理返回 `need_session: "xiaohongshu"` 时，
  扩展才读取**当前站点**的 Cookie（`cookies` 权限 + 按页面 URL 过滤），首次弹一次隐私说明并记住同意，
  经 `POST /v1/video/session-cookies` 交给桌面端；桥只在内存转交、不落盘、不回显、不打印内容。
- 弹窗列出当前页图片：`currentSrc`、`srcset` 最大候选（含 `<picture><source>`）、
  `data-src`/`data-original` 等懒加载属性、`background-image`；打开弹窗时先自动滚一遍
  触发懒加载，再收集；页面批量多选保存上限 50 张，文章/整页快照内联图片上限 500 张。
- 「保存整页文章」：用 [Defuddle](https://github.com/kepano/defuddle)（MIT，npm 依赖）
  提取正文，发送 markdown / html / text / 元数据与正文内联图片。
- 配对：输入 6 位配对码换 token，存 `chrome.storage.local`；弹窗显示配对状态、图库名与
  收件箱数量；app 未启动、未配对、令牌失效均有明确提示，不静默失败。
- 本地桥客户端：依次探测 `127.0.0.1` 的 47800–47809（正式版）与 47810–47819
  （开发版 Fullfold Dev，正式版没开时才连），`GET /v1/health` 确认
  `app: "fullfold"`；其余请求带 `Authorization: Bearer <token>`，调 `/v1/status`、
  `/v1/capture`、`/v1/capture/video` 与 `/v1/video/session-cookies`，错误码按契约映射
  （400/401/409/413/422/503/500）。请求头附带
  `X-Fullfold-Extension: <manifest 版本>` 与 `X-Fullfold-Browser: <浏览器标识>`
  （chrome / edge / firefox / safari / ego …，旧桥按 User-Agent 兜底），桌面端按浏览器
  分别记录版本与最近连接时间，并在设置页与启动时提醒落后于内置版本的浏览器。
  `/v1/health` 的 `extension_version` 是桌面端内置的最新插件版本，弹窗据此提示升级。

## 本地桥协议（v4 摘要）

| 端点 | 鉴权 | 说明 |
|---|---|---|
| `GET /v1/health` | 无 | 返回 `protocol: 4`、`capabilities.video_capture`、图库与收件箱；旧桌面端没有 `capabilities` → 扩展不显示存视频菜单 |
| `POST /v1/pair` | 配对码 | 换 Bearer token |
| `GET /v1/status` | Bearer | 图库、文件夹、标签 |
| `GET /v1/check?url=` | Bearer | 是否已保存 |
| `POST /v1/capture` | Bearer | 图片 / 文章剪藏（既有） |
| `POST /v1/capture/video` | Bearer | 视频元数据 <16KB → `202 {job_id, need_session?}`；blob/data 直链 400 |
| `POST /v1/video/session-cookies` | Bearer | 一次性登录态，仅 `xiaohongshu`；成功 `204` 无响应体，只进内存、不回显 |

## 目录结构

```
extension/
  public/manifest.json   MV3 清单（contextMenus, activeTab, scripting, storage, cookies；host 仅 127.0.0.1）
  popup.html             弹窗入口
  src/background.ts      右键菜单、单图捕获、视频封面登记、角标反馈
  src/popup/             弹窗 UI（配对、图片网格、存文章）
  src/lib/bridge.ts      本地桥客户端（探测 / 配对 / 状态 / 捕获 / 视频）
  src/lib/menus.ts       右键菜单定义与能力位门控
  src/lib/video.ts       视频元数据构建、页面采集、一次性登录态隐私弹窗
  src/lib/collect.ts     页面图片收集（作为注入函数在页面执行）
  src/lib/article.ts     Defuddle 文章提取（弹窗内解析页面 HTML）
  src/lib/payload.ts     契约载荷构建与大小/数量预检
  test/mock-bridge.mjs   本地假桥（可配对、收捕获/视频、打印 payload）
  test/*.test.ts         自动化测试
```

## 开发

```bash
cd extension
npm ci
npm run build        # tsc --noEmit + vite build → dist/
npm test             # vitest（不需要 Rust）
npm run test:real-bridge  # 真 Rust 本地桥 + 真临时图库联调（需要 cargo）
```

### 加载扩展（Chrome / Edge）

1. `npm run build` 生成 `extension/dist`。
2. 打开 `chrome://extensions`（Edge 为 `edge://extensions`），开启右上角「开发者模式」。
3. 「加载已解压的扩展程序」→ 选择 `extension/dist` 目录。
4. 修改代码后重新 `npm run build`，在扩展卡片上点刷新。

> Chrome 137 起品牌版移除了 `--load-extension` 命令行参数，请用上面的手动加载方式
> （自动化测试可用 Playwright 的 Chromium，或用 Chrome 的 `Extensions.loadUnpacked`）。

### 配对

1. 启动 Fullfold 桌面端（正式版本地桥监听 47800–47809；开发版 Fullfold Dev 监听
   47810–47819，两者可同时运行，扩展优先连正式版；配对码生成界面由桌面端实现，
   见契约第 4 节）。
2. 点工具栏的扩展图标，在弹窗输入 6 位配对码 → 配对成功。
3. 状态行显示「图库：<名称> · 收件箱 N」。token 保存在 `chrome.storage.local`；
   令牌失效时弹窗会提示重新配对。
4. 需要解绑时，在扩展 Service Worker 控制台执行
   `chrome.storage.local.remove('Fullfold.bridgeToken')`。

### 用 mock 桥联调（不启动桌面端）

```bash
cd extension
npm run mock-bridge -- --code 123456 --library lib-demo
# 可选：--port 47800、--no-library、--no-video（关闭 video_capture 能力位）
```

终端会打印监听端口与配对码。在扩展弹窗输入该配对码，之后存图 / 存文章 / 存视频，
mock 桥会把收到的 JSON payload 打印在终端（会话端点只打印平台与字节数，从不打印 Cookie 内容）。

## 调试

- Service Worker：`chrome://extensions` → 扩展卡片「服务工作进程」→ 检查视图。
- 弹窗：右键扩展图标 →「检查弹出内容」，或加载后刷新弹窗页面。
- 请求观察：mock 桥终端输出即为请求体；也可在 SW DevTools 的 Network 中查看。

## 测试

- `test/collect.test.ts`：图片收集输出形状——`srcset` 取最大、`data-src` 优先于
  `data:` 占位、`figcaption` 作 caption、`background-image`、去重、忽略 `data:`/`blob:`。
- `test/payload.test.ts`：载荷字段、页面 50 张/文章 500 张上限、大小预检、阅读时长、文章图片角色与去重。
- `test/article.test.ts`：Defuddle 提取产出 markdown/html/text/元数据/内联图片。
- `test/integration.test.ts`：对 mock 桥跑配对、单图、批量、文章、错误码、收件箱计数，
  断言并打印请求体。
- `test/realBridge.e2e.ts`：`npm run test:real-bridge` 拉起真 `fullfold-bridge` + 真 `fullfold-core`
  临时图库（随机端口、系统临时目录），用扩展真实发送逻辑跑配对、单图/多图、文章内嵌图、
  去重与错误码，并直接读磁盘 `item.json` 与原始文件校验。

此外用真实 Chrome 158 做过一次端到端验收（脚本未随仓库提交）：`Extensions.loadUnpacked`
加载 `dist` → 与 mock 桥配对 → 扫描本地测试页（4 种图片形态）→ 批量存图 → 保存整页文章，
mock 收到的 payload 全部符合契约。

## 实现取舍

- 弹窗与右键/快捷键均优先在浏览器上下文内（继承用户代理、登录态与动态 `Referer`）直接拉取图片字节并转成 Base64 传给本地 Fullfold，AVIF/HEIC 自动经 `OffscreenCanvas` 转 PNG，避免桌面端直连防盗链或代理超时。
- 支持 X / Twitter 推文与长推专用提取器、微信 `data-src` 与知乎 `data-actualsrc` 懒加载还原，其余站点走 `defuddle/node`。
- 支持快捷键 `Alt+Shift+S` 一键剪藏、右键存图/存整页文章/存选中片段、弹窗内直接选收藏夹与打标签、桌面端未启动时暂存离线队列自动同步。
- 本地预检：body ≤ 64MB、markdown ≤ 1MB、html ≤ 16MB、页面批量图片 ≤ 50 张、文章图片 ≤ 500 张。
  这些常量与真桥、核心库、测试假桥共享，`python3 scripts/payload_limits.py` 会拦住漏同步。

## 已知限制

- 仅支持 http/https 页面；`chrome://`、扩展页、`file://` 不支持。
- 不捕获 `data:`/`blob:` 图片与 1×1 跟踪像素；iframe / Shadow DOM 内的图片不扫描。
- 懒加载滚动只滚动主文档，最多 40 步；内层滚动容器可能漏图。
- 暂未提供自定义图标（Chrome 显示默认拼图图标）。
- 不做 Firefox/Safari、云同步。

## 许可与来源

- Defuddle：MIT，© kepano，https://github.com/kepano/defuddle ，以 npm 依赖引入。
- 其随包依赖：linkedom（ISC，© Andrea Giammarchi）、turndown（MIT）、temml（MIT）、
  mathml-to-latex（MIT）。不包含 AGPL 代码。
