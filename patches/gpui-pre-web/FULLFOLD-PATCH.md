# Fullfold 本地补丁说明

本目录是 `gpui-pre-web 0.3.15`（crates.io）的逐字节副本，仅包含以下三处改动，
用于网页演示版的**真透明画布**（左侧栏露出 iframe 外的 `backdrop-filter` 毛玻璃背板）。
该 crate 只出现在 wasm 依赖图中，桌面端构建不受影响。

## 改动（均在 `src/window.rs`）

1. `WebWindow::new` 的 `WgpuSurfaceConfig.transparent` 由 `false` 改为 `true`，
   让 wgpu surface 允许透明合成。
2. `set_background_appearance` 不再空实现，改为调用
   `WgpuRenderer::update_transparency(background != Opaque)`。
3. `background_appearance` 记录并返回最近一次设置的外观（透明窗口下禁用次像素文字）。

上游 gpui-pre-wgpu 已具备透明合成能力（PreMultiplied alpha mode、透明清屏），
本补丁只是把网页窗口接上这条路径。

## 维护

- 升级 `gpui-kit` / `gpui-pre-web` 时：重新从 registry 复制同版本源码，重放上述三处改动，
  确认浏览器画布透明仍生效后，再更新 `Cargo.toml` 中的 `[patch.crates-io]`。
- 若上游开始支持可配置的透明画布，优先删除本目录并移除 workspace 的 `[patch.crates-io]`。

许可证：Apache-2.0（随目录附 `LICENSE-APACHE`，与上游一致）。
