# Fullfold Android v1

Fullfold 的 Android 只读首版：Kotlin + Jetpack Compose，一个模块同时适配手机与平板。当前数据层是随包 100% 合成演示库（`DemoLibraryRepository`），**不联网、不读写真实用户图库、不申请运行时权限**；后续远端只读实现按同一 `LibraryRepository` 契约替换。

## 文档索引

| 文档 | 内容 |
|---|---|
| [`docs/TECH_PLAN.md`](docs/TECH_PLAN.md) | 技术方案：目标与只读范围、架构选型、里程碑与当前状态、UniFFI 最小门面结论、同步触发与缓存分层、M3 阻断、离线/切库契约、v3 验收基准与导航顺序、直装更新、风险 |
| [`docs/PAUSE-HANDOFF.md`](docs/PAUSE-HANDOFF.md) | 2026-12-24 暂停交接记录（历史现场，最新状态以 `TECH_PLAN.md` 为准） |
| [`docs/M2_SIZE_BASELINE.md`](docs/M2_SIZE_BASELINE.md) | M2 主 app release 构建体积/依赖拆解与双机冷启动基线（R8 release 5.58 MB vs debug 43.93 MB、冒烟结论、正式签名待办） |
| [`docs/M2_REPORT.md`](docs/M2_REPORT.md) | **M2 收口报告**：逐项验收结论、关键实测数字汇总（x86_64/arm64 构建、API 29/16 KB 启动与对齐、体积/冷启动、取消/超时/杀进程/续拉、10k 请求/字节/内存）、M3 待决事项与复现入口 |
| [`docs/FFI_INTEGRATION.md`](docs/FFI_INTEGRATION.md) | **FFI 只读链路预集成**：纯 Kotlin 契约 `RemoteReadOnlySource`、`FfiReadOnlySource` 适配器与降级、`FfiReadOnlyController`、设置页入口的只读验证页、`.so` 本地注入/绑定入库、R8 保留规则、本地测试服务与 5554 实测数字、M3 替换路径 |
| [`docs/CACHE_LAYER.md`](docs/CACHE_LAYER.md) | **客户端本地缓存/索引骨架**：L0 目录 / L1 元数据 / L2 媒体分层与数据形态、2 GB 预算与 L1/L2 分额/LRU 淘汰、状态推导（CACHED/UNCACHED/STALE 与世代/TTL）、落盘位置与原子写/损坏恢复、演示种子口径与实测统计、设置页展示/清理语义、M3 接入路径 |
| 旁路分支 `feat/android-ffi-spike` 的 `android/docs/FFI_SPIKE.md` | Rust UniFFI 只读最小链路实测（x86_64 已通；arm64 待补） |

## 只读范围

- **提供**：剪藏列表 + 阅读器（正文、图片、只读高亮批注）、图库网格 + 看图（缩放/切图/只读信息；视频仅封面+时长）、按已同步元数据搜索（标题/标签/文件夹/来源/作者，不搜正文与摘要）、收件箱/全部/归档/筛选面板/只读回收站、设置（外观跟随系统、同步卡与首次连接/状态演示、演示与模拟空态预览、离线缓存、关于与官网占位、库身份、更新占位）。
- **不做**：编辑、删除、恢复、导入、采集、视频播放、翻译、云同步、联网、权限申请。
- **导航顺序**：剪藏 → 图库 → 搜索 → 设置，默认落地剪藏；手机四项底栏，平板 240dp 侧栏 + 内容区。

## 工具链与路径（本机）

| 项 | 取值 |
|---|---|
| Android Studio | `C:/Users/Full stop/AppData/Local/Programs/AndroidStudio`（2026.2.3.7） |
| JDK (`JAVA_HOME`) | `C:/Users/Full stop/AppData/Local/Programs/AndroidStudio/jbr`（内置 JBR OpenJDK 25.0.4.1） |
| Android SDK (`ANDROID_HOME`) | `C:/Users/Full stop/AppData/Local/Android/Sdk` |
| adb | `C:/Users/Full stop/AppData/Local/Android/Sdk/platform-tools/adb.exe` |
| emulator | `C:/Users/Full stop/AppData/Local/Android/Sdk/emulator/emulator.exe` |
| Gradle | Wrapper 9.6.0（`android/gradlew.bat`，勿改 `Cargo.lock` 或手升版本） |
| AGP / Kotlin / Compose BOM | 9.5.3 / 2.2.20 / 2026.12.00 |
| 应用 | 包名 `com.lzjin.fullfold`，`versionName 0.1.0`，`versionCode 1`，`minSdk 29`，`compileSdk 37.2`（minor 2），`targetSdk 37`，build-tools `37.0.0` |
| AVD 配置目录 | `C:/Users/Full stop/.android/avd` |

`local.properties`（`sdk.dir=...`）已 gitignore，不入库；`build/`、`.gradle/`、`*.apk` 同样不入库。

## 构建与测试

在 `android/` 目录执行（Git Bash 示例）：

```bash
cd android
JAVA_HOME="C:/Users/Full stop/AppData/Local/Programs/AndroidStudio/jbr" \
ANDROID_HOME="C:/Users/Full stop/AppData/Local/Android/Sdk" \
./gradlew.bat testDebugUnitTest assembleDebug assembleRelease --no-daemon
```

- 快速迭代：`./gradlew.bat compileDebugKotlin --no-daemon`。
- 产物：`android/app/build/outputs/apk/debug/app-debug.apk`、`android/app/build/outputs/apk/release/app-release.apk`。
- 单测报告：`android/app/build/reports/tests/testDebugUnitTest/index.html`。
- 2026-12-24 W14 实测：`testDebugUnitTest + assembleDebug + assembleRelease` 成功，22/22 单测通过、0 编译警告；debug APK 43,212,298 字节，sha256 `e43582c0c452a2cfbf9d0ce39f318eb9d242d7ff8ffae16dce1e554aaf559d99`（体积随代码变化，以当次构建为准）。
- 2026-12-24 W16（FFI 只读链路预集成）：`testDebugUnitTest` **50/50** 通过（既有 23 + 新增 27）；`assembleDebug` + `assembleRelease` 成功。debug APK 51,003,492 B，release APK 11,630,401 B（双 ABI `.so` + JNA 合计约 6.0 MB 原生库；release R8 已实测 JNA/UniFFI 可用）；详见 [`docs/FFI_INTEGRATION.md`](docs/FFI_INTEGRATION.md)。
- 2026-12-24 W17（客户端本地缓存/索引骨架）：`testDebugUnitTest` **66/66** 通过（既有 50 + 新增 16：`LocalCacheStoreTest` 11、`DemoCacheSeedTest` 5）；`assembleDebug` 成功、0 编译警告；debug APK 51,014,124 B、sha256 `c4c3a859097f762c66b6612e6c4b28d5fa36233023438a0843a7205f35493928`（以当次构建为准）。演示种子实测：L0 目录 41 条 13 KB、L1 元数据 8 条 11 KB、L2 媒体 25 条 1.9 MB，合计 1.9 MB / 2 GB；状态 已缓存 27 / 未缓存 8 / 已过期 6；5554 设置页统计、清理归零与重启保留、深浅色与图库角标一致已实测；详见 [`docs/CACHE_LAYER.md`](docs/CACHE_LAYER.md)。
- **release 构建**：已启用 R8（`isMinifyEnabled`/`isShrinkResources`，规则见 `app/proguard-rules.pro`）。**正式签名尚未配置**，release 暂复用 debug 签名仅用于模拟器基线测量，不得对外分发。2026-12-24 W14（演示图与图标 WebP 瘦身后）：release APK **5,313,545 字节**，sha256 `f43afaf5b990f1cc5a480e9a749cb6cfa1a571b1832f0856bb99217b27500099`；W13 同源 WebP 前为 5,845,612 字节（净减 532,067 字节 / -9.1%）。M2 早期基线 5,577,944 字节（sha256 `3bb141ab…`，构建于 W13 之前）；双机冷启动 712 ms（手机）/ 875.5 ms（平板），冒烟无 FATAL/ANR。拆解、WebP 前后字节与结论见 [`docs/M2_SIZE_BASELINE.md`](docs/M2_SIZE_BASELINE.md)。

## 模拟器（双 AVD）

本机预建两个 AVD，共用 API 35 `google_apis;x86_64` 镜像：

- **手机** `ff_phone`：Pixel 7 风格 1080×2400 @420dpi，端口 `5554`；
- **平板** `ff_tablet`：Pixel Tablet 风格 2560×1600 @320dpi，端口 `5556`（可切竖屏验证自适应）。

启动参数（无窗口 headless；需要肉眼交互时去掉 `-no-window`）：

```bash
JAVA_HOME="C:/Users/Full stop/AppData/Local/Programs/AndroidStudio/jbr" \
ANDROID_HOME="C:/Users/Full stop/AppData/Local/Android/Sdk" \
ANDROID_AVD_HOME="C:/Users/Full stop/.android/avd" \
"$ANDROID_HOME/emulator/emulator.exe" -avd ff_phone -port 5554 \
  -no-snapshot -gpu swiftshader_indirect -no-boot-anim -no-window &

# 平板：-avd ff_tablet -port 5556（其余参数相同）
```

等待就绪：`adb -s emulator-5554 wait-for-device`，随后轮询 `adb -s emulator-5554 shell getprop sys.boot_completed` 为 `1`。

安装与启动：

```bash
ADB="C:/Users/Full stop/AppData/Local/Android/Sdk/platform-tools/adb.exe"
"$ADB" -s emulator-5554 install -r --no-streaming app/build/outputs/apk/debug/app-debug.apk
"$ADB" -s emulator-5554 shell am start -W -n com.lzjin.fullfold/.MainActivity
"$ADB" -s emulator-5554 exec-out screencap -p > phone.png
```

常用切换：夜间模式 `adb -s <serial> shell cmd uimode night yes|no`；平板竖屏 `adb -s emulator-5556 shell settings put system accelerometer_rotation 0 && adb -s emulator-5556 shell settings put system user_rotation 1`（恢复横屏 `user_rotation 0`）。双 AVD 同时在线时务必带 `-s <serial>`。

### 为什么只保留 API 35 镜像

本机实测：API 36 / 36.1 / 37.2 的 `google_apis` 镜像在 WHPX 下会触发上游 `ReadColorBufferDma` 断言，导致 SurfaceFlinger 循环崩溃、`screencap` 失效；因此已删除这三套镜像，**仅保留 API 35 稳定镜像**。`extras;google;Android_Emulator_Hypervisor_Driver` 已从官方源下架，本机 WHPX 可用，不阻塞模拟器运行。不要自行重装 API 36/37 的 `google_apis` 镜像。

## 代码结构

```
android/
├── app/src/main/java/com/lzjin/fullfold/
│   ├── MainActivity.kt / FullfoldApp.kt / AppNavigation.kt / MainViewModel.kt
│   ├── data/            # LibraryRepository 契约、Models、Demo* 合成演示库、图片解码
│   │   ├── cache/       # L0 目录 / L1 元数据 / L2 媒体缓存骨架、2GB 预算 LRU、状态推导、文件持久化、演示种子
│   │   └── remote/      # 远端只读契约/FFI 适配器/FfiReadOnlyController（预集成）
│   ├── ui/              # AppShell/Sidebar、Clips/Gallery/Search/Settings、
│   │   └── ffi/         # FfiReadOnlyScreen（设置 → 演示与模拟入口）
│                        # Reader/ImageViewer/FilterPanel、components/、theme/
│   └── uniffi/fullfold_android_ffi/  # build_rust.sh 生成的 Kotlin 绑定（入库；.so 不入库）
├── app/src/main/res/    # strings.xml（默认中文）、values-en、颜色/主题、图标
├── app/src/main/assets/demo/images/   # 随包合成展示素材
├── app/src/test/java/com/lzjin/fullfold/data/DemoLibraryRepositoryTest.kt
└── docs/                # TECH_PLAN.md、CACHE_LAYER.md、FFI_INTEGRATION.md、M2_REPORT.md、PAUSE-HANDOFF.md
```

数据契约要点：`LibraryRepository` 提供 `observeLibraryMeta`、`pageGallery` / `pageClips`（确定性排序、分页越界返回空页并带真实 `total`）、`galleryItem` / `clip`、`search`（仅已同步元数据）、`refresh`；库身份含 `libraryId` / `name` / `kind=DEMO` / `readOnly` / `version` / `commitHash`；条目带 `CacheState`（`CACHED / UNCACHED / STALE`）与 `ItemStatus`（`INBOX / NORMAL / ARCHIVED / TRASHED`），回收站条目只出现在回收站视图中，不进入「全部 / 收件箱 / 归档」、文件夹/标签筛选与搜索结果。
