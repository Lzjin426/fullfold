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

## 7. M2 大库样本基线（10k 合成目录）

> 证据与清单：仓库外 `android-evidence/m2-catalog/INDEX.md`（服务端 summary/日志、宿主测量 JSON、设备截图/UI dump/meminfo，不入 git）。采集时间 2026-12-24 18:57–19:04（UTC+8）。本任务只用合成协议样本与本地只读测试服务，不接真实同步/云。

### 7.1 样本构成与复现

- `android/tools/test_service.py` 新增 `--catalog-size N`：默认 `2` 逐字节保持既有 shared-mock 双条目样本（commit/tree sha、对象集、日志格式不变）；`N≠2` 生成确定性合成库。新增 `--keep-alive`（默认关闭，保持原短连接行为）与按类别的请求/字节统计（日志行 `cat=` 与 `peer_port=`，退出时 `by_category`）。写方法仍一律 405、只读。
- 10k 样本（`tree_sha=446c442a…`，`commit=a9d00bfc…`，seq=1）：
  - 树 20,001 条目 = `meta/library.json` ×1 + `2026/2026-12/<id>/item.json` ×10,000 + `<id>/files/original.png` ×10,000（缩略图即该媒体对象，128×128 PNG），**tree 对象 3,120,149 B**（约 156 B/条目）。
  - `item.json`：539–768 B（均值 622.8 B，合计 6,228,096 B），含 id/title/tags/status/folder/rating/note/excerpt/sha256/bytes/ext/width/height/source_url。
  - 缩略图：256 张确定性 128×128 PNG 按条目序号轮换（内容寻址去重为 256 个唯一 blob），1,732–3,474 B（均值 2,614 B，唯一对象合计 669,252 B）；树内 10,000 条引用。
  - 服务内存对象总计 10,260 个 / 10,018,984 B（约 10.02 MB 载荷）；启动建库 1.6–1.8 s（10k 条含 PNG 生成）。
- 宿主测量入口：`crates/android-ffi/examples/measure_catalog.rs`（只读，不改公共 API）：新会话绑定（offset 越界只拉 head/commit/tree）→ 新会话 `fetch_catalog(0,8)` → 接着每页 20 条扫完 10k → `fetch_media` 取前 8 条落盘；进程峰值工作集用 Windows `K32GetProcessMemoryInfo`（`PeakWorkingSetSize`，即 VmHWM 等效）。服务端按日志统计请求数/字节数/连接数。

### 7.2 宿主侧 FFI 实测

服务端默认短连接（`Connection: close`，10,022 请求 = 10,022 条 TCP 连接）；括号内为 `--keep-alive` 对照（同一 FFI 代码，ureq Agent 默认每主机保留 1 条空闲连接）：

| 场景 | 请求数 | 响应字节 | 耗时 | 备注 |
|---|---|---|---|---|
| 绑定 head→commit→tree | 3 | 3,120,606 B | 28 ms（43 ms） | 含 tree SHA-256 校验与 20,001 条目 JSON 解析；tree 占 99.98% 字节 |
| 首屏 `fetch_catalog(0, 8)` | 11 | 3,125,532 B | 31 ms（27 ms） | 8 条 item.json 仅 4,926 B；`entries=20001 · items=10000 · page=8` |
| 全库扫描 10,000 条（501 页） | 10,003 | 9,348,702 B | 12,228 ms（7,173 ms） | 100% 条目；平均 1.22 ms/请求（短连接）/ 0.72 ms（keep-alive）；host 回环含 Python 逐请求同步写日志开销 |
| 缩略图 8 条 `fetch_media` | 16（每条 2：item.json+媒体） | 20,315 B | 23 ms（11 ms） | 单条 2–3 ms；落盘 8 文件净增 20,315 B |

- 逐页续读不重复请求 head/commit/tree：每页 20 条 = 20 请求（短连接）且 `fetch_catalog` 复用会话内已校验树。
- keep-alive 连接复用核验（1,000 条扫描）：1,030 请求仅 **2 条 TCP 连接**（绑定会话 + 扫描会话各 1），扫描 1,008 条耗时 737 ms；对比短连接 10k 全扫 12.2 s → 7.2 s（回环下日志开销占比高，真实 RTT/TLS 下每请求省去新建连接与握手收益更大）。
- 缩略图请求口径：协议树中没有独立缩略图对象；`fetch_media` 每次先重取 `item.json` 再取媒体，故随机取 1 张缩略图 = 2 请求。首屏 8 条 + 8 张缩略图合计 27 请求 / 约 3.15 MB。

### 7.3 外推与假设（M2/M3 目标对照）

假设：每个对象 1 次串行请求；RTT 即每请求延迟（WebDAV 350 ms 间隔、蜂窝 100 ms RTT）；除特别说明外不计响应体传输时间；不含 TLS 握手（若每请求新建连接，实际还要多 1–2 RTT）；当前并发恒为 1。

| 场景 | 100 ms RTT 串行 | 350 ms RTT 串行（WebDAV） |
|---|---|---|
| 首屏目录（11 请求） | 1.1 s + tree 3.12 MB 传输 | 3.85 s + 3.12 MB |
| 首屏 + 8 张缩略图（27 请求） | 2.7 s + 3.14 MB | 9.45 s + 3.14 MB |
| 全库目录 10k（10,003 请求） | 约 1,000 s ≈ 16.7 min | 约 3,501 s ≈ **58.4 min** |
| 全库缩略图 10k（若有 10k 张，20,000 请求） | 约 2,000 s ≈ 33.3 min | 约 7,000 s ≈ 116.7 min（未计 26.1 MB 传输） |

- **M3 首屏目录 5 s @100 ms RTT**：11 次串行往返仅 1.1 s，瓶颈转为 tree 3.12 MB 传输——需 ≥6.4 Mbps 才在 5 s 内；若 4 s 单请求超时（现 app `timeout_ms=4000`），慢网/高延迟下 tree 单请求本身可能超时。建议 tree 压缩（JSON gzip 通常 5–10×）、拆分或把目录摘要并入树/独立 manifest。
- **M3 缩略图首屏 10 s @100 ms RTT**：8 张 = 16 次往返 1.6 s + 20 KB，串行可满足；但若按 `fetch_media` 每次重取 item.json 且 350 ms WebDAV，8 张需 5.6 s（加首屏共 9.45 s 已近 10 s）。
- **全库目录**：万级库在 350 ms 串行下约 58 分钟，与评审估算一致；100 ms 下 10k 条 item.json（6.23 MB）仍须 16.7 分钟串行，不能靠逐条 `item.json` GET 刷新目录。

### 7.4 峰值内存与体积

- 宿主进程（Windows 峰值工作集）：空载基线 6.98 MB → 绑定后峰值 **24.68 MB**，全库扫描与媒体阶段峰值不再增长（24.68 MB；keep-alive 对照 23.85 MB）；峰值增量 **+17.70 MB**（+16.92 MB）。其中 tree 原始字节 3.12 MB + `Tree` 20,001 条目解析与校验为主要占用；全库逐页扫描只保留当前页条目（8–20 条），10k 扫描无累积增长。work set 结束时约 12.8 MB。
- 服务端：启动 1.6–1.8 s；载荷对象 10.02 MB（含 256 唯一 PNG 669 KB），无请求期动态增长（只读内存 store）。
- 缩略图落盘：8 张 = 20,315 B（约 2.5 KB/张，与树内媒体对象字节一致）；若 10k 条均唯一缓存约 26.1 MB（按均值 2,614 B 外推，样本因 256 图池去重仅 669 KB 唯一对象）。FFI 不缓存 item.json。
- 本任务未改 Android/Kotlin 代码与 `.so`，APK/`.so` 体积沿用 3.4 节：`app-release.apk` 7,860,960 B（7.50 MiB）。

### 7.5 设备抽样

- **成功样本：`emulator-5560`（ff_16k，API 35，x86_64 16KB 页）**，现成 release APK（未重建）：安装 Success，冷启动 `TotalTime=336ms`；点「读取目录」后页面显示 `entries=20001 · items=10000 · page=8（offset=0, size=8）`、`requests=11 · elapsed=5947ms`，8 条「已校验 ✓」。服务端日志：head→commit +360 ms、commit→tree +514 ms（3,120,149 B），随后 8 条 item.json 每条约 512 ms（16KB 镜像 x86_64 已知约 500 ms/请求现象），合计 11 请求 / 3,125,532 B / 约 5.9 s。截图 `device-10k-catalog.png`。
- **5560 内存**（`dumpsys meminfo`，测试前后）：TOTAL PSS 35,256 → **42,386 KB**（+7,130 KB ≈ +7.0 MiB）；Java Heap 2,260 → 3,816 KB；Native Heap 14,744 → 21,104 KB（+6,360 KB，与 Rust 侧 tree 3.12 MB + 20k 条目解析一致）；Total RSS 161,148 → 167,304 KB。`logcat -b crash` 0 字节，无 FATAL/ANR。
- **异常排查（`emulator-5558`，ff_api29，API 29）**：同一 release APK 在默认短连接服务下，100 条库（tree 31,349 B）首屏成功 11 请求 / 114 ms；1,000 条库（tree 312,149 B）偶发失败、再次点击成功；10k 库（tree 3,120,149 B）稳定失败于读取 tree，报 `Network：读取 t/<sha> 响应失败：response body closed before all bytes were read`（ureq `LimitedRead` 在 Content-Length 未读满即遇 EOF 时的 `UnexpectedEof`）。**根因已确证为 API 29 模拟器网络栈在服务端写出大响应后立即关闭连接时截断在途数据，与超时/ureq/协议无关**：
  - 非 4 s 超时：失败点击从发起到报错仅 **127 ms**（应用日志 `+7582ms → +7709ms`），远小于 `timeout_ms=4000`；ureq 2.12 读体超时返回 `ErrorKind::TimedOut`，`http_get` 已正确映射为 `FfiError::TimedOut`（host 单测 `body_read_timeout_maps_to_timed_out` 覆盖）。
  - 非 ureq：同机 `toybox nc` 经 `10.0.2.2:8787` 拉同一 tree（HTTP/1.0，服务端 `Connection: close`）4 次中 2 次截断（2,822,889 B / 3,084,311 B，完整应约 3,120,26x B），另 2 次完整；服务端日志均为 200 且完整写出 3,120,149 B、无客户端中止。
  - 触发器是「大响应体 + 写出后立即关闭」：同一 10k 服务改 `--keep-alive`（单连接 11 请求）→ 成功，页面 `entries=20001 · items=10000`，服务端 11 请求共 142 ms；临时探针在 `Connection: close` 写完后延迟 250 ms 再关闭 → 同样成功（`entries=20001 · items=10000`）；host 客户端与 `emulator-5560`（API 35）默认短连接均成功。
  - 阈值与现象一致：小响应可完全落进缓冲（31 KB 稳定成功），312 KB 偶发丢包，3.12 MB 稳定截断。
  - 规避：API 29 模拟器设备抽样用 `test_service.py --keep-alive`（或延迟关闭）；真实 API 29 设备不经模拟器 slirp，仍需实机复核。两台 AVD 均保持运行未关闭。
- **API 29 10k keep-alive 成功样本（`emulator-5558`，release APK，2026-12-24 19:15–19:16）**：服务端 `--catalog-size 10000 --keep-alive --port 8787`。点「读取目录」两次均成功（`entries=20001 · items=10000 · page=8（offset=0, size=8）`、8 条「已校验 ✓」）：首次 `requests=11 · elapsed=192ms`，冷启干净重跑 `requests=11 · elapsed=269ms`；服务端每次 11 请求全部走**同一条 TCP 连接**（`peer_port=60839` / `50831`），字节 = head 170 + commit 287 + tree 3,120,149 + 8×item.json 4,926 = **3,125,532 B**。截图 `api29-10k-keepalive.png`。即 §7.5 上述失败是短连接大响应截断，keep-alive 下单连接 10k 首屏在 API 29 上 <0.3 s（tree 传输约 3 ms，主耗时在 20,001 条目解析+校验）。
- **5558 内存（clean rerun `dumpsys meminfo`，冷启空载 → 读取后）**：TOTAL PSS 34,027 → **52,945 KB**（+18,918 KB ≈ +18.5 MiB）；Native Heap 16,492 → 30,784 KB（+14,292 KB）；Java Heap 2,452 → 4,256 KB（+1,804 KB）。`logcat -b crash` 0 字节，无 FATAL/ANR。与 5560（API 35：PSS +7,130 KB、Native +6,360 KB、5947 ms）相比，API 29 keep-alive 耗时仅为 1/22，但 PSS/Native 峰值增量更大（单次分配/回收节奏差异，未进一步归因）。

### 7.6 结论与对 M2/M3 的建议

1. **目录元数据不要逐条拉 `item.json`**：10k 条 = 10,000 请求 + 6.23 MB；树里只有路径/哈希/字节数，标题/标签/状态必须靠逐条 GET。建议把展示所需摘要（title/kind/tags/status/媒体引用）并入树或独立 manifest/分片对象，或至少按目录/月份分片，使首屏 1–2 个对象即可渲染。
2. **tree 是首屏主载荷也是内存主占用**：3.12 MB / 20,001 条目，占首屏字节 99.8%，绑定阶段解析+校验约 28–43 ms（回环）、设备端约 0.5–1 s；建议 gzip/紧凑编码或分片树（如按年月），既压首屏字节、降内存（宿主峰值 +17.7 MB），也降低慢链路下的大响应超时风险。
3. **缩略图需独立对象与确定性路径**：当前树内媒体即 original，随机取图 = 2 请求（item.json + 媒体）；建议树内增加缩略图对象/确定性路径并做客户端本地缓存（10k 约 26 MB），否则万级缩略图将放大为 20k 请求。
4. **连接复用与并发**：服务端 keep-alive + ureq Agent 池化实测 1 会话 1 连接（1,030 请求 / 2 连接），10k 回环扫描 12.2 s → 7.2 s；真实 RTT/TLS 下每请求省握手收益远大于回环。M2 应显式保证连接复用，并把 `ReadSession` 串行 `Mutex` 的并发=1 评估为 item/缩略图并发 2–4（保持单对象校验与取消语义）。
5. **超时与可中断性**：现 app 单请求 4000 ms；3.12 MB tree 在低速链路或 100 ms RTT 高丢包下可能触发超时，建议配合分片/压缩评估超时策略，并沿用 3.3 的可中断传输改造。
6. **待办**：真实 API 29 设备复核大响应（确认非模拟器 slirp 特性）；arm64 真机复跑本基线；把 100 ms/350 ms RTT 估算换成真实限速网络/真实 WebDAV 实测；若 M2 引入缩略图协议对象，补对应样本与测量。

## 8. M2 补充验证：杀进程/续拉 与 体积/依赖拆解

> 采集时间 2026-12-24 19:17–19:26（UTC+8）；证据与清单见仓库外 `android-evidence/m2-batch4-spike/INDEX.md`。设备 `emulator-5558`（ff_api29，x86_64），未触碰 `5554/5556`。

### 8.1 在途强杀与重启续拉（debug APK）

**方法**：`adb emu network delay edge` 对 `10.0.2.2:8787` 回环不生效（请求仍 1–3 ms 完成），改为仓库外探针 `test_service_delay_sync.py`（`test_service.py` 副本，仅新增 `--sync-delay-ms` 在 sync 响应前 sleep；仍只 GET/HEAD、写方法 405、日志/统计一致）。10k keep-alive 服务，每请求延迟 1000 ms；用 debug APK 以 `run-as com.lzjin.fullfold.spike` 检查私有目录（`files/media/` 仅在 `fetch_media` 校验通过后创建：先写 `. <id>.<pid>.part` 再 `install_temp` 原子改名）。

| 阶段 | 杀点（host UTC 与响应时刻） | 杀前服务端请求/字节 | 杀后 `files/` 残留 | 重启后续拉结果 |
|---|---|---|---|---|
| A 读取目录在途 | tap `11:19:14.678`，kill `11:19:15.280`（命令完成 `.415`）；head 响应本应于 `15.981` 完成（duration 1000 ms） | 1 请求 / 170 B（仅 `head.json`；无 commit/tree/item） | `files/` 不存在 | 新 TCP 连接 11 请求 / 3,125,532 B，`entries=20001 · items=10000 · page=8`、`requests=11 · elapsed=11109ms`（11×1 s 延迟）；从头重新拉取 |
| B 打开媒体在途（无旧成品） | tap item#00001 `11:19:57.560`；会话连接 item.json 完成 `58.687`（539 B）；媒体（1732 B）响应本应 `59.688` 完成；kill `59.127`（完成 `.264`）→ 杀在媒体响应前 ~0.42 s | 会话连接 2 请求 / 2,271 B（item.json 539 + 媒体 1732；应用已收到 item.json，未收到媒体） | 仅 `profileInstalled`（24 B）；**无 `files/media/`、无 `.part`、无成品** | 新连接 13 请求 / 3,127,803 B（11 目录 + item.json 539 + 媒体 1732）；`files/media/cap_m2syn_000001.png` 1732 B，设备 `sha256sum=1b160df3…151a6` 与源一致；UI「媒体已校验落盘…校验通过 ✓，请求=13，耗时=32ms，解码=成功」 |
| C 重拉媒体在途（已有旧成品） | tap `11:24:34.647`；item.json 完成 `35.789`；媒体响应本应 `36.790` 完成；kill `36.211`（完成 `.340`）→ 媒体在途 | 会话连接 13 请求（11 目录 + item + media） | 旧成品 `cap_m2syn_000001.png` 1732 B、mtime 19:21、sha 不变；**无 `.part`** | 13 请求 / 3,127,803 B；文件重写为 1732 B（mtime 19:25）、sha 一致；UI 校验通过 |

**结论**：
- 在途 `am force-stop`（SIGKILL）**不产生半成品提交**：下载与校验（`verify_object`）全部在内存完成后才 `create_dir_all` + 写 `.part`，杀在下载/校验阶段文件系统零痕迹；已有旧成品在重拉被杀时保持不变（`install_temp` 原子替换）。
- **续拉 = 从 `head.json` 重新拉取全量**（无断点续传）：A 杀前 1 请求 → 重启后 11 请求；B/C 杀前 13 请求（含重拉）→ 重启后 13 请求，均由新 TCP 连接完成并重新校验 hash。
- 未观测到 `.part` 残留；理论上仅杀在 `fs::write(temp)` → `rename` 的微秒窗口会遗留 `.<id>.<pid>.part`（SIGKILL 后无法 unlink），下次启动因 pid 不同也不会复用/清理该孤儿文件，但下一次成功拉取仍以新 `.part` 原子改名覆盖成品，不影响校验。如需彻底消除，可在 app 启动清理 `files/media/.*.part`（本批未改行为，无明确缺陷）。
- 并发噪声说明：B 杀前日志混入另一并发客户端（`peer_port=64613`，非本应用，本应用为 `62494`），已按连接归属；续拉日志干净。

### 8.2 体积与依赖拆解（M2「用实际依赖树找体积瓶颈」）

**依赖树 vs 实际链接**：`cargo tree -p fullfold-android-ffi --locked`（399 行）显示 `fullfold-core` 带入 rusqlite 0.43（bundled SQLite）、image 0.25、resvg 0.49/usvg/tiny-skia、ureq（默认 features → rustls 0.23 + ring 0.17 + webpki）、url 等。但 `llvm-nm -S --demangle` 对未 strip 的 jniLibs `.so` 符号归桶 + stripped `.so` 原始字节检查表明：
- **SQLite/image/resvg/tiny-skia 实际未链入**：符号 0 个；APK 内 stripped `.so` 中 `SQLite format` / `libsqlite3` / `sqlite3_` / `resvg` / `usvg` / `tiny-skia` 命中均为 0（未 strip 的 `.symtab` 仅剩 0 大小 `sqlite3.c`、`resvg.*-cgu` 等 STT_FILE 名）——LTO + `--gc-sections` 已将未被 `sync::protocol` 可达的代码丢弃。
- **真实体积瓶颈是 TLS 栈**：`fullfold-core` 的 `ureq = "2.12"` 默认启用 tls+gzip，与 `android-ffi` 的 `ureq default-features=false` 发生 feature unification，`rustls`/`ring`/`webpki` 仍被链接；stripped `.so` 中 `rustls` 字符串出现 58 次、`ureq` 12 次。

符号归桶（`llvm-nm -S --size-sort --demangle`，仅 size>0 符号，合计 x86_64 2,134,775 B / arm64 1,902,152 B）：

| crate 桶 | x86_64 B | 占比 | arm64-v8a B | 占比 |
|---|---|---|---|---|
| Rust std/core/alloc | 603,730 | 28.3% | 573,722 | 30.2% |
| TLS/crypto（ring） | 462,732 | 21.7% | 349,167 | 18.4% |
| TLS/crypto（rustls+webpki+pki-types+roots） | 450,379 | 21.1% | 401,500 | 21.1% |
| compiler/linker（anon/eh 等） | 137,861 | 6.5% | 136,735 | 7.2% |
| C/other + 其他小 crate | 115,334 | 5.4% | 101,524 | 5.3% |
| HTTP（ureq） | 74,963 | 3.5% | 67,744 | 3.6% |
| serde_json + serde | 73,956 | 3.5% | 67,904 | 3.6% |
| URL/IDNA（url） | 68,178 | 3.2% | 63,872 | 3.4% |
| gzip（miniz_oxide/flate2/crc32fast） | 56,382 | 2.6% | 60,712 | 3.2% |
| fullfold-core + ffi glue（protocol） | 48,108 | 2.3% | 38,976 | 2.0% |
| UniFFI | 30,819 | 1.4% | 32,404 | 1.7% |
| core crypto（sha2/digest/hex/thiserror） | 12,333 | 0.6% | 7,892 | 0.4% |
| **TLS 合计（ring+rustls+webpki）** | **913,111** | **42.8%** | **750,667** | **39.5%** |

stripped .so 段大小（`llvm-size -A`）：

| 段 | x86_64 B | arm64-v8a B |
|---|---|---|
| `.text` | 1,754,650 | 1,486,340 |
| `.rodata` | 504,788 | 482,512 |
| `.gcc_except_table` | 412,524 | 402,436 |
| `.eh_frame` | 201,828 | 213,232 |
| `.eh_frame_hdr` | 31,748 | 31,548 |
| `.data.rel.ro` | 65,744 | 65,392 |
| 其他（dynsym/dynstr/rela/GOT/data/bss/plt 等） | 27,534 | 23,348 |
| **合计（APK 内 stripped `.so`）** | **2,998,816** | **2,704,808** |

APK 内容拆解（未压缩字节；除 META-INF/other 外几乎全部 stored）：

| 类别 | `app-release.apk`（7,860,960 B） | 占比 | `app-debug.apk`（40,877,740 B） | 占比 |
|---|---|---|---|---|
| `lib/*/libfullfold_android_ffi.so`（2 ABI） | 5,703,624 | 72.6% | 5,703,624 | 14.0% |
| `classes*.dex` | 1,641,324（1 dex） | 20.9% | 32,889,936（6 dex） | 80.5% |
| `lib/*/libjnidispatch.so`（JNA，2 ABI） | 282,896 | 3.6% | 282,896 | 0.7% |
| `resources.arsc` | 86,900 | 1.1% | 502,880 | 1.2% |
| `lib/*/libandroidx.graphics.path.so`（2 ABI） | 20,056 | 0.3% | 20,056 | 0.05% |
| `META-INF/*` | 51,391 | 0.7% | 51,445 | 0.1% |
| 其他（`DebugProbesKt.bin` 等） | 58,673 | 0.7% | 58,725 | 0.1% |
| `assets/*` + `res/*` | 6,014 | 0.1% | 29,217 | 0.1% |

- JNA 5.17.0 AAR 总 522,249 B（`classes.jar` 220,440 B + 7 个 ABI 的 `libjnidispatch.so`），APK 仅打入 x86_64 116,904 B + arm64 165,992 B = 282,896 B。
- **单 ABI 对比**：release 去掉 arm64 三库（2,704,808 + 165,992 + 9,952 = 2,880,752 B）≈ **4,980,208 B（4.75 MiB，x86_64-only）**；去掉 x86_64 三库（3,125,824 B）≈ **4,735,136 B（4.52 MiB，arm64-only）**。双 ABI fat 7,860,960 B（7.50 MiB）→ 按 ABI 拆分（App Bundle）每设备省约 2.88–3.13 MB（−37%～−40%）。debug 单 ABI 约 37.75–38.00 MB（其中 dex 占 32.89 MB）。

**裁剪项与估算（本批只量化，不改代码）**：

| 项 | 依据 | 估算节省 |
|---|---|---|
| 1. 收口 ureq TLS feature（`fullfold-core` 生产侧 `ureq` 默认 features 改为显式 `default-features=false` 的独立 feature / 或拆分 `sync/protocol` 后 Android 侧仅 http） | TLS 符号 42.8% / 39.5%；rustls+ring 代码同时占 `.text`/`.rodata` 与 unwind 表 | 约 **0.9–1.2 MB/ABI**（x86_64 2.999→约 1.9–2.1 MB；arm64 2.705→约 1.75–1.95 MB）；fat release APK 7.86→约 **5.6–5.9 MB（−2.0～−2.3 MB）** |
| 2. 极简 HTTP/1.1 客户端替代 ureq（std `TcpStream` + 最小 URL 解析，去掉 ureq/url/idna/gzip） | ureq 3.5% + url/idna 3.2% + gzip 2.6% ≈ 199,523 B（x86_64）/ 192,328 B（arm64）符号 | 再约 **0.15–0.25 MB/ABI** |
| 3. unwind 表（`.eh_frame` + `.eh_frame_hdr` + `.gcc_except_table` = 646,100 / 647,216 B，占 21.5% / 23.9%） | 现保持 panic=unwind；若 spike/正式能接受 panic=abort（注意 UniFFI 边界 `catch_unwind` 语义，需验证 FFI 不 UB） | 上限约 **0.4–0.6 MB/ABI**（std 自带 unwind 表无法全消） |
| 4. 拆分 `fullfold-core::sync::protocol` 为独立无 SQLite/图片依赖的 crate | SQLite/image/resvg 已 0 符号进 `.so`（LTO/GC） | **不直接减小 `.so`**；但移出 rusqlite（bundled C 编译）+ image + resvg 依赖，显著缩短 Android 构建、收敛依赖面，并配合项 1 的 feature 收口 |
| 5. ABI 拆分（App Bundle / 单 ABI） | 每 ABI 原生库 2.88–3.13 MB | release 每设备 **−2.88～−3.13 MB** |
| 6. dex（release 1.64 MB，Compose/Material3 基线） | 与 FFI 无关 | 本批不评估；如需压包另评估 Compose 依赖精简 |

**建议**：M2 体积优先做 1 + 4 + 5（TLS 收口 + protocol 拆 crate + ABI split），不碰 SQLite/image/resvg（它们本就不在 `.so` 内，不要为「裁剪」误删 core 能力）；3 作为需评审的备选；2 仅在确认不需要 TLS 且可维护极简 HTTP 客户端时考虑。

### 8.3 未决项

- 真实 API 29 设备（非模拟器）keep-alive / 短连接复核；arm64 真机运行（含 16KB 页）仍未验。
- 项 1/2/3 的裁剪为符号级估算，需一次对照构建确认实际节省；拆分 protocol crate 与 `fullfold-core` 的 feature 收口需另立设计。
- `.part` 孤儿清理（启动清 `files/media/.*.part`）与可中断取消（§3.3）留待 M2/M3 实现。
