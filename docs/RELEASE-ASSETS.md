# 仓库外发版资产清单

本文件与仓库内的 `release/version-assets.json`（由 `python scripts/version_assets.py --check` 强校验）配套：
仓库内能校验的位置全部进登记表自动核对，**仓库外**的位置无法被门禁扫描，必须按本清单在发版前人工执行。

判定原则：`version_assets.py --check` 全绿只代表仓库内一致，不代表发版资产完整；本清单逐项勾完才算发版资产收口。

## 触发条件矩阵

| 资产 | 存放在哪 | 什么时候必须动 | 具体要求 |
|---|---|---|---|
| 商店 listing（Chrome Web Store / Edge Add-ons） | 商店后台 | 扩展版本升级；标题 / 简介 / 权限说明 / 分类变化 | 版本号与 `extension/public/manifest.json` 一致；权限说明覆盖 `host_permissions` 实际范围；描述中的功能与当前构建一致 |
| 商店截图与预览图（含宣传视频） | 商店后台 | 扩展弹窗、剪藏入口、设置引导等**任何用户可见界面变化** | 代码冻结后、用**最终构建**按固定窗口尺寸重拍（明暗成对）；截图里不得出现个人图库内容；与 README 演示图同源同风格 |
| 隐私政策页（GitHub Pages 独立仓库） | 仓库外静态站点 | 新增 host 权限、新数据类型、第三方 SDK / 依赖变化 | 更新「最后更新」日期与数据流向描述；页面可公开访问；内容与实际清单一致 |
| GitHub Release notes | Release 编辑页 | 每次发版 | 以 README 最新一节为草稿改写（README 已按滚动式记录维护）；附 SHA256SUMS 与下载指引 |
| 安装包人工验证（Windows） | 本机 / 设备 B | 每次发版 | `setup.exe` 安装、启动、卸载；卸载后 PATH 无残留、图库与设置不丢；首次启动 SmartScreen 提示可继续；应用内更新失败时保留「打开安装包位置」兜底 |
| 安装包人工验证（macOS） | 本机 / 设备 B | 每次发版 | dmg 挂载、拖入 `/Applications`；未公证版 Gatekeeper 提示与 `xattr` 放行步骤有效；随包 `fullfold-cli` 可执行 |
| 扩展上架与 zip | 商店后台 + Release | 扩展有改动 | 扩展独立编号（基线见 `release/extension-version.json`）：日常开发与开发预览包保持 `0.2.7` 并在 `version_name` 带开发后缀与产物内容短指纹（显示版本与 zip 名一致），不得送审/随 Release 发布；仅明确正式发版可 patch +1（当前 `0.2.8`，禁止跳号），由 `scripts/package_release.sh <tag> --only-ext` 重建无开发标记的 release zip（仅桌面端发版不要求升扩展号，跳过扩展打包上传）；`scripts/extension_version.py` 校验四处来源与产物；商店上传由维护者执行 |
| CI 告警 | GitHub Actions | 持续 | `release.yml` 失败必须查明后再重跑/重发；Node / action 版本弃用告警在下一个发版窗口内升级，不得静默忽略 |
| 官网下载直链（`website/index.html`） | 仓库内（git） | 每次发版（`--set` 自动改写） | 下载按钮直连 Release 资产名（URL 含 `vX.Y.Z`），必须与应用版本一致；已进登记表 `link_assets`，`version_assets.py --check` 强校验 |

## 截图重拍细则（商店与 README 共用口径）

1. **时机**：代码冻结（在飞分支合入、扩展如变更已升版）之后、从最终构建产出；冻结前的截图一律视为草稿。
2. **窗口**：固定 1360×860 逻辑像素、同一演示图库、同一主题成对（明 / 暗），系统缩放记录在案；不得出现个人用户名、真实图库条目或私人路径。
3. **内容**：覆盖关键卖点界面（图库、阅读器、剪藏入口、设置）；有新功能时同步替换过时段落图。
4. **命名与保管**：统一存仓库外证据目录并按版本归档，不进入 git。

## 与应用内版本的关系

- 应用版本（`Cargo.toml`）与仓库外资产的联动靠本清单人工完成；`--set x.y.z` 只同步仓库内位置，扩展与技能包为独立编号，不会被自动改动。
- 发版总闸仍以 `CONTRIBUTING.md` §8 与 `scripts/release_checklist.py` 输出为准；本清单是「仓库外」部分的补充，不替代发版检查单。
