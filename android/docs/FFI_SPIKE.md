# Android Rust FFI 只读最小链路 Spike 记录

> 分支 `feat/android-ffi-spike`（基线 `98a21bef` / `feat/v0110-cloud-sync`）。本文件只记录已验证事实与复现入口；证据（构建日志、.so/APK 体积、截图、服务请求日志）存放在仓库外 `android-evidence/ffi-spike/`，完整清单见该目录 `INDEX.md`。

## 1. 选型与固定版本

| 项 | 取值 |
|---|---|
| 绑定方案 | **UniFFI 0.33.0**（proc-macro，无 UDL；未走 JNI 兜底） |
| Kotlin 运行时 | **JNA 5.17.0 AAR**（UniFFI 0.33 生成绑定依赖 `com.sun.jna` direct mapping + `com.sun.jna.internal.Cleaner`；同步接口不依赖 kotlinx-coroutines） |
| Android NDK | **29.0.14206865**（`sdkmanager "ndk;29.0.14206865"`，约 2.4 GB；`app/build.gradle.kts` 的 `ndkVersion` 也固定为该版本，供 AGP 调 `llvm-strip`） |
| Rust target | `x86_64-linux-android`、`aarch64-linux-android`（rustup target add；工具链 1.100.1） |
| 构建方式 | 不用 cargo-ndk：`android/scripts/build_rust.sh` 直接注入 NDK clang/ar 与 16 KB 页对齐 `RUSTFLAGS`，再以 host `uniffi-bindgen` 从 `.so` 元数据生成 Kotlin |
| Android 工程 | `android/` 最小骨架（AGP 9.5.3 / Gradle 9.6.0 / Kotlin 2.2.20 / Compose BOM 2026.12.00；包名 `com.lzjin.fullfold.spike`，targetSdk 37，minSdk 29；`abiFilters = x86_64, arm64-v8a`） |
| release 配置 | `isMinifyEnabled = true` + `isShrinkResources = true` + debug 签名（仅便于模拟器安装实测）；`proguard-rules.pro` 保留 `uniffi.**`、`com.sun.jna.**` 与 `* implements com.sun.jna.Library`（JNA direct mapping 靠反射，R8 不能改名/裁剪） |

关键命令：

```sh
# 1) 构建 Rust 动态库 + 生成 Kotlin 绑定（参数可为 x86_64-linux-android / aarch64-linux-android / all）
ANDROID_HOME=... android/scripts/build_rust.sh aarch64-linux-android
# 2) 启动只读本地测试服务（shared-mock 合成样本；仅 GET/HEAD，写方法 405）
python android/tools/test_service.py --port 8787 --log <evidence>/service-8787-final.log
# 3) 构建 APK（两种 ABI + R8 release），模拟器经 10.0.2.2:8787 访问宿主测试服务
cd android && ./gradlew :app:assembleDebug :app:assembleRelease
adb -s emulator-5554 install -r app/build/outputs/apk/debug/app-debug.apk
adb -s emulator-5554 shell am start -W -n com.lzjin.fullfold.spike/.MainActivity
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

## 3. 实测结果

### 3.1 宿主机

- **单测**（`cargo test -p fullfold-android-ffi --locked`）：8/8 通过（目录+媒体校验、篡改媒体/树拒绝且不落盘、超时收敛、在途取消丢弃结果、页大小钳制/分页、非法配置、缺对象 NotFound），耗时 0.61s。
- **跨语言协议互通**：`cargo run -p fullfold-android-ffi --example read_remote -- http://127.0.0.1:8788 sync <dir>` 成功校验 Python 测试服务按 `fullfold-sync/1` 规范 JSON 生成的对象并落盘两张合成图。

### 3.2 模拟器（x86_64，API 35）

- **启动耗时**：debug APK 在 `emulator-5554` 冷启动 `am start -W` = **798ms**（上一轮 687ms）；release APK 在 `emulator-5556` 冷启动 = **397ms**。JNA `libjnidispatch.so` 正常从 APK 加载，无 `UnsatisfiedLinkError`。
- **读取目录**：`head.seq=1`、`commit=cb0ba5ca…`、`tree=8a747eac…`、`entries=5`、`items=2`、`requests=5`，页面显示两条真实解析条目（中文「晨雾渐变 · 中文示例图片」/ 英文「Morning Mist Gradient · English Sample Image」），均标记「已校验 ✓」。实测 `elapsed≈2109ms`（debug 手机）/ `2538ms`（release 平板）；5 次独立短连接、每次约 500ms 是模拟器 `10.0.2.2` 端口转发的固有延迟（服务端处理 0ms）。每对象一条 GET 的延迟成本 M2/M3 需计入请求数与首屏耗时。
- **读取媒体**：点开第一条后服务收到 `o/<item.json sha>` 与 `o/a4b52ba6…`（608 B PNG），`requests=7`、`elapsed=732ms`；`run-as` 核对落盘 `files/media/cap_01j9samp1e0000000000000201.png` 为 608 字节且 SHA-256 与源一致 `a4b52ba675e0717c6c3afa0994a7a0f16dc936a695e78ece5d0d60b6b3751272`；页面显示解码后的渐变图。
- **release APK（R8）实测**：`emulator-5556` 安装 `app-release.apk` 后「读取目录」成功（`entries=5 · items=2`，两条「已校验 ✓」），证明保留规则足够、未裁掉 JNA/UniFFI 反射目标。
- **日志**：debug 与 release 两次运行 `logcat -b crash` 为空，`FATAL EXCEPTION|ANR in` 命中 0 条。

### 3.3 取消 / 超时语义与上机实测

页面三个按钮「读取目录 / 取消测试 / 超时测试」，测试通过/失败后以绿色状态行（`strings.xml` 资源化）与日志同时呈现。

| 路径 | 配置 | 实测结果 | 服务端日志 |
|---|---|---|---|
| 取消 | `prefix=slow`（每请求延迟 1200ms），`timeout_ms=4000`，+150ms 调 `cancel()` | 抛出 `FfiException.Cancelled`，页面耗时 **1206ms**，结果丢弃、不渲染、不落盘 | `/slow/head.json -> 200 duration_ms=1200` |
| 超时 | `prefix=stall`（延迟 2500ms），`timeout_ms=600` | 抛出 `FfiException.TimedOut`，页面耗时 **607ms**，无结果提交 | `/stall/head.json -> 200 duration_ms=2500`（服务端跑完延迟，客户端已断开） |

**语义结论**：`cancel()` 是协作式标志位，不打断正在阻塞的 HTTP 读；在途请求会等到本次响应或 `timeout_ms` 到期后立刻检查标志并丢弃结果。因此取消响应时间 ≤ 当前请求超时，而非 150ms 立即返回；M2 若要求秒级中断大对象下载，需要可中断传输（分块读 + 取消句柄，或更低单请求超时）。超时则在 `timeout_ms` 到期即返回，误差约 7ms。

### 3.4 体积

| 产物 | 未 strip | strip 后 |
|---|---|---|
| `libfullfold_android_ffi.so` x86_64 | 4,053,440 B（3.87 MiB） | 2,998,816 B（2.86 MiB） |
| `libfullfold_android_ffi.so` arm64-v8a | 4,231,368 B（4.04 MiB） | 2,704,808 B（2.58 MiB） |
| `app-debug.apk`（x86_64+arm64-v8a，stripped `.so`） | — | 40,877,740 B（38.98 MiB）；仅 x86_64 时为 37,874,234 B |
| `app-release.apk`（R8 + shrinkResources，两 ABI，debug 签名） | — | 7,860,960 B（7.50 MiB）；`classes.dex` 1,641,324 B（debug 多 dex 合计约 33.4 MB） |

- arm64-v8a 目标已交叉编译并打进两版 APK（`uniffi-bindgen` 从 arm64 `.so` 生成同一份 Kotlin 绑定），但**尚未在 arm64 真机上运行**（当前只有 x86_64 AVD）。
- 体积构成：release APK 中两份原生库合计约 5.7 MB（stripped），其余为 dex 与资源；debug APK 的大头是未压缩 dex（约 33 MB）。
- `libjnidispatch.so`（JNA AAR 自带，arm64 165,992 B / x86_64 116,904 B）Gradle 提示无法再 strip，按原样打包，影响可忽略。

## 4. 遇到的障碍与解法

1. **UniFFI 0.33 错误变体字段名 `message` 触发生成 Kotlin 编译失败**：`FfiException` 子类同时生成 `override val message` 与字段 `val message`，Kotlin 报 `Overload resolution ambiguity`。**解法**：错误载荷字段改名 `detail`（Kotlin 侧 `error.detail`），并在 Rust `FfiError` → Kotlin 类名实际为 `FfiException`（生成器自动追加 `Exception`）处按其实际命名导入。
2. **ndk-build 外的链接配置**：仓库无 cargo-ndk；通过 `CC_<triple>` / `AR_<triple>` / `CARGO_TARGET_<TRIPLE>_LINKER` 指向 NDK r29 `*-linux-android29-clang.cmd` 与 `llvm-ar.exe` 直接构建，`RUSTFLAGS` 加 `-Wl,-z,max-page-size=16384`（16 KB 页）与 `--gc-sections`。
3. **ktlint 缺失**：`uniffi-bindgen` 生成后尝试 ktlint 格式化失败并给出 warning，不影响生成文件编译。
4. **Gradle 无法 strip `.so`**：原先未声明 NDK 版本，APK 包入未 strip 的 4.05 MB 库。**解法**：`app/build.gradle.kts` 固定 `ndkVersion = "29.0.14206865"`，`stripDebug/ReleaseDebugSymbols` 用 NDK `llvm-strip` 将两 ABI 分别降到 2,998,816 B / 2,704,808 B。
5. **R8 对 JNA/UniFFI 的保留**：JNA direct mapping 通过反射绑定接口方法。`proguard-rules.pro` 显式 keep `uniffi.**`、`com.sun.jna.**`、`* implements com.sun.jna.Library`，已在 release APK 上实测「读取目录」通过。
6. **Compose 文本 `&lt;` 被原样显示**：`Text("…o/&lt;sha256&gt;…")` 不是 XML 上下文，会直接渲染 `&lt;`。**解法**：移入 `strings.xml`（XML 中写 `&lt;`，运行时得到 `<`），Compose 侧用 `stringResource(...)`，截图确认显示 `o/<sha256>`。

## 5. 未完成 / 后续

- **arm64 真机运行未验**：仅验证了交叉编译、strip 与打包体积；需在 arm64 真机（或 arm64 系统镜像 AVD）上安装 release APK 复跑目录/媒体/取消/超时。
- **release 签名**：当前为模拟器实测沿用 debug 签名，正式工程需换成 release keystore。
- **取消可中断性**：见 3.3，如 M2 对大对象取消延迟敏感，需改为可中断传输。
- **`.so` 裁剪**：`fullfold-core` 整库编入导致单 ABI stripped 仍约 2.6–2.9 MiB；裁剪点 = 拆分 `sync/protocol` 为无 SQLite/图片/渲染器依赖的独立 crate，去掉 bundled SQLite、resvg/usvg、image、rustls/ring（本地测试仅用 http；后续 TLS 需求单独评估）。
- 证据索引：`android-evidence/ffi-spike/INDEX.md`（本文件所有数字与截图对应的文件名）。

## 6. M2 环境基线（API 29 + 16KB 页）

> 证据与清单：仓库外 `android-evidence/m2-env/INDEX.md`（日志、截图、UI dump、readelf/zipalign 输出，不入 git）。采集时间 2026-12-24 18:44–18:52（UTC+8）。

### 6.1 系统镜像与 AVD

| AVD | 端口 | 系统镜像包（sdkmanager） | rev | 设备参数 |
|---|---|---|---|---|
| `ff_api29` | 5558 | `system-images;android-29;google_apis;x86_64` | 13 | pixel_7 轮廓，x86_64，1080×2400@420，RAM 2048M，data 6 GiB |
| `ff_16k` | 5560 | `system-images;android-35;google_apis_ps16k;x86_64` | 5 | 同上（pixel_7，RAM 2048M，data 6 GiB） |

- 启动参数：`emulator -avd <name> -port <5558|5560> -no-snapshot -gpu swiftshader_indirect -no-boot-anim -no-window`；约 18:46:50 启动，`sys.boot_completed=1` 分别于 18:47:08（约 18s）与 18:47:22（约 32s）。
- 未使用/未触碰既有 `emulator-5554`（ff_phone）与 `emulator-5556`（ff_tablet）。

### 6.2 环境实测

| 项 | `emulator-5558`（ff_api29） | `emulator-5560`（ff_16k） |
|---|---|---|
| `ro.build.version.sdk` / release | 29 / 10 | 35 / 15 |
| build fingerprint | `google/sdk_gphone_x86_64/generic_x86_64:10/QSR1.211112.011/13135432:userdebug/dev-keys` | `google/sdk_gphone16k_x86_64/emu64xa16k:15/AE3A.240806.043/12960925:userdebug/dev-keys` |
| 页大小实测 | `getconf PAGE_SIZE` = 4096 | `getconf PAGE_SIZE` = **16384**；`ro.product.cpu.pagesize.max=16384` |
| 屏幕/密度 | 1080×2400 / 420 | 1080×2400 / 420 |

### 6.3 16KB 对齐核查（NDK 29 `llvm-readelf -l` / build-tools 37.0.0 `zipalign`）

| 产物 | `LOAD` 段数 | 各段 `Align` | 结论 |
|---|---|---|---|
| `jniLibs/x86_64/libfullfold_android_ffi.so` | 4 | 全部 `0x4000` | 通过 |
| `jniLibs/arm64-v8a/libfullfold_android_ffi.so` | 4 | 全部 `0x4000` | 通过 |
| APK 内 `lib/{x86_64,arm64-v8a}/libjnidispatch.so`（JNA 5.17.0） | 2 | 全部 `0x4000` | 通过 |
| APK 内 `lib/{x86_64,arm64-v8a}/libandroidx.graphics.path.so` | 3 | 全部 `0x4000` | 通过 |
| `app-release.apk`（7,860,960 B）`zipalign -c -P 16 -v 4` | — | 6 个 `.so` 全部 `(OK)`，`Verification successful`（exit 0） | 通过 |

- 本分支 `android/scripts/build_rust.sh` 已注入 `-C link-arg=-Wl,-z,max-page-size=16384`，FFI `.so` 与 JNA 原生库原生满足 16KB 页，**无需改动代码**。

### 6.4 上机实测（release APK，x86_64）

- 安装：两台 `adb install -r app-release.apk` 均 `Success`。
- 冷启动（`am start -W`，`LaunchState: COLD`）：5558 `TotalTime=879ms / WaitTime=888ms`；5560 首次 `1008ms / 1019ms`，`am force-stop` 后重跑 `316ms / 318ms`。
- 读取目录（点击「读取目录」）：两台均返回 `head.seq=1`、`commit=cb0ba5ca…`、`tree=8a747eac…`、`entries=5 · items=2 · page=2`、`requests=5`，两条条目（中文/英文样本）均显示「已校验 ✓」，页面 `elapsed`：5558 = **63ms**，5560 = **2461ms**（16KB 镜像 x86_64 上 5 次短连接约 500ms/次）。
- 日志：清空日志后应用运行期间两台 `logcat -b crash` 为空、`FATAL EXCEPTION|ANR in` 命中 0 条。16KB 镜像启动后前 1 分钟存在系统组件崩溃（`nexuslauncher` SIGSEGV、GMS `lowpool[1]`、DeviceDoctor），与本应用无关；期间本应用进程存活、界面正常。
- 现象备注：`ff_16k` 首次启动后单次 `input tap` 数次未触发点击（同一坐标后来多点/重新前台后正常，且同期系统设置页点击正常），判断为启动后系统繁忙期的输入时序问题而非应用问题。测试服务（端口 8787）验证后已停止。
- AVD 状态：`emulator-5558` 与 `emulator-5560` 测试完成后保持运行，供后续 worker 复用。

### 6.5 未决项

- arm64 真机运行未验（同第 5 节）。
- 16KB 镜像仅验证 x86_64 页大小与目录读取；arm64 16KB 设备/镜像上的 FFI + JNA 运行与媒体落盘仍待验。
- 16KB 镜像上 5 次短连接首屏耗时（2461ms）显著高于 API 29（63ms），M2/M3 若以 16KB 设备为目标需评估连接复用或请求合并。
