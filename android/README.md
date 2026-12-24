# Fullfold Android v1

Fullfold 的 Android 只读首版（`0.1.0` / `versionCode 1`）：Kotlin + Jetpack Compose，一个模块同时适配手机与平板。首版定位为**只读浏览**：默认使用随包 100% 合成**演示样例库**（`DemoLibraryRepository`）；也可在设置页用桌面端生成的一次性配对码连接用户自部署的 Fullfold Worker，做**远程只读同步**（`RemoteLibraryRepository`）。**不读写本机真实图库目录、不申请运行时权限**；远程模式只经用户触发的请求读取用户自己的 Worker。

## 文档索引

| 文档 | 内容 |
|---|---|
| [`docs/TECH_PLAN.md`](docs/TECH_PLAN.md) | 技术方案：目标与只读范围、架构选型、里程碑与当前状态（M3 远程只读已落地）、UniFFI 最小门面结论、同步触发与缓存分层、M3 原阻断项、离线/切库契约、v3 验收基准与导航顺序、直装更新、风险 |
| [`docs/PAUSE-HANDOFF.md`](docs/PAUSE-HANDOFF.md) | 2026-12-24 暂停交接记录（历史现场，最新状态以本文件与 `TECH_PLAN.md` 为准） |
| [`docs/M2_SIZE_BASELINE.md`](docs/M2_SIZE_BASELINE.md) | M2 主 app release 构建体积/依赖拆解与双机冷启动基线（W14 历史数字；当前体积见下方「构建与测试」） |
| [`docs/M2_REPORT.md`](docs/M2_REPORT.md) | **M2 收口报告（历史基线）**：逐项验收结论、关键实测数字汇总（x86_64/arm64 构建、API 29/16 KB 启动与对齐、体积/冷启动、取消/超时/杀进程/续拉、10k 请求/字节/内存）、M3 待决事项与复现入口 |
| [`docs/FFI_INTEGRATION.md`](docs/FFI_INTEGRATION.md) | **FFI 只读链路（W16 记录）**：纯 Kotlin 契约 `RemoteReadOnlySource`、`FfiReadOnlySource` 与降级、`FfiReadOnlyController`、验证页、`.so` 本地注入、R8 保留规则与本地测试服务实测；现状已基于同一门面接入 Worker 远程只读，见本文件与 `TECH_PLAN.md` §4.2 |
| [`docs/CACHE_LAYER.md`](docs/CACHE_LAYER.md) | **客户端本地缓存/索引骨架（W17 记录）**：L0 目录 / L1 元数据 / L2 媒体分层与数据形态、2 GB 预算与 L1/L2 分额/LRU 淘汰、状态推导（CACHED/UNCACHED/STALE 与世代/TTL）、落盘位置与原子写/损坏恢复；现状已被远程只读复用（L0 目录 / L1 正文 / L2 预览与内联图） |
| 旁路分支 `feat/android-ffi-spike` 的 `android/docs/FFI_SPIKE.md` | Rust UniFFI 只读最小链路实测（x86_64 已通；arm64 已构建并打入 APK） |

## 只读范围与当前状态（2026-12-25）

- **两条数据来源**：默认随包 100% 合成**演示样例库**（`DemoLibraryRepository`，内置合成剪藏、图库与只读批注）；在设置页「远程只读目录（Worker）」填写自部署 Worker 地址与桌面端生成的一次性配对码（`qp_…`）后，经一次 `POST /v1/mobile/pair` 换取只读凭据（`qm_…`，Keystore AES-GCM 加密仅存本机私有目录），由 `RemoteLibraryRepository` 只读同步。远程连接/离线缓存态自动隐藏演示样例卡与同步占位，断开后清除凭据并回到演示样例。
- **远程只读范围**：
  - **目录与元数据**：`GET /v1/library` + `GET /v1/catalog`（manifest + 分片；旧版 Worker 无 catalog 时降级到 `head → commit → tree` 并提示）；条目按已同步元数据（标题/标签/文件夹/来源/作者）搜索，不搜正文、摘要与批注；目录刷新在用户点「连接/刷新目录/重试」时触发；已保存连接在冷启动时会自动刷新一次（离线失败回退到已缓存的 L0 目录），无常驻后台轮询；
  - **L0/L1/L2 缓存**：L0 目录索引（万级条目可用，2 GB 总预算之外的小上限）、L1 元数据/剪藏正文（`content.md`）、L2 预览图与正文内联图（受 2 GB 预算与 LRU 约束）；索引与对象均可删重建，清缓存保留 L0 目录；离线时展示已缓存目录与预览/正文，恢复网络后重试同步。
  - **按需正文与内联图**：阅读剪藏时按需 `fetchItemContent` 拉取并校验 `content.md` 写入 L1（SHA-256 与字节数校验），正文内 `![alt](files/...)` 按需读取并落 L2；图库/列表预览按需拉取并落 L2；解析失败或旧版降级时保留元数据占位，不伪造正文。
  - **只读视觉与批注**：剪藏列表 + 阅读器（正文、内联图、只读高亮批注——演示样例内置批注展示；远端条目当前 `annotations` 为空、不伪造，批注同步待后续）、图库网格 + 看图（缩放/切图/只读信息；视频仅封面+时长）、收件箱/全部/归档/筛选面板/只读回收站、设置（外观跟随系统、远程只读卡/同步状态/最近同步/离线缓存/断开、库身份、关于与更新占位）。
- **仍不做**：编辑、删除、恢复、导入、采集、视频播放、翻译、写云同步（不上传、不修改、不删云端对象）、申请任何运行时权限或权限弹窗。
- **联网边界**：仅用户触发的配对、刷新目录、阅读/看图按需请求，以及计划中的手动检查更新；无常驻轮询、无自动联网、无统计上报。**当前「检查更新」仍为占位文案，尚未发起网络请求**（方案见仓库外草稿）。
- **导航顺序**：剪藏 → 图库 → 搜索 → 设置，默认落地剪藏；手机四项底栏，平板 240dp 侧栏 + 内容区。

## 工具链与路径（本机）

| 项 | 取值 |
|---|---|
| Android Studio | `C:/Users/alice/AppData/Local/Programs/AndroidStudio`（2026.2.3.7） |
| JDK (`JAVA_HOME`) | `C:/Users/alice/AppData/Local/Programs/AndroidStudio/jbr`（内置 JBR OpenJDK 25.0.4.1） |
| Android SDK (`ANDROID_HOME`) | `C:/Users/alice/AppData/Local/Android/Sdk` |
| adb | `C:/Users/alice/AppData/Local/Android/Sdk/platform-tools/adb.exe` |
| emulator | `C:/Users/alice/AppData/Local/Android/Sdk/emulator/emulator.exe` |
| Gradle | Wrapper 9.6.0（`android/gradlew.bat`，勿改 `Cargo.lock` 或手升版本） |
| AGP / Kotlin / Compose BOM | 9.5.3 / 2.2.20 / 2026.12.00 |
| 应用 | 包名 `com.lzjin.fullfold`，`versionName 0.1.0`，`versionCode 1`，`minSdk 29`，`compileSdk 37.2`（minor 2），`targetSdk 37`，build-tools `37.0.0` |
| AVD 配置目录 | `C:/Users/alice/.android/avd` |

`local.properties`（`sdk.dir=...`）已 gitignore，不入库；`build/`、`.gradle/`、`*.apk` 同样不入库。

## 构建与测试

在 `android/` 目录执行（Git Bash 示例）：

```bash
cd android
JAVA_HOME="C:/Users/alice/AppData/Local/Programs/AndroidStudio/jbr" \
ANDROID_HOME="C:/Users/alice/AppData/Local/Android/Sdk" \
./gradlew.bat testDebugUnitTest assembleDebug assembleRelease --no-daemon
```

- 快速迭代：`./gradlew.bat compileDebugKotlin --no-daemon`。
- 产物：`android/app/build/outputs/apk/debug/app-debug.apk`、`android/app/build/outputs/apk/release/app-release.apk`。
- 单测报告：`android/app/build/reports/tests/testDebugUnitTest/index.html`。
- 2026-12-24 W14 实测：`testDebugUnitTest + assembleDebug + assembleRelease` 成功，22/22 单测通过、0 编译警告；debug APK 43,212,298 字节，sha256 `e43582c0c452a2cfbf9d0ce39f318eb9d242d7ff8ffae16dce1e554aaf559d99`（体积随代码变化，以当次构建为准）。
- 2026-12-24 W16（FFI 只读链路预集成）：`testDebugUnitTest` **50/50** 通过（既有 23 + 新增 27）；`assembleDebug` + `assembleRelease` 成功。debug APK 51,003,492 B，release APK 11,630,401 B（双 ABI `.so` + JNA 合计约 6.0 MB 原生库；release R8 已实测 JNA/UniFFI 可用）；详见 [`docs/FFI_INTEGRATION.md`](docs/FFI_INTEGRATION.md)。
- 2026-12-24 W17（客户端本地缓存/索引骨架）：`testDebugUnitTest` **66/66** 通过（既有 50 + 新增 16：`LocalCacheStoreTest` 11、`DemoCacheSeedTest` 5）；`assembleDebug` 成功、0 编译警告；debug APK 51,014,124 B、sha256 `c4c3a859097f762c66b6612e6c4b28d5fa36233023438a0843a7205f35493928`（以当次构建为准）。演示种子实测：L0 目录 41 条 13 KB、L1 元数据 8 条 11 KB、L2 媒体 25 条 1.9 MB，合计 1.9 MB / 2 GB；状态 已缓存 27 / 未缓存 8 / 已过期 6；5554 设置页统计、清理归零与重启保留、深浅色与图库角标一致已实测；详见 [`docs/CACHE_LAYER.md`](docs/CACHE_LAYER.md)。
- **release 构建**：已启用 R8（`isMinifyEnabled`/`isShrinkResources`，规则见 `app/proguard-rules.pro`）。**正式签名尚未配置**，release 暂复用 debug 签名仅用于模拟器基线测量，不得对外分发。2026-12-24 W14（演示图与图标 WebP 瘦身后）：release APK **5,313,545 字节**，sha256 `f43afaf5b990f1cc5a480e9a749cb6cfa1a571b1832f0856bb99217b27500099`；W13 同源 WebP 前为 5,845,612 字节（净减 532,067 字节 / -9.1%）。M2 早期基线 5,577,944 字节（sha256 `3bb141ab…`，构建于 W13 之前）；双机冷启动 712 ms（手机）/ 875.5 ms（平板），冒烟无 FATAL/ANR。拆解、WebP 前后字节与结论见 [`docs/M2_SIZE_BASELINE.md`](docs/M2_SIZE_BASELINE.md)。
- **2026-12-25 首版基线（M3 远程只读 + M3-2 预览/正文/缓存 + U1/U2 修复后）**：`./gradlew :app:testDebugUnitTest :app:assembleDebug --no-daemon` → 14 套件 **120/120** 通过、0 失败；debug APK **54,247,984 B**（含 x86_64 + arm64-v8a `.so`；体积随代码与 `.so` 变化，以当次构建为准）；release APK **12,195,165 B**（R8，双 ABI）——**仍为 debug 签名（`CN=Android Debug`），不得对外分发**；`crates/android-ffi` **28/28** 单测通过；`python scripts/hygiene.py` **0 违规**（扫描 2118 个跟踪文件）。详见仓库外证据 `android_first_release_checklist.md` 与 `android_evidence_first_release/`。
- **10k 目录/预览实测（2026-12-25，双 AVD + 合成 mock，含 U2 修复）**：10000 条 = 5000 图 + 5000 剪藏，9 分片 4,455,838 B；连接 12 请求 / 4,457,079 B 全 200；L0+世代落盘 **4.2–4.9 s**（手机 4.80 s / 平板 4.30 s）；图库首屏 6 张唯一预览 40,315 B 全部出图 **3.1–3.3 s**；UI 可见上界 8.06 s（手机）/ 9.89 s（平板，含 uiautomator dump 2.2–2.4 s/次开销）；全程无 ANR/FATAL/崩溃，缓存统计与 `run-as` 索引一致。**局限与阈值待定**：样本唯一预览仅 200 个（5000 引用复用）、每页仅 6 条（未测 K=20/40/60）、仅模拟器 localhost 无 RTT/弱网；`TECH_PLAN.md` §10 的 100 ms RTT 试验目标（目录首屏 ≤5 s、缩略图首屏 ≤10 s）按外推目录落盘约 5.5–6.1 s，接近/略超 5 s，**正式阈值与真实 RTT/真机复测待定**；证据见仓库外 `android_perf10k_final.md` 与 `android_evidence_perf10k/`。
- **jniLibs 与 FFI 版本一致性**：`app/src/main/jniLibs/{x86_64,arm64-v8a}/libfullfold_android_ffi.so` 不入库；换 worktree、拉取新提交或 FFI 代码有改动后，必须用与当前提交一致的 `crates/android-ffi` 重新执行 `android/scripts/build_rust.sh all` 注入 `.so` 并同步入库的 Kotlin 绑定，避免旧 `.so` 与绑定不匹配（发版打包脚本需校验版本/哈希）。

## 模拟器（双 AVD）

本机预建两个 AVD，共用 API 35 `google_apis;x86_64` 镜像：

- **手机** `ff_phone`：Pixel 7 风格 1080×2400 @420dpi，端口 `5554`；
- **平板** `ff_tablet`：Pixel Tablet 风格 2560×1600 @320dpi，端口 `5556`（可切竖屏验证自适应）。

启动参数（无窗口 headless；需要肉眼交互时去掉 `-no-window`）：

```bash
JAVA_HOME="C:/Users/alice/AppData/Local/Programs/AndroidStudio/jbr" \
ANDROID_HOME="C:/Users/alice/AppData/Local/Android/Sdk" \
ANDROID_AVD_HOME="C:/Users/alice/.android/avd" \
"$ANDROID_HOME/emulator/emulator.exe" -avd ff_phone -port 5554 \
  -no-snapshot -gpu swiftshader_indirect -no-boot-anim -no-window &

# 平板：-avd ff_tablet -port 5556（其余参数相同）
```

等待就绪：`adb -s emulator-5554 wait-for-device`，随后轮询 `adb -s emulator-5554 shell getprop sys.boot_completed` 为 `1`。

安装与启动：

```bash
ADB="C:/Users/alice/AppData/Local/Android/Sdk/platform-tools/adb.exe"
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
│   ├── data/            # LibraryRepository 契约、Models、Demo* 合成演示样例库、图片解码
│   │   ├── cache/       # L0 目录 / L1 元数据 / L2 媒体缓存、2GB 预算 LRU、状态推导、文件持久化、批量落盘（万级目录）
│   │   └── remote/      # 远程只读现状：WorkerRemoteClient（配对 qp_→qm_ / 目录 / 正文 / 预览 / 资源）、
│   │                    # WorkerSessionFacade、RemoteLibraryRepository（L0/L1/L2 离线与按需加载）、
│   │                    # RemoteCatalogMapper / RemoteMarkdownParser / RemoteReadModels、
│   │                    # RemoteConnectionStore（Keystore 加密、脱敏）、AndroidRemoteConnectionStore；
│   │                    # FfiReadOnlySource/Controller 为 W16 验证链路，保留回归
│   ├── ui/              # AppShell/Sidebar、Clips/Gallery/Search/Settings、SettingsRemoteCard / SettingsSyncCards、
│   │   ├── ffi/         # FfiReadOnlyScreen（设置 → 演示与模拟入口，W16 验证页）
│   │   ├── sync/        # 云同步连接流程（首次连接/选择存储/Cloudflare 部署/断开确认；当前展示与占位）
│   │   ├── LibraryPresentation.kt  # 演示库 vs 远程只读库的 UI 显隐/文案取向（设置卡、侧栏状态、封面/时长判定）
│   │   └── components/、theme/（Reader/ImageViewer/FilterPanel 等页面在同级 ui/）
│   └── uniffi/fullfold_android_ffi/  # build_rust.sh 生成的 Kotlin 绑定（入库；.so 不入库）
├── app/src/main/res/    # strings.xml（默认中文）、values-en、颜色/主题、图标
├── app/src/main/assets/demo/images/   # 随包合成展示素材
├── app/src/test/java/com/lzjin/fullfold/  # 120 项 JVM 单测（data/cache、data/remote、ui 等，见 reports）
└── docs/                # TECH_PLAN.md、CACHE_LAYER.md、FFI_INTEGRATION.md、M2_REPORT.md、M2_SIZE_BASELINE.md、PAUSE-HANDOFF.md
```

数据契约要点：`LibraryRepository` 提供 `observeLibraryMeta`、`pageGallery` / `pageClips`（确定性排序、分页越界返回空页并带真实 `total`）、`galleryItem` / `clip`、`search`（仅已同步元数据）、`refresh`；库身份含 `libraryId` / `name` / `kind`（`DEMO` 或 `REMOTE_WORKER`）/ `readOnly` / `version` / `commitHash`；条目带 `CacheState`（`CACHED / UNCACHED / STALE`）与 `ItemStatus`（`INBOX / NORMAL / ARCHIVED / TRASHED`），回收站条目只出现在回收站视图中，不进入「全部 / 收件箱 / 归档」、文件夹/标签筛选与搜索结果。演示样例与远程只读共用同一契约与 UI，仅由 `LibraryPresentation` 切换演示卡/同步占位/侧栏状态等显隐。

> 待办口径：`settings_about_*` / `settings_readonly_*` / `settings_demo_*` / `settings_sync_*` 等部分文案仍带「预览版 / 离线演示 / 暂未开放」旧口径；正式中文与 English 草稿见仓库外 `android_about_copy_draft.md`，待拍板后统一落地。检查更新当前仍为占位，方案见 `android_update_check_proposal.md`。
