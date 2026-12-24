# Android FFI 只读链路预集成（本地测试服务）

> **状态更新（2026-12-25）**：本文件是 W16 预集成的历史记录；首版已沿用同一 UniFFI 门面接入自部署 Worker 远程只读（配对 `qp_`→`qm_` 只读凭据、`/v1/library` + `/v1/catalog` manifest/分片、旧 Worker `tree` 降级、L0/L1/L2 缓存、按需正文/内联图/预览、离线缓存），正式路径走 HTTPS Worker；本地测试服务步骤仅作回归/排障参考。现状见 [`../README.md`](../README.md) 与 [`TECH_PLAN.md`](TECH_PLAN.md) §4.2；`crates/android-ffi` 当前 28 项单测通过。

本文件记录 `feat/android-v1` 上的 Rust FFI 只读链路**预集成**：数据层契约、FFI 适配器、最小验证页、生成/注入方式、实测数字与 M3 替换路径。协议与 Rust 门面来自旁路分支 `feat/android-ffi-spike`（`crates/android-ffi`，UniFFI 0.33）；本分支不改同步协议、不接真实云端。

## 1. 边界与结论

- **只读、无云端依赖**：页面与适配器只连接本机只读测试服务（默认 `http://10.0.2.2:8787`，prefix `sync`），不读写真实用户图库/正式配置，不上传、不删除、不触发同步；写方法由测试服务返回 405。
- **预集成可替换**：UI 与控制器只依赖纯 Kotlin 契约 `RemoteReadOnlySource` 与模型；M3 协议到位后以真实云端只读适配器替换 `FfiReadOnlySource`，页面与控制器无需改动。
- **`.so` 不入库、绑定源码入库**：原生库 `libfullfold_android_ffi.so` 由 spike 分支固定 crate + NDK 29 构建后本地注入 `app/src/main/jniLibs/<abi>/`（`.gitignore` 忽略，换机需重建）；生成的 `app/src/main/java/uniffi/fullfold_android_ffi/fullfold_android_ffi.kt` 入库，保证未注入 `.so` 时分支仍可编译、跑 JVM 单测，并在页面显示 `Unavailable` 降级提示。
- **优雅降级**：`.so` 缺失、JNA 加载失败、`UnsatisfiedLinkError`/`LinkageError` 等统一映射为 `RemoteReadError.Unavailable`，不崩溃。

## 2. 架构

| 层 | 文件 | 职责 |
|---|---|---|
| 契约与模型 | `app/src/main/java/com/lzjin/fullfold/data/remote/RemoteReadModels.kt` | `RemoteReadConfig`、`RemoteCatalogItem`、`RemoteCatalogPage`、`RemoteMediaFile`、`RemoteReadError`（8 变体：NotFound/Network/Timeout/Cancelled/Protocol/InvalidConfig/Io/Unavailable）、`RemoteReadOnlySource` 接口、错误映射、`LocalFileVerifier`。不依赖 UniFFI/Android。 |
| FFI 适配器 | `data/remote/FfiReadOnlySource.kt` | `FfiSessionFacade`/`FfiSessionFactory` 门面 + `UniffiSessionFacade`（包装 `ReadSession(ReadConfig)`，`FfiException` 7 变体精确映射）；`FfiReadOnlySource` 在 `Dispatchers.IO` 调用、懒开会话、`cancel()`/`close()`、`.so` 缺失降级。 |
| 控制器 | `data/remote/FfiReadOnlyController.kt` | `StateFlow<FfiReadOnlyState>`（busy/page/items/nextOffset/hasMore/selectedItem/media/mediaVerifiedLocally/error/errorExpected/log）；动作：读取目录、下一页（追加+按 id 去重）、选择条目、打开媒体（落盘 `filesDir/ffi-media` + 本地 SHA-256 复核）、超时/取消/异常测试、清空日志、离开页面；generation 递增丢弃过期结果。 |
| 页面 | `ui/ffi/FfiReadOnlyScreen.kt` | 全屏覆盖层，复用 `FullfoldTheme` token 与 `FfCard`/`FfButton`/`TopBar`/`ReadOnlyBadge`；配置卡、6 个操作按钮、状态/错误卡、目录与条目卡、媒体卡（`BitmapFactory` 解码本地图片预览）、运行日志；全部文案在 `strings.xml`。 |
| 路由与入口 | `AppNavigation.kt`、`MainViewModel.kt`、`FullfoldApp.kt`、`ui/SettingsScreen.kt`、`ui/SettingsSyncCards.kt` | `OverlayRoute.FfiReadOnly`；设置页「演示与模拟」卡新增「FFI 只读链路（本地测试服务）」入口；返回键/顶栏返回关闭覆盖层回设置，离开时取消并关闭会话。 |

### 2.1 分页与 generation 语义

- **读取目录**：新建会话，`fetchCatalog(0, pageSize)`（pageSize 默认 2，钳制 1..20），绑定一次已校验提交（`head → commit → tree`）；重置列表与媒体。
- **下一页**：复用同一会话（同一提交快照），请求 `fetchCatalog(nextOffset, pageSize)` 并**追加**（按 id 去重）；`nextOffset = page.offset + max(page.pageSize, page.items.size)`；空页/越界后 `hasMore=false`，再点仅记 `NEXT_OUT_OF_RANGE` 日志、不发请求。界面展示 `offset/itemsTotal`、已加载条数、`requests` 与 `elapsed`。
- **超时测试**：prefix `stall`，`timeoutMs=600`（服务端延迟 2500ms）；期望 `Timeout`。
- **取消测试**：prefix `slow`（服务端延迟 1200ms），约 150ms 后调用 `cancel()`；期望 `Cancelled`（协作式取消：在途请求返回后丢弃结果）。
- **异常测试**：prefix `missing`（缺 `head.json`）；期望 `NotFound` 或 `Network`。
- **generation**：每个新动作递增 generation 并取消前一协程；异步结果返回时 generation 已变（被新请求取代或已离开页面）则丢弃且不覆盖 UI（记 `STALE_DROPPED`）。测试会话源在测试结束/失败后立即释放，避免被后续动作复用。

### 2.2 权限与网络安全配置

FFI 连接本机测试服务需要 `android.permission.INTERNET`（普通权限，无运行时弹窗）。明文 HTTP 仅通过 `res/xml/network_security_config.xml` 限定到 `10.0.2.2`、`127.0.0.1`、`localhost`，其他域名保持平台默认 HTTPS；不使用全局 `usesCleartextTraffic`。这是预集成新增项，正式云端只读适配器应走 HTTPS/TLS 并复查权限声明。

## 3. 生成与注入

在 spike worktree（只读其源码，仅运行脚本）执行：

```bash
cd "<spike-worktree>"   # feat/android-ffi-spike
ANDROID_HOME="C:/Users/alice/AppData/Local/Android/Sdk" \
ANDROID_NDK_HOME="C:/Users/alice/AppData/Local/Android/Sdk/ndk/29.0.14206865" \
bash android/scripts/build_rust.sh all
```

产物：`android/app/src/main/jniLibs/{x86_64,arm64-v8a}/libfullfold_android_ffi.so`（未 strip 4,053,440 B / 4,231,368 B；APK 内由 NDK `llvm-strip` 后 2,998,816 B / 2,704,808 B）与 `android/app/src/main/java/uniffi/fullfold_android_ffi/fullfold_android_ffi.kt`（80,603 B）。注入到本分支：

```bash
cp <spike>/android/app/src/main/jniLibs/x86_64/libfullfold_android_ffi.so    android/app/src/main/jniLibs/x86_64/
cp <spike>/android/app/src/main/jniLibs/arm64-v8a/libfullfold_android_ffi.so android/app/src/main/jniLibs/arm64-v8a/
cp <spike>/android/app/src/main/java/uniffi/fullfold_android_ffi/fullfold_android_ffi.kt \
   android/app/src/main/java/uniffi/fullfold_android_ffi/
```

`.so` 不入库（`android/.gitignore`: `app/src/main/jniLibs/`）；绑定源码保持原样入库。构建脚本已注入 16KB 页对齐 `RUSTFLAGS`（`-Wl,-z,max-page-size=16384`）。

### 3.1 Gradle / 打包 / R8

- `gradle/libs.versions.toml`：新增 `jna = "5.17.0"` 与 `net.java.dev.jna:jna`。
- `app/build.gradle.kts`：`implementation(libs.jna) { artifact { type = "aar" } }`；`ndkVersion = "29.0.14206865"`；`defaultConfig.ndk.abiFilters = ["x86_64", "arm64-v8a"]`（正式发版 arm64-only 后续按决策调整）；`packaging.jniLibs.useLegacyPackaging = false`；保留既有 release R8/shrink 与 debug 签名注释。
- `app/proguard-rules.pro`：保留 `uniffi.**`、`com.sun.jna.**` 类/接口与 `* implements com.sun.jna.Library`（均带 `{ *; }`，否则 R8 会丢弃 JNA `Pointer.peer` 字段导致 release 运行报 `Can't obtain peer field ID for class com.sun.jna.Pointer`），并 `-dontwarn java.awt.**`、`javax.swing.**`。

## 4. 本地测试服务

```bash
python <spike>/android/tools/test_service.py --port 8787 \
  --catalog-size 5 --log <evidence>/service-5.log   # 分页：5 条、pageSize 2 → 3 页
# 默认（不带 --catalog-size）= shared-mock 双条目样本（608 B PNG）；
# 同脚本的 /slow（1200ms）、/stall（2500ms）、/missing（404）前缀供超时/取消/异常测试。
```

模拟器经 `10.0.2.2:8787` 访问宿主机服务；测试后必须停止服务释放 8787。

## 5. 验证结果（2026-12-24，emulator-5554 / ff_phone，API 35 x86_64）

### 5.1 自动测试

- `./gradlew :app:testDebugUnitTest --no-daemon`：**50/50 通过**（既有 23 + 新增 27：`FfiReadOnlySourceTest` 10、`FfiReadOnlyControllerTest` 17）。覆盖：8 类错误映射（含真实 `FfiException` 7 变体与 `Unavailable` 降级）、分页状态机（首屏/下一页追加/去重/空页/越界）、generation 丢弃过期结果与离开页面、超时/取消/异常测试、打开媒体与本地 SHA 校验、日志上限与清空。
- JVM 单测不依赖 Android 运行时与 `.so`（fake 门面/源）。

### 5.2 模拟器实测（debug APK）

| 场景 | 结果 |
|---|---|
| 分页（5 条目录，pageSize 2） | 读取目录：`entries=11 · items=5 · offset=0 · pageSize=2 · requests=5 · elapsed=2339ms`（2 条，均「已校验 ✓」）；下一页：`offset=2 · requests=7 · elapsed=788ms`（追加至 4/5）；再下一页：`offset=4 · requests=8 · elapsed=422ms`（5/5，`下一页` 禁用，再点不发请求）。服务端日志逐条对应 `head/commit/tree/5×item.json`。 |
| 打开媒体 | 首条 `cap_m2syn_000001`：`1732 B · image/png`，`requests=10`（8 目录 + item.json 539 B + 媒体 1732 B），`elapsed=793ms`；Rust 校验 `verified=true`，sha256 `1b160df3964b0ad771a52fc9cc0c955c8714b462bbc096529b1559dd458151a6` 与源一致；本地 SHA-256 复核通过；落盘 `files/ffi-media/cap_m2syn_000001.png`（1732 B）；`BitmapFactory` 解码预览图正常显示。 |
| 超时测试 | prefix `stall`，timeout 600ms vs 服务端 2500ms：页面显示「符合预期：超时（TimedOut）」，详情 `request timed out`；服务端日志 `/stall/head.json -> 200 duration_ms=2500`。 |
| 取消测试 | prefix `slow`，+150ms 调 `cancel()`：页面显示「符合预期：已取消（Cancelled）」；服务端日志 `/slow/head.json -> 200 duration_ms=1201`，结果丢弃。 |
| 异常测试 | prefix `missing`：页面显示「符合预期：未找到（NotFound）」；服务端日志 `/missing/head.json -> 404`。 |
| 日志 | `logcat -b crash` 为空，`FATAL EXCEPTION|ANR in com.lzjin.fullfold` 命中 0。 |

截图（仓库外 `android-evidence/ui-ffi-integration/`）：`01-ffi-initial.png`、`02-catalog-page1.png`、`03-catalog-page2.png`、`04-catalog-page3.png`、`05-media.png`、`06-timeout.png`、`07-cancel.png`、`08-error.png`。

### 5.3 release（R8）验证

- 首轮 release 暴露 R8 丢弃 JNA 字段（`Can't obtain peer field ID for class com.sun.jna.Pointer`）；补齐 `{ *; }` 后重建并实测通过。
- 安装 release APK 到 5554：读取目录 `entries=11 · items=5 · offset=0 · pageSize=2 · requests=5 · elapsed=2331ms`；打开媒体 `1732 B`、`verified=true`、本地 SHA 复核通过、`requests=7 · elapsed=978ms`，图片预览正常。`logcat -b crash` 为空，FATAL/ANR 0。截图 `09-release-catalog.png`、`10-release-media.png`。

### 5.4 体积与对齐

| 产物 | 基线（W14） | 本次（W16） | 增量 |
|---|---|---|---|
| `app-debug.apk` | 43,543,082 B | **51,003,492 B**（sha256 `c1d596fec827c5b9fe01041b0371a3b7e184211f7f906b6b10b0b834858d43b0`） | +7,460,410 B |
| `app-release.apk` | 5,313,545 B | **11,630,401 B**（sha256 `ce7021e76b20bdb1a739f48d48c08d690791698b04bc3f5767663d1fbae228c8`） | +6,316,856 B |

- release 增量 ≈ 双 ABI 原生库 6,006,576 B（`libfullfold_android_ffi.so` 2,998,816 + 2,704,808；`libjnidispatch.so` 116,904 + 165,992；`libandroidx.graphics.path.so` 10,104 + 9,952）+ R8 后 JNA/UniFFI 代码约 0.31 MB。`.so` 均 stored（未压缩）。
- `zipalign -c -P 16 -v 4 app-release.apk`：`Verification successful`（exit 0）；`.so` 的 16KB 对齐由 `build_rust.sh` RUSTFLAGS 保证（同 spike 的 LOAD `0x4000` 核验）。
- 正式发版建议：ABI 拆分/arm64-only（见 `TECH_PLAN.md` §10 与 spike M2 报告），可去掉 x86_64 三库（约 3.13 MB）与进一步裁剪 TLS 栈。

## 6. M3 替换路径与待办

> **现状（2026-12-25）**：第 1–2 条的正式远端适配已实现为 `WorkerRemoteClient` / `WorkerSessionFacade` / `RemoteLibraryRepository`（`worker_v1`，只读 `qm_` 凭据、catalog/manifest + legacy tree 降级、L0/L1/L2 缓存、按需正文/内联图/预览与离线缓存）；第 3–4 条的 ABI/缓存治理仍按计划推进。下文保留为 W16 当时的替换规划。

1. **替换适配器**：实现 `RemoteReadOnlySource` 的真实云端只读适配器（对接正式同步协议/凭据），在 `FfiReadOnlyController` 的 `sourceFactory` 处注入口；UI 页面可演进为正式图库/目录数据源，或由控制器下沉到 `LibraryRepository` 的远端实现。
2. **正式协议**：目录/预览对象（`TECH_PLAN.md` §6.1）、只读凭据（§6.2）与 TLS 信任根仍需 M3 决策；当前门面只暴露已校验提交分页与媒体落盘。
3. **ABI 与体积**：正式发版评估 arm64-only/App Bundle、TLS feature 收口与 protocol 拆 crate（spike M2 报告估算）。
4. **持久化**：当前媒体仅落到 `filesDir/ffi-media` 供验证，无缓存淘汰/索引；正式实现需按 L0–L3 缓存分层与上限管理（`TECH_PLAN.md` §5）。
5. **验证页定位**：本页仅供预集成/回归验收，不进入正式用户路径；入口位于设置「演示与模拟」卡。
