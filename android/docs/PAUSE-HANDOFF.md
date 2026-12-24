# Android v1 暂停交接（PAUSE-HANDOFF）

暂停时间：2026-12-24 14:04 +0800（Fullstop 指示：立即暂停安卓开发，电脑要用，等方案侧通知再恢复）。

## 当前分支与提交
- 主工作树：`C:/Users/Full stop/orca/workspaces/fullfold/android-v1`，分支 `feat/android-v1`（基于 `origin/main` = `2b17ef85`）。
- 最近提交：
  - `8d0d35c3` `wip(android): pause batch 2 v3 IA and read-only contract refactor`（本地，未 push，**未编译验证**）
  - `8c14b81e` `feat(android): scaffold read-only Compose shell with demo library`（13:43:43 已 push 至 `origin/feat/android-v1`）
- 旁路 worktree（保留勿删）：`C:/Users/Full stop/orca/workspaces/fullfold/android-ffi-spike`，分支 `feat/android-ffi-spike`（基于 `origin/feat/v0110-cloud-sync` = `98a21bef`），最近提交 `547e0093`（本地，未 push）。未改动 `v0110-cloud-sync` worktree 与 main。
- 两 worktree 工作区均干净，无未提交/未跟踪半成品；截图与日志等证据均在仓库外 `C:/Users/Full stop/AppData/Roaming/orca/chat-scratch/a9df5197069c61a5f25315d0bb9c2c0c/android-evidence/`。

## 已完成并验证
1. 开发环境（证据 `android-evidence/env/`）：
   - Android Studio 2026.2.3.7 解压至 `C:\Users\Full stop\AppData\Local\Programs\AndroidStudio`（内置 JBR OpenJDK 25.0.4.1，已设用户级 `JAVA_HOME`/`ANDROID_HOME`）。
   - SDK：`C:\Users\Full stop\AppData\Local\Android\Sdk`；platform-tools 37.0.3、emulator 37.3.10.0、platforms 35/36.1/37.2、build-tools 37.0.0/36.1.0、system-images `android-35;google_apis;x86_64` rev9。
   - WHPX(10.0.22631) 实测可用；AVD：`ff_phone`（pixel_7 1080×2400@420，2048M）、`ff_tablet`（pixel_tablet 2560×1600@320，3072M），数据盘各 4096M；headless 参数 `-no-snapshot -gpu swiftshader_indirect -no-boot-anim -no-window`；已验证双 AVD 同时在线与真实桌面截图（phone 1.37MB / tablet 2.88MB / tablet-portrait 3.03MB）。
   - 已知环境坑：API 36/36.1/37.2 的 google_apis 镜像触发上游 `ReadColorBufferDma` 断言，SurfaceFlinger 循环崩溃、screencap 失效；已删除这三套镜像，仅保留 API 35 稳定镜像。`extras;google;Android_Emulator_Hypervisor_Driver` 已从官方源下架（WHPX 可用，不阻塞）。
2. M0 脚手架（`8c14b81e`，76 文件仅 `android/`）：Kotlin + Compose 只读壳，包名 `com.lzjin.fullfold`，版本 0.1.0，minSdk 29 / compileSdk 37.2 / targetSdk 37；AGP 9.5.3、Gradle 9.6.0、Kotlin 2.2.20、Compose BOM 2026.12.00。浅深主题 token（浅 #FFFFFF/#F4F4F6/#2F7CF6；深 #141416/#1C1C1E/#409CFF；圆角 20/12/10/9/8）、`LibraryRepository`/`DemoLibraryRepository`、演示库 28 图库项（4 文件夹/3 视频/8 收藏）+ 5 篇合成剪藏（8 处只读批注）+ 32 个展示素材；页面：图库/看图（缩放/切图/只读信息）/剪藏/阅读器（只读高亮批注）/搜索/设置 + 手机四项底栏 + 平板 240dp 侧栏。
   - 验证：`testDebugUnitTest + assembleDebug` 通过（17s，5 单测全绿，0 警告），APK 43,202,141 B（sha256 `b9328739be9a0b7069debd1f271290af4c64f27a94fb99c978e2f7231410cfd6`）；双 AVD `install` 成功、冷启动 1118ms/1240ms、全程无 FATAL/ANR；16 张实拍 + 拼图 `android-evidence/ui-m0/montage-m0.png`（证据 `android-evidence/ui-m0/`）。
   - M0 实拍待修轻微项：A 手机剪藏第二卡标题孤字「法」+ 摘要/高亮徽标间距 11px；C 平板内容区底部缺 navigationBars inset 导致首屏底部裁切。
3. Batch 2 进行中（`8d0d35c3`，本地 WIP，**尚未编译/单测/实拍**）：v3 信息架构与「剪藏→图库→搜索→设置」导航（默认落地剪藏）、收件箱/全部/归档 + 文件夹/标签/回收站/筛选面板、元数据搜索、分页/库身份/缓存状态契约、归档与回收站演示样本、阅读器/看图/设置重构及单测改写。M0 问题 A/C 未实机复核。
4. Rust UniFFI 只读 spike（`android-ffi-spike` @ `547e0093`，证据 `android-evidence/ffi-spike/`）：UniFFI 0.33.0 + NDK 29.0.14206865 构建 x86_64 `.so`（4,053,440 B）；宿主机 8/8 单测通过；本地只读 HTTP 测试服务（写请求 405）；AVD `emulator-5554` 安装启动（冷启动 687ms），读取并校验 2 条合成条目（requests=5），媒体经哈希校验落盘 608B PNG 且 sha256 与源一致。未完成：arm64-v8a 构建与体积、strip/release APK 体积、取消/超时按钮上机截图、`<` 文案小修、文档与证据索引补全。
5. 参考件已下载（`android-evidence/refs/`）：`android-fullfold-prototype-20261224-v3.html`、`android-fullfold-prototype-v3-contact-sheet.png`、`review.md`；方案侧结论/评审要点见 `android-evidence/` 同级的 `android-tech-plan-notes.md`（scratch 目录）。

## 未完成与未提交清单
- 未提交文件：无（两个 worktree 均干净）。
- 未完成事项：
  1. `android-v1`：修复 `8d0d35c3` 编译/警告 → 跑 `testDebugUnitTest + assembleDebug`；创建 `android/docs/TECH_PLAN.md` 与 `android/README.md`；双 AVD 对照 v3 实拍（手机/平板横竖屏、分屏、大字体、旋转、浅深色）并复核 M0 问题 A/C。
  2. FFI spike：arm64-v8a、`.so`/release 体积、取消/超时上机验证、文档收尾。
  3. 后续：M2 真机 API 29/16KB 页与请求数/字节数/峰值内存核算、M3 两项阻断（轻量目录+预览对象、服务端真只读凭据）、直装更新清单与 dev 包名、Android Keystore。

## 当前资源状态
- 模拟器 `emulator-5554`/`emulator-5556` 已关闭；Gradle/Kotlin Java 守护进程、adb server 已停止；无残留编译任务。
- C 盘：931G 总量，剩余约 **106 GB**（2026-12-24 14:04）。

## 恢复时第一步
1. 等方案侧明确通知再开工，不自动继续。
2. 启动双 AVD（API 35 镜像）：
   `JAVA_HOME=C:/Users/Full stop/AppData/Local/Programs/AndroidStudio/jbr ANDROID_HOME=C:/Users/Full stop/AppData/Local/Android/Sdk ANDROID_AVD_HOME=C:/Users/Full stop/.android/avd "$ANDROID_HOME/emulator/emulator.exe" -avd ff_phone -port 5554 -no-snapshot -gpu swiftshader_indirect -no-boot-anim -no-window &`（平板 `-avd ff_tablet -port 5556`）。
3. 在 `android-v1` 先编译验证 `8d0d35c3`：`JAVA_HOME=... ./gradlew.bat testDebugUnitTest assembleDebug --no-daemon`（修复后补 `TECH_PLAN.md`/`README.md`），再派 medium 档 worker 双 AVD 实拍对照 v3；验证通过后按规则 push `feat/android-v1`（不 push main，合入等方案侧确认）。
4. 同步续作 `android-ffi-spike` 的 arm64/体积与取消/超时验证，并回写 `TECH_PLAN.md`。
