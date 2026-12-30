# Fullfold 浏览器捕获扩展

Manifest V3 + TypeScript + Vite 的 Chromium（Chrome / Edge / Arc / Brave / Dia / Vivaldi）捕获扩展，通过本地 HTTP 桥与 Fullfold 桌面端通信（协议常量见 `crates/bridge/src/lib.rs`，5 组载荷限额由 `scripts/payload_limits.py` 跨端校验）。

## 核心能力

- **23 个站点适配器 + 通用回退**：在 `src/lib/sites/registry.ts` 按 URL 路由至 23 个专项站点适配器（Unsplash、小红书、哔哩哔哩、X / Twitter、微信公众号、知乎、微博、Pinterest、飞书文档、少数派、掘金、CSDN、即刻、Telegram，以及 data.nlr.gov、arXiv、Nature、维基百科、GitHub、MDN、Substack、Medium、21st.dev），采集正文、原图、站点图标与完整离线快照；Substack 自定义域名只在现有主机权限内按文章结构 + 平台资源特征识别。未命中站点自动回退 [Defuddle](https://github.com/kepano/defuddle) 通用提取。首批 17 站、第三批 3 站与特殊工况的离线质量样本见 `test/capture-quality/` 与 `test/fixtures/sites3/`。
- **页内一键按钮（11 站，分站开关）**：X、Unsplash、小红书、GitHub、Pinterest（仅单图悬停收 `/originals/` 原图，不做整板批量）、哔哩哔哩视频（按需视频登记，不默认强拖）、微信公众号文章（懒加载原图完整落盘）、知乎专栏/回答、即刻公开帖/长文、Telegram 公开频道预览每条消息/公开单帖与 Substack 公开文章复用 Fullfold 正式原标单色线稿 SVG，仅在悬停或正文页低调呈现；弹窗齿轮抽屉内提供总开关与分站开关，关闭后即时移除/不再注入且持久化。
- **反防盗链原图直拉**：在浏览器上下文内继承 Cookie、UA 与 `Referer`（配合 `declarativeNetRequest`）拉取图片字节并转 Base64 送往桌面端；AVIF / HEIC 经 `OffscreenCanvas` 自动转 PNG；页面批量存图上限 50 张，文章内联图片上限 500 张。
- **快捷键与离线队列**：支持 `Alt+Shift+S` 一键剪藏当前网页与快照、右键「保存原图到 Fullfold」/「剪藏网页」、弹窗内选文件夹与标签；桌面端未启动时写入本地离线队列并在恢复连接后自动同步（`alarms` + `notifications` 提示）。
- **原图直存与区域截图**：网页内按住图片拖向视口右上角（紧贴插件图标下方）的磨砂接收区，或按住 `Alt` 右键图片秒存高清原图（自动解析 `srcset`/懒加载/公众号/X/小红书/微博/Unsplash 等原图规则，并沿用登录态抓取）；支持区域自由框选截图（纯自由拉框、复制或存入 Fullfold）。弹窗采用极简命令菜单式布局：唯一主按钮「剪藏当前网页」+「区域截图」「挑选本页图片」「拖拽存原图」三行命令，拖拽开关直露在主面板右侧；文件夹、标签与站点规则收在右上角齿轮抽屉里（默认收起）。
- **可视化挑图画廊**：替代旧版一键保存全部页面图片；自动过滤极小图标与追踪像素，支持按最小尺寸筛选、逐张多选、全选与反选，只保存用户勾选的原图。
- **视频秒存（v4 协议）**：右键「存视频」仅发送封面与元数据（<16KB，`blob:`/`data:` 直链丢弃），由桌面端按需下载；仅在 `/v1/health` 广播 `capabilities.video_capture = true` 时展示入口。小红书一次性登录态仅在收到 `need_session: "xiaohongshu"` 且用户同意后按页读取并经 `/v1/video/session-cookies` 内存转交，不落盘、不回显。
- **双版本端口探测、独立配对与版本提醒**：优先探测正式版 `127.0.0.1:47800–47809`，仅在正式版未启动时回退开发版 `Fullfold Dev`（`47810–47819`），两版同时运行只连正式版、绝不双弹；正式版与开发版 token 按 edition 独立存储。方案 A 自动匹配在桌面端顶部弹温和确认条（允许/拒绝），6 位配对码保留为折叠兜底。请求头附带 `X-Fullfold-Extension` 与 `X-Fullfold-Browser`，弹窗依据 `/v1/health` 的 `extension_version` 提示升级。

## 本地桥协议（v4 摘要）

| 端点 | 鉴权 | 说明 |
|---|---|---|
| `GET /v1/health` | 无 | 返回 `protocol: 4`、`capabilities.video_capture`、`extension_version`、图库与收件箱计数 |
| `POST /v1/pair` | 6 位配对码 | 换取 Bearer token（兜底方式；正式版/开发版 token 在插件存储中按 edition 分槽保存） |
| `POST /v1/pair/request` | 仅扩展 Origin 或 `X-Fullfold-Client: extension` | 方案 A 自动匹配：创建 60 秒有效、单槽位待确认请求（防抖限流、防网页 CSRF） |
| `GET /v1/pair/request/<id>` | 同上 | 轮询 `pending` / `approved`（含 token）/ `rejected` / `expired` |
| `GET /v1/status` | Bearer | 返回图库、文件夹与标签列表 |
| `GET /v1/check?url=` | Bearer | 查询 URL 是否已保存 |
| `POST /v1/capture` | Bearer | 图片 / 文章 / 离线快照入库（body ≤ 64MB，markdown ≤ 1MB，html ≤ 16MB） |
| `POST /v1/capture/video` | Bearer | 视频元数据登记（<16KB）→ `202 {job_id, need_session?}` |
| `POST /v1/video/session-cookies` | Bearer | 一次性登录态转交（`204` 无响应体，仅内存转交） |
| `POST /v1/disconnect` | Bearer | 扩展本地断开前的最尽力通知：只吊销当前 token（`204`）；桌面端不可达时扩展仍清空本地 token |

## 清单权限与目录结构

清单真相源为 `extension/public/manifest.json`：
- **图标**：`icons/{16,32,48,128}.png`，由仓库 `assets/icons/fullfold-1024.png` 正式应用图标生成，供工具栏、弹窗品牌栏与页面内浮层共用。
- **9 项权限**：`contextMenus`、`activeTab`、`scripting`、`storage`、`cookies`、`declarativeNetRequest`、`alarms`、`notifications`、`clipboardWrite`（区域截图「复制」）。
- **主机权限**：`http://127.0.0.1/*`、`https://*/*`、`http://*/*`（用于本地桥通信、截图与反防盗链原图抓取）。
- **常驻内容脚本**：`content.js`（`http/https`，`document_idle`）承载拖拽存原图、Alt+右键秒存、区域自由框选截图与挑图画廊；`icons/*.png` 通过 `web_accessible_resources` 供页面内 Shadow DOM 浮层展示。

```text
extension/
  public/manifest.json   MV3 清单与 16/32/48/128 图标
  popup.html             弹窗入口
  src/background.ts      右键菜单、快捷键、离线队列同步、视频登记、截图/画廊/原图消息与角标反馈
  src/content/           常驻内容脚本：右上角拖拽接收区、区域截图、可视化挑图画廊与 Alt+右键
  src/popup/             弹窗 UI（配对、极简命令菜单、区域截图/挑图/拖拽开关入口、齿轮抽屉内文件夹/标签/站点）
  src/lib/bridge.ts      本地桥 v4 客户端（探测 / 配对 / 状态 / 捕获 / 视频）
  src/lib/sites/         站点适配器注册表（registry.ts）与 23 个站点及快照适配器
  src/lib/article.ts     活 DOM 正文提取与 Defuddle 回退
  src/lib/collect.ts     页面图片收集（srcset / 懒加载 / background-image）
  src/lib/imageResolve.ts 原图 URL 解析（srcset / 懒加载 / 站点原图规则）
  src/lib/gallery.ts     挑图画廊过滤/去重/多选纯逻辑
  src/lib/screenshotGeometry.ts 区域截图裁剪几何
  src/lib/payload.ts     载荷构造与 5 组限额预检
  src/lib/menus.ts       右键菜单定义与能力位门控
  src/lib/video.ts       视频元数据采集与一次性登录态隐私确认
  test/mock-bridge.mjs   本地假桥（无桌面端联调）
  test/*.test.ts         单测、站点测试与真桥联调（test/realBridge.e2e.ts）
```

## 开发版与正式版隔离

源码只有一份，构建时按目标生成两套互相隔离的扩展身份：

| | 开发版（默认） | 正式版 |
|---|---|---|
| 构建命令 | `npm run build` / `npm run build:dev` | `npm run build:release` |
| 清单身份 | 名称「Fullfold捕获（开发版）」/「Fullfold Capture (Dev)」，`extension/config/dev-icons/` 图标，写入 `extension/config/dev-public-key.b64` 固定开发公钥（独立扩展 ID，可与商店正式版并存），带 `version_name = <版本>-dev+…` | 正式名称与图标，删除 `key` 与 `version_name`，无任何开发标记 |
| 产物快照 | 自动刷新 `extension/dist-dev/` | 自动刷新 `extension/dist-release/` |
| 版本文件 | 保持已发布基线，不升号 | 仅明确正式发版时 patch +1，禁止跳号 |

- 日常开发、`chrome://extensions` 加载未打包扩展与开发预览 zip 都用开发版；`extension/dist-dev/` 与 `extension/dist-release/` 是本地对照快照（带内容哈希文件名，先清空再复制），已被忽略且不入库。
- 正式版只能由 `scripts/package_release.sh <tag> --only-ext` 从 `build:release` 产物打出，并由 `scripts/extension_version.py` 校验无开发标记与版本号；开发版产物不得当正式包发布。

## 开发、加载与测试

```bash
cd extension
npm ci
npm test                  # vitest 单元与站点适配器测试（无需 Rust）
npm run build             # 同 build:dev：typecheck + 打包 → dist/（开发版清单），并刷新 dist-dev/
npm run build:release     # 正式发版：无开发标记的 dist/ 清单，并刷新 dist-release/
npm run test:real-bridge  # 真 fullfold-bridge + 真临时图库联调（需 cargo）
npm run mock-bridge -- --code 123456 --library lib-demo
```

加载方式：打开 `chrome://extensions`（或 `edge://extensions`）→ 开启「开发者模式」→「加载已解压的扩展程序」选择 `extension/dist`（默认开发版，名称带「开发版」） → 点工具栏图标后在弹窗点「请求连接桌面端」，在桌面端顶部确认条点「允许」（或展开「改用 6 位配对码」兜底）即可使用。

版本规则：插件独立编号，已发布基线记录在 `release/extension-version.json`（当前 `0.2.7`）。日常开发、`npm run build` 与普通开发打包保持 `manifest.json` / `package.json` / `package-lock.json` 的纯数字 `0.2.7` 不变；构建产物 `dist/manifest.json` 自动注入 `version_name = 0.2.7-dev+[g<短 sha>[.dirty].]c<8位内容指纹>`（同提交脏树带 `.dirty`；无 git 时仍带 `c<8位内容指纹>`；指纹按 `dist` 内相对路径排序计算、计算前剔除注入的 `version_name`，不含时间戳或绝对路径，同输入复打稳定），扩展管理页与弹窗悬停标题显示这个用户可见版本，预览 zip 文件名与该显示版本一致，协议上报与桌面端新旧比较仍用纯数字 `version`。`./scripts/package_extension_dev.sh` 默认打出带开发后缀与内容指纹的预览 zip；只有明确正式发版才允许把三处版本同步 patch +1 到 `0.2.8`（禁止跳号），并由 `scripts/package_release.sh <tag> --only-ext` 打包（只接受已发布基线下一号，正式产物无 `version_name` 开发标记，拒绝开发产物与旧号误发布）。`python3 scripts/extension_version.py` 同时核对四处来源与发布策略。

## 已知限制与许可

- 仅支持 `http://` / `https://` 页面（不含 `chrome://`、扩展页、`file://`）；不捕获 `data:`/`blob:` 图片与 1×1 跟踪像素，不穿透封闭 Shadow DOM / 跨域 iframe。
- 依赖许可：Defuddle（MIT）、linkedom（ISC）、turndown（MIT）、temml（MIT）、mathml-to-latex（MIT），完整清单见根目录 `THIRD_PARTY.md`。
