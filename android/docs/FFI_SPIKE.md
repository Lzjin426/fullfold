# Android Rust FFI 只读最小链路 Spike 记录

> 分支 `feat/android-ffi-spike`（基线 `98a21bef` / `feat/v0110-cloud-sync`）。本文件只记录已验证事实与复现入口；证据（构建日志、.so/APK 体积、截图、服务请求日志）存放在仓库外 `android-evidence/ffi-spike/`。

## 1. 选型与固定版本

| 项 | 取值 |
|---|---|
| 绑定方案 | **UniFFI 0.33.0**（proc-macro，无 UDL；未走 JNI 兜底） |
| Kotlin 运行时 | **JNA 5.17.0 AAR**（UniFFI 0.33 生成绑定依赖 `com.sun.jna` direct mapping + `com.sun.jna.internal.Cleaner`；同步接口不依赖 kotlinx-coroutines） |
| Android NDK | **29.0.14206865**（`sdkmanager "ndk;29.0.14206865"`，约 2.4 GB） |
| Rust target | `x86_64-linux-android`、`aarch64-linux-android`（rustup target add；工具链 1.100.1） |
| 构建方式 | 不用 cargo-ndk：`android/scripts/build_rust.sh` 直接注入 NDK clang/ar 与 16 KB 页对齐 `RUSTFLAGS`，再以 host `uniffi-bindgen` 从 `.so` 元数据生成 Kotlin |
| Android 工程 | `android/` 最小骨架（AGP 9.5.3 / Gradle 9.6.0 / Kotlin 2.2.20 / Compose BOM 2026.12.00；包名 `com.lzjin.fullfold.spike`，targetSdk 37，minSdk 29） |

关键命令：

```sh
# 1) 构建 Rust 动态库 + 生成 Kotlin 绑定（默认 x86_64；all 同时编 arm64-v8a）
ANDROID_HOME=... android/scripts/build_rust.sh x86_64-linux-android
# 2) 启动只读本地测试服务（shared-mock 合成样本；仅 GET/HEAD，写方法 405）
python android/tools/test_service.py --port 8787 --log <evidence>/service-8787.log
# 3) 构建并安装 APK（模拟器经 10.0.2.2:8787 访问宿主测试服务）
cd android && ./gradlew :app:assembleDebug
adb -s emulator-5554 install -r app/build/outputs/apk/debug/app-debug.apk
adb -s emulator-5554 shell am start -n com.lzjin.fullfold.spike/.MainActivity
```

## 2. FFI 边界（`crates/android-ffi`）

- 复用 `fullfold-core::sync::protocol`：`Head/Commit/Tree/TreeEntry/FileIndex/ObjectKey`、`verify_object_for_key`、`verify_object`、`chunk_plan`、`sha256_hex`。**不**调用 `SyncEngine::sync_once` / `build_remote_snapshot`，不扫本机图库、不写入或上传任何远端对象。
- `ReadSession(ReadConfig)`（UniFFI Object）：
  - `fetch_catalog(offset, page_size) -> CatalogPage`：首次调用校验 `head.json → m/<commit> → t/<tree>` 并绑定快照（一次读取绑定一个已校验提交）；页大小硬上限 20，串行拉取该页 `item.json`（`o/<sha>` 校验后解析 `id/title/kind/source_url`）。
  - `fetch_media(item_id, dest_dir) -> MediaFile`：校验 `item.json` 声明的 `sha256/bytes` 与树条目、对象字节哈希一致；先写 `dest_dir/.<id>.<pid>.part` 再原子改名 `dest_dir/<id>.<ext>`；FFI 只回传路径与小元数据。
  - `cancel()`：任意线程置位 `AtomicBool`（不阻塞）；每个请求前、响应后、落盘前检查，已取消任务丢弃结果且不提交文件。
- 超时：`ureq::Agent` 连接/整请求双超时（`timeout_ms` 50–120000），映射 `FfiException.TimedOut`；取消映射 `FfiException.Cancelled`；HTTP 404 → `NotFound`，401/403/5xx → `Network`，哈希/规范字节/越界 → `Protocol`，本机读写 → `Io`。
- 并发=1：会话内部 `Mutex` 串行执行；Kotlin 在 `Dispatchers.IO` 调用，UI 用递增 generation 兑掉过期结果。
- 反向补齐：`fetch_media` 也支持 `chunked` 条目（FileIndex + 顺序 `c/<sha>` 校验），单对象读取上限 64 MiB、`item.json` 4 MiB。

## 3. 实测结果（x86_64 模拟器）

- **宿主机单测**（`cargo test -p fullfold-android-ffi --locked`）：8/8 通过（目录+媒体校验、篡改媒体/树拒绝且不落盘、超时收敛、在途取消丢弃结果、页大小钳制/分页、非法配置、缺对象 NotFound）。
- **跨语言协议互通**：`cargo run -p fullfold-android-ffi --example read_remote -- http://127.0.0.1:8788 sync <dir>` 成功校验 Python 测试服务按 `fullfold-sync/1` 规范 JSON 生成的对象并落盘两张合成图。
- **真机/模拟器**（emulator-5554，API 35，x86_64）：
  - APK 冷启动 `am start -W` 约 687ms（Displayed +687ms）；JNA `libjnidispatch.so` 正常从 APK 加载，无 `UnsatisfiedLinkError`。
  - 点击「读取目录」：`head.seq=1`、`commit=cb0ba5ca…`、`tree=8a747eac…`、`entries=5`、`items=2`、`requests=5`，页面显示两条真实解析条目（中文「晨雾渐变 · 中文示例图片」/ 英文「Morning Mist Gradient · English Sample Image」），均标记「已校验 ✓」。
  - 点开第一条：服务收到 `o/<item.json sha>` 与 `o/a4b52ba6…`（608 B PNG）；`run-as` 核对落盘文件 `files/media/cap_01j9samp1e0000000000000201.png` 为 608 字节且 SHA-256 与源一致 `a4b52ba675e0717c6c3afa0994a7a0f16dc936a695e78ece5d0d60b6b3751272`。
  - 目录读取实测 `elapsed≈2498ms`（5 次独立短连接，每次约 500ms：模拟器 10.0.2.2 端口转发每条新连接固有延迟；服务端处理 0ms）。这是「每对象一条 GET」在小样本就可见的延迟成本，M2/M3 需按此估算请求数与首屏耗时。
- **体积**：x86_64 `libfullfold_android_ffi.so` release = **4,053,440 字节（3.87 MiB）**（未 strip）；debug APK（含 x86_64 .so、JNA 全 ABI）约 37.9 MB（`app-debug.apk`）。arm64 `.so` 与 strip 后体积待补测。

## 4. 遇到的障碍与解法

1. **UniFFI 0.33 错误变体字段名 `message` 触发生成 Kotlin 编译失败**：`FfiException` 子类同时生成 `override val message` 与字段 `val message`，Kotlin 报 `Overload resolution ambiguity`。**解法**：错误载荷字段改名 `detail`（Kotlin 侧 `error.detail`），并在 Rust `FfiError` → Kotlin 类名实际为 `FfiException`（生成器自动追加 `Exception`）处按其实际命名导入。
2. **ndk-build 外的链接配置**：仓库无 cargo-ndk；通过 `CC_<triple>` / `AR_<triple>` / `CARGO_TARGET_<TRIPLE>_LINKER` 指向 NDK r29 `x86_64-linux-android29-clang.cmd` 与 `llvm-ar.exe` 直接构建，`RUSTFLAGS` 加 `-Wl,-z,max-page-size=16384`（16 KB 页）与 `--gc-sections`。
3. **ktlint 缺失**：`uniffi-bindgen` 生成后尝试 ktlint 格式化失败并给出 warning，不影响生成文件编译。
4. **Gradle 提示无法 strip `libfullfold_android_ffi.so` / `libjnidispatch.so`**：未把 NDK `llvm-strip` 加入 PATH；APK 按原样打包，后续可加 `-C strip=symbols` 或在 Gradle 配置 NDK 目录。

## 5. 未完成 / 后续

- 尚未实测：`aarch64-linux-android` 构建与 `.so` 体积、release/strip APK 体积；APK 内容清单（JNA 多 ABI 冗余占位）。
- 「取消测试」与「超时测试」按钮已实现（`slow` 1200ms / `stall` 2500ms 模式），待上机截图与日志归档；宿主机单测已覆盖同一语义。
- 文档内体积与耗时为当前已采集数字；完整证据清单需补 README 索引到 `android-evidence/ffi-spike/`。
- `fullfold-core` 整库编入导致 `.so` 偏大：依赖裁剪点 = 拆分 `sync/protocol` 为无 SQLite/图片/渲染器依赖的独立 crate，去掉 bundled SQLite、resvg/usvg、image、rustls/ring（本地测试仅用 http；后续 TLS 需求单独评估）。
