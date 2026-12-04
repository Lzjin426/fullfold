# 浏览器扩展配对与本地桥验收（主控复核）

> master `69ce795`（配对 UI + 桥接入 + CF_HTML 修复 + 扩展分支合并），0.4.0。
> 环境：Windows 11；桌面端 release 构建，库 `lib1`；Chromium 148（Playwright 自带，
> `--load-extension=extension/dist`），真实工具栏弹窗（activeTab 授权）。
> 截图：`C:\temp\tuxia-e2e\`（pair-connected、popup-crop、inbox-6、e2e-reader-cover）。

## 结果

| # | 验收项 | 结果 | 复核方式 |
|---|---|---|---|
| 1 | 打开库后桥启动 | 通过 | 启动日志 `BRIDGE listening on 127.0.0.1:47800`；端口占用时菜单显示错误行（执行方验） |
| 2 | 配对码生成与展示 | 通过 | 「ⓘ → 浏览器扩展配对…」显示 6 位码、倒计时、复制、重新生成；关闭即刷新旧码（执行方验旧码 401） |
| 3 | 扩展探测与配对 | 通过 | 真实扩展弹窗显示「已连接 tuxia（端口 47800）」；输入码后变「已连接 / 已配对」，状态行显示图库 ID 与收件箱数 |
| 4 | 令牌持久化 / 鉴权 | 通过 | token 落 `<库>/.tuxia/bridge.json`；`GET /v1/status` 带 Bearer 返回 200，无 token 返回 401 |
| 5 | 批量存图 | 通过 | 弹窗选 2 张 → 扩展「新增 2」，桌面端收件箱 2→4，toast「已收入收件箱 2 项」；磁盘 2 个 `item.json`，`status=inbox`，原图字节一致 |
| 6 | 整页文章 | 通过 | 「保存整页文章」→ 新增 1；落盘 `content.md`、`snapshot.html`、`files/inline/*`，标题/作者/日期/阅读时长正确；卡片有封面（`og:image`），阅读页正文与图片正常 |
| 7 | 去重 | 通过 | 同页再存文章 → 「新增 0 · 重复 1」；再存 2 图 → 「新增 0 · 重复 2」，收件箱数量不变 |
| 8 | 复制格式 | 通过 | 阅读页复制后剪贴板同时有 `UnicodeText` 与 `HTML Format`；HTML 含 `<!--StartFragment-->`/`<!--EndFragment-->`/`<meta charset="utf-8">`，StartHTML 105、StartFragment 137、EndFragment 1331、EndHTML 1363 与实际字节一致；Word 可贴成标题/列表/图片 |
| 9 | 构建 / 测试 | 通过 | 桌面端 `cargo build --release` 0 error；核心 19、桥 8、扩展 24 个测试全过 |

## 未验 / 已知

- **Quiet 内实际粘贴未验**：本机未安装 Quiet；只验证了 CF_HTML 结构与 Word 消费。
- **macOS 未验**：复制在 mac 仍回退纯文本；玻璃只有代码依据。
- 扩展弹窗的截图是在 Chromium 148 的真实工具栏弹窗中拍的；mac 上的 Chrome/Edge
  未加载扩展试过。
- 无封面文章卡使用灰色占位；带 `og:image` 的页面会显示封面（本轮实测）。
