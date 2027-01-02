# 仓库外发版资产清单

长期发版规范（自 v0.1.9 起）：macOS / Windows 安装包在双机本机编打，Linux 正式包只在 GitHub Ubuntu 候选阶段（显式 `candidate_tag` 的手动 `ci.yml` 运行）单次构建并在干净容器验证原包，`release.yml` 只校验并取用同一候选原包上传 artifact（不再编译 Linux）；扩展由 `release.yml` 在扩展升号时独立打包上传 artifact。本机用 `scripts/release_merge.py` 合并校验三端片段，再用 `scripts/release_publish.py` 先核对草稿远端资产（含 Linux 原包 `digest` 与候选 SHA）再公开并做线上验真；无正式标签/草稿的预演用同一入口 `--dry-run --commit <完整候选 SHA>`。本清单记录公开 Release 的收尾动作，以及商店上架、官网内容和手工验证各自的触发条件。

## 触发条件矩阵

| 资产 | 存放在哪 | 何时处理 | 具体要求 |
|---|---|---|---|
| 扩展分发登记 | 待 v0.2.0 统一处理 | 扩展版本升级；标题 / 简介 / 权限说明 / 分类变化 | 版本号与 `extension/public/manifest.json` 一致；权限说明覆盖 `host_permissions` 实际范围；描述中的功能与当前构建一致 |
| 商店截图与预览图（含宣传视频） | 商店后台 | 扩展弹窗、剪藏入口、设置引导等**任何用户可见界面变化** | 代码冻结后、用**最终构建**按固定窗口尺寸重拍（明暗成对）；截图里不得出现个人图库内容；与 README 演示图同源同风格 |
| 隐私政策页（GitHub Pages 独立仓库） | 仓库外静态站点 | 新增 host 权限、新数据类型、第三方 SDK / 依赖变化 | 更新「最后更新」日期与数据流向描述；页面可公开访问；内容与实际清单一致 |
| GitHub Release notes | Release 编辑页 | 每次发版 | 按[版本更新记录模板](RELEASE-NOTES.md)使用与 README 一致的 4～6 条极简双语亮点（无分类嵌套）；附 SHA256SUMS 与下载指引 |
| 安装包人工验证（Windows） | 本机 / 设备 B | 明确要求手工验收时 | `setup.exe` 安装、启动、卸载；卸载后 PATH 无残留、图库与设置不丢；首次启动 SmartScreen 提示可继续；应用内更新失败时保留「打开安装包位置」兜底 |
| 安装包人工验证（macOS） | 本机 / 设备 B | 明确要求手工验收时 | dmg 挂载、拖入 `/Applications`；未公证版 Gatekeeper 提示与 `xattr` 放行步骤有效；随包 `fullfold-cli` 可执行 |
| 正式扩展 zip | GitHub Release | 本次包含扩展发布 | 扩展使用 `release/extension-version.json` 所登记基线的下一个补丁号，由 `release.yml` 的 `extension` job（Ubuntu）打包上传 `release-extension` artifact，或本机 `scripts/package_release.sh --only-ext` 打包，最终经 `release_merge.py` 合并后由 `release_publish.py` 发布。`scripts/extension_version.py` 校验源码版本与产物。发布后核对包内版本并更新基线 |
| 扩展分发上架 | 待 v0.2.0 统一处理 | 明确要求上架时 | 维护者上传相同版本的正式扩展包，核对简介、权限说明与截图 |
| CI 告警 | GitHub Actions | 持续 | `release.yml`（发版预检 + 候选原包消费/扩展 artifact）与 `ci.yml`（日常快检 + 必过 `Linux compile check` / 夜间全量 / 候选 Linux 单次构建与干净容器验证）失败必须查明后再重跑/重发；Node / action 版本弃用告警在下一个发版窗口内升级，不得静默忽略 |
| 官网下载直链（`website/index.html`） | 仓库内（git） | 每次发版（`--set` 自动改写） | 下载按钮直连 Release 资产名（URL 含 `vX.Y.Z`），必须与应用版本一致；已进登记表 `link_assets`，`version_assets.py --check` 强校验 |

## 截图重拍细则（商店与 README 共用口径）

1. **时机**：代码冻结（在飞分支合入、扩展如变更已升版）之后、从最终构建产出；冻结前的截图一律视为草稿。
2. **窗口**：固定 1360×860 逻辑像素、同一演示图库、同一主题成对（明 / 暗），系统缩放记录在案；不得出现个人用户名、真实图库条目或私人路径。
3. **内容**：覆盖关键卖点界面（图库、阅读器、剪藏入口、设置）；有新功能时同步替换过时段落图。
4. **命名与保管**：统一存仓库外证据目录并按版本归档，不进入 git。

## 与应用内版本的关系

- 应用版本（`Cargo.toml`）与仓库外资产的联动靠本清单人工完成；`--set x.y.z` 只同步仓库内位置，扩展与技能包为独立编号，不会被自动改动。
- 默认发布步骤见 [正式发版](../CONTRIBUTING.md#6-正式发版)。明确要求双端真机验收时，使用 `scripts/release_checklist.py` 生成的检查单。
