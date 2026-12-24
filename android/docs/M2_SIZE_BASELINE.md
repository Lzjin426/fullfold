# Fullfold Android M2：主 app release 构建体积 / 依赖拆解与冷启动基线

测量日期：2026-12-24（19:16–19:20 +0800）；基线 HEAD `bd485d0e`（分支 `feat/android-v1`）。本文件只记录本次基线的配置、实测数据、结论与待办；原始日志、截图与拆解清单在仓库外证据目录 `android-evidence/m2-app-release/`（见其 `INDEX.md`）。

## 1. 本次配置变更

- `app/build.gradle.kts` 的 `release` buildType：
  - `isMinifyEnabled = true`、`isShrinkResources = true`；
  - `proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")`；
  - 正式签名尚未配置，**临时复用 `signingConfigs.getByName("debug")` 仅用于模拟器安装实测与基线测量，正式签名另配**（与旁路 `feat/android-ffi-spike` 一致），不可用于对外分发。
- `app/proguard-rules.pro`：仅保留说明性注释，无额外 keep 规则（Compose / Material3 / AndroidX 通过 AAR consumer rules 自带规则；release 实测无缺类，暂无需补充）。
- `debug` buildType、业务代码与依赖均未改动。

### 复现命令

```bash
cd android
JAVA_HOME="C:/Users/Full stop/AppData/Local/Programs/AndroidStudio/jbr" \
ANDROID_HOME="C:/Users/Full stop/AppData/Local/Android/Sdk" \
./gradlew.bat testDebugUnitTest assembleDebug assembleRelease --no-daemon

# 依赖树（release 运行时）
./gradlew.bat :app:dependencies --configuration releaseRuntimeClasspath --no-daemon
```

## 2. 构建与产物结果

- `testDebugUnitTest`：8/8 通过（`DemoLibraryRepositoryTest`，0 失败 / 0 跳过）；`assembleDebug`、`assembleRelease` 成功；构建日志 0 编译警告。
- release R8 正常完成（`minifyReleaseWithR8`、`shrinkReleaseResources`/`optimizeReleaseResources`、`lintVitalRelease` 均通过），未触发任何 R8 缺类回退。

| 构建 | 路径（构建后） | 字节 | SHA-256 |
|---|---|---|---|
| debug | `app/build/outputs/apk/debug/app-debug.apk` | 43,933,789 | `274baad93cea1fed6f730edceb2ccef3be02349c3436303c2337c1f4f498cec5` |
| release | `app/build/outputs/apk/release/app-release.apk` | 5,577,944 | `3bb141abe5f2e7b9b8da31c449066d25335e78268094bf176e57b0aa700e03b4` |

- release / debug = **12.7%**（缩小 **87.3%**，约 7.88×；净减 38,355,845 字节）。
- 本批未将任何截图、日志、APK 或 `build/` 产物加入 git（`git status` 仅 `android/` 配置与文档）。

## 3. 依赖拆解（`releaseRuntimeClasspath`）

- 顶层声明 10 项：kotlin-stdlib 2.2.20、core-ktx 1.20.0、activity-compose 1.13.1、lifecycle-viewmodel-compose 2.11.1、compose-bom 2026.12.00（解析：compose ui 1.13.1、foundation 1.13.1、material3 1.5.0）、kotlinx-coroutines-android 1.11.0、icons-lucide 1.1.0（排除 `org.jetbrains.compose.foundation:foundation`）。
- 传递解析后唯一 artifact **104 个**；按 group 计：`androidx.lifecycle` 18、`androidx.compose.ui` 12、`androidx.compose.runtime` 8、`org.jetbrains.kotlinx` 7、`androidx.savedstate` 5、`androidx.compose.foundation` 4、`androidx.compose.material3` 4、`androidx.compose.animation` 4、`androidx.navigationevent` 4、`androidx.window` 3、`androidx.activity` 3、`androidx.graphics` 3。
- 未引入 Hilt / Room / Navigation / OkHttp 等重依赖；运行时 classpath 无测试依赖。
- R8 结果：mapping 保留 **3,211** 个类，usage 列出 **5,583** 个被整体移除的类；Lucide 图标库仅保留源码实际引用的十余个图标（R8 映射中 `com.composables.icons.lucide` 仅余 2 个条目，usage 列出 34 个整体删除的图标类，其余未用图标类被裁剪/合并），debug 中 8 个 dex 的 39.48 MB 降至单 dex 2.30 MB。

## 4. APK 内容拆解（未压缩条目字节，`unzip -v`）

| 类别 | debug（字节 / 占比 / 条目） | release（字节 / 占比 / 条目） | 变化说明 |
|---|---|---|---|
| `classes*.dex` | 39,477,248 / 91.3% / 8 个 | 2,296,440 / 41.0% / 1 个（`classes.dex`） | R8 压缩 + 单 dex；两者均 `Stored`（未压缩） |
| `assets/` | 2,819,032 / 6.5% / 32 个 | 2,826,106 / 50.5% / 34 个 | 32 张随包合成演示图（2,819,032 B）+ baseline.prof/profm（7,074 B）；图片已压缩格式，`Stored` |
| `resources.arsc` | 582,240 / 1.4% / 1 | 171,248 / 3.1% / 1 | `shrinkResources` 后大幅缩小 |
| `res/` | 207,344 / 0.5% / 42 | 159,191 / 2.8% / 4 | 仅剩启动图标 PNG（157,991 B）+ 3 个 XML（`0K/BW/Qr`，资源路径混淆）；debug 的 notification 图标/布局/颜色等全被裁掉 |
| `META-INF/` | 51,445 / 0.1% / 61 | 51,391 / 0.9% / 62 | 签名与元数据（含 debug/release 共用 debug 密钥） |
| `lib/` | 35,592 / 0.1% / 4 | 35,592 / 0.6% / 4 | 仅 `libandroidx.graphics.path.so`，4 ABI（arm64-v8a、armeabi-v7a、x86、x86_64） |
| 其他（`AndroidManifest.xml`、kotlin builtins、`DebugProbesKt.bin`） | 58,649 / 0.1% | 58,597 / 1.0% | manifest 压缩，其余 `Stored` |
| **合计（未压缩条码）** | **43,231,550** | **5,598,565** | APK 文件本身 43,933,789 / 5,577,944 B（差值为 zip 结构/对齐） |

- debug dex 明细：`classes.dex` 19,971,440、`classes5.dex` 18,269,088、`classes7.dex` 655,760、`classes8.dex` 284,524、`classes3.dex` 99,648、`classes4.dex` 92,884、`classes2.dex` 60,968、`classes6.dex` 42,936。
- release 压缩方式：41 个条目 `Stored`（dex、arsc、资源、演示图、`.so`，合计 5,487,377 B），75 个条目 `Defl:N`（合计 33,583 B）；体积几乎等于未压缩内容之和，后续减包只能靠删内容或降采样。

## 5. 结论：主要体积构成、可裁剪项与估算

release 包 5.58 MB 中，**随包演示图 2.82 MB（50.5%）+ 单 dex 2.30 MB（41.0%）** 已占 **91.5%**；apk 壳（arsc/res/lib/manifest/META-INF）合计不到 0.5 MB。

1. **演示资源（2.82 MB，最大项，本批不裁剪）**：首版只读演示库（`DemoLibraryRepository`）目前是唯一数据源，32 张合成图必须随包。可选裁剪方向：全量转 WebP / 降采样到列表与阅读所需尺寸可估省约 0.8–1.5 MB；M3 接入远端只读库后演示库可整体移除，届时 APK 可降至约 2.7 MB。
2. **dex（2.30 MB，41.0%）**：已是 Compose + Material3 + Activity/Lifecycle 的 R8 后基线，R8 已裁掉 5,583 个类与几乎全部 Lucide 图标；进一步仅剩微小空间（kotlin builtins 约 50 KB、DebugProbesKt 1.7 KB、baseline.prof 6 KB，皆不建议动）。若未来需极限减包，可评估去掉 material3 仅用 foundation（收益有限、UI 返工大，不推荐）。
3. **资源壳（resources.arsc 171 KB + res 159 KB）**：`isShrinkResources` 已生效；剩余主要是启动图标 PNG（158 KB）与压缩后的 arsc。把启动图标换成 WebP/适度降档可再省约 0.1 MB，优先级低。
4. **`lib/`（35.6 KB，4 ABI）**：当前 native 体积极小；真正影响体积的是后续接入 Rust FFI（`libfullfold_android_ffi.so`，FFI spike 未 strip 约 3.87 MiB/ABI）——M2/M3 必须同步定 ABI 发布范围（如仅 arm64-v8a，模拟器 x86_64 用 debug/splits），否则多 ABI 会显著放大 release 体积。
5. **缺失的基线配置（待办）**：① 正式 release 签名（keystore/签名配置，当前仅 debug 签名占位）；② ABI 策略（splits / bundle）；③ 规范的 Baseline Profile 生成（目前只有默认 `assets/dexopt/baseline.prof` 6.3 KB，冷启动优化空间留给 M2 专项）；④ 依赖版本仍由 `libs.versions.toml` 管理，未做版本锁/依赖更新策略审计。

## 6. 上机验证（API 35 x86_64 AVD，release APK）

两台 AVD 均为 API 35 `google_apis;x86_64`（WHPX），直接 `adb install -r --no-streaming` 覆盖原 debug 包（同包名、同 debug 签名、同 versionCode 1）均 `Success`，设备内 `base.apk` 大小 5,577,944 B，确认安装的是 release APK。冷启动口径：`am force-stop` → 等待 2 s → `am start -W`，每机 2 次。

| 设备 | 第 1 次 TotalTime / WaitTime | 第 2 次 TotalTime / WaitTime | 均值 TotalTime |
|---|---|---|---|
| `emulator-5554`（`ff_phone` 1080×2400） | 711 / 712 ms | 713 / 714 ms | 712 ms |
| `emulator-5556`（`ff_tablet` 2560×1600） | 883 / 887 ms | 868 / 871 ms | 875.5 ms |

- 冒烟：手机与平板首屏均默认落地「剪藏」并正常渲染（截图 `rel-phone-clips.png`、`rel-tab-clips.png`）；逐项切换并核对 UI 树文本——手机「图库（26 项）/ 搜索 / 设置 / 阅读器正文与高亮」，平板「图库网格 / 看图查看器（2 / 6，缩放提示）/ 搜索 / 设置（当前库、外观、缓存 2.8 MB）」，均正常渲染，无空白页或图标丢失（Lucide 图标、缩略图、字体、主题色正常）。
- 稳定性：测试期间清空 logcat 后全流程操作，双机 `logcat -d | grep -E "FATAL EXCEPTION|ANR in com.lzjin.fullfold"` 均 **0 命中**。
- 当前安装版本：两台 AVD 保留 release APK（5,577,944 B，sha256 `3bb141ab…`）；需要 debug 时用原命令安装 `app-debug.apk` 即可覆盖（同签名）。

## 7. 待办 / 未决项

- 正式 release 签名与签名校验清单（M4 直装更新前必须完成；本批 release 配置仅为测量基线）。
- 演示图转 WebP/降采样、启动图标压缩（待产品确认演示库资源策略后处理）。
- 接入 Rust FFI 时补 ABI 发布范围与 `.so` strip 后的 release 体积复测。
- Baseline Profile 生成与冷启动优化、API 29 与 arm64 真机的 release 冷启动复测（M2 其余条目）。
