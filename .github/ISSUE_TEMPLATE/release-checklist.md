---
name: Release checklist
about: 跨设备发版测试清单（设备 A 交棒 → 云端三端 CI → 设备 B 补测 → 发版总闸）
title: "Release vX.Y.Z 跨设备发版测试清单"
labels: ["release"]
---

<!--
正式清单不要手写：用脚本按改动自动生成后，粘贴覆盖下面的正文。

  python scripts/release_checklist.py --version vX.Y.Z

设备 B 只关心本机平台时可以跑：

  python scripts/release_checklist.py --platform windows   # 或 macos / linux

测试记录只回填在本 Issue，不要提交进 git 仓库；导出的清单文件请放仓库外的临时目录。
-->

## 摘要

- 目标版本：
- 对比区间：
- 改动文件数：
- 最高风险等级：T0 / T1 / T2
- 需重编浏览器扩展：是 / 否

> ⚠️ 只要改过 `extension/**` 或本地桥，设备 B 拉代码后必须先执行
> `cd extension && npm ci && npm run build`，再到浏览器扩展管理页点刷新。

## 一、设备 A（开发端）交接自检

- [ ] `python scripts/check.py` 全绿
- [ ] `python scripts/hygiene.py --tag <版本>` 通过（本次要发版时必做）
- [ ] 本机隔离库跑通本次改动的功能路径（配置目录指向临时目录，不碰真实图库）
- [ ] 已知未覆盖项写在评论区，交给设备 B 重点补测

## 二、云端三端 CI 自动体检

- [ ] `hygiene-and-extension` 全绿（卫生门禁 + 第三方许可 + 扩展测试与构建）
- [ ] `rust (ubuntu-22.04)` 全绿
- [ ] `rust (windows-2022)` 全绿
- [ ] `rust (macos-15)` 全绿

## 三、设备 B（跨平台补测端）必测清单

### Windows

- [ ] （由脚本按改动填充；无强制项时写「云端 CI 通过即可」）

### macOS

- [ ] （由脚本按改动填充；无强制项时写「云端 CI 通过即可」）

### Linux

- [ ] （由脚本按改动填充；无强制项时写「云端 CI 通过即可」）

## 四、发版总闸签收

- [ ] 版本号与 tag 完全一致：`python scripts/hygiene.py --tag <版本>` 通过
- [ ] 双端必测清单全部勾选，Issue 里写明验证结论（若附截图或日志片段须已脱敏、不含本机路径与真实库数据）
- [ ] 维护者明确同意发版
- [ ] 执行打 tag 与发布
- [ ] 发版后双端抽查安装包：能安装、能启动、随包 `fullfold-cli` 可执行
