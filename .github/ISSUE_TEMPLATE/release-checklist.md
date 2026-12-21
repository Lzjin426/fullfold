---
name: Release checklist
about: 跨设备发版测试清单（设备 A 交棒 → 云端三端 CI → 设备 B 补测 → 发版总闸 → 发版后双端抽查）
title: "Release vX.Y.Z 跨设备发版测试清单"
labels: ["release"]
---

<!--
正式清单不要手写：用脚本按改动自动生成后，粘贴覆盖下面的正文。

  python scripts/release_checklist.py --version vX.Y.Z
  python scripts/release_checklist.py --platform windows   # 或 macos / linux

测试记录只回填在本 Issue，不要提交进 git；导出的清单文件放仓库外临时目录。
-->

## 摘要

- 目标版本 / 对比区间 / 改动文件数：
- 最高风险等级：T0 / T1 / T2；需重编浏览器扩展：是 / 否

> ⚠️ 改过 `extension/**` 或本地桥：设备 B 先 `cd extension && npm ci && npm run build`，再到扩展管理页点刷新。

## 一、设备 A（开发端）交接

- [ ] `python scripts/check.py --full` 全绿（发版前全量校验）
- [ ] `python scripts/hygiene.py --tag <版本>` 通过（发版时必做）
- [ ] 隔离库跑通改动路径（配置目录指向临时目录，不碰真实图库）
- [ ] 未覆盖项写在评论里，交给设备 B 重点补测

## 二、云端三端 CI

- [ ] `hygiene-and-extension` 全绿
- [ ] 三端 Rust 矩阵全绿（Linux / Windows / macOS）

## 三、设备 B 必测清单（由脚本按改动填充）

### Windows

- [ ] （无强制项时写「云端 CI 通过即可」）

### macOS

- [ ] （无强制项时写「云端 CI 通过即可」）

### Linux

- [ ] （无强制项时写「云端 CI 通过即可」）

## 四、发版总闸

- [ ] 版本号与 tag 一致：`python scripts/hygiene.py --tag <版本>` 通过
- [ ] 双端必测全部勾选并写明结论（截图/日志须脱敏）
- [ ] 维护者明确同意后才打 tag 与发布

## 五、发版后双端抽查（必做）

- [ ] `SHA256SUMS.txt` 与全部下载产物逐一比对一致
- [ ] **Windows**：`setup.exe` 安装/卸载正常；卸载后 PATH 无残留、图库不受影响；SmartScreen 提示可继续
- [ ] **macOS**：dmg 挂载/拖入 `/Applications` 正常；ad-hoc 未公证，Gatekeeper 提示与 `xattr` 放行有效
- [ ] 双端随包 `fullfold-cli` 可执行；应用内更新检查与失败降级正常
