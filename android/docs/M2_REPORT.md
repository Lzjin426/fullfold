# Fullfold Android M2 收口报告

> 收口日期：2026-12-24（UTC+8）；代码基线：本仓 `feat/android-v1`（`59babec5`）。本报告只汇总已落盘证据与稳定结论，不新增代码或构建改动；原始日志、截图、UI dump、符号与 APK 清单均在仓库外 `android-evidence/`（见各目录 `INDEX.md`），不入 git。

## 1. M2 目标与逐项结论

评审 M2 条款（`review.md` §5）：**用与桌面一致的合成协议样本打穿 FFI，记录 arm64/x86_64、API 29/16 KB 的实际启动及体积。做一次取消/杀进程/续拉，量清真实目录和缩略图请求数、字节数与峰值内存。给出只读权限和目录/预览来源的兼容决定，供 M3 排期。** 另见评审 §1 的 M2 体积/依赖核查要求（签名构建 APK/`.so`、冷启动、实际依赖树、原生库 ELF/APK 对齐、ABI 范围）。

| 条款 | 结论 | 实测摘要 | 证据与详情位置 |
|---|---|---|---|
| x86_64 与 arm64-v8a 构建、`.so`/APK 体积 | **已验证（构建/打包）**；arm64 真机运行**待外部签收** | 两 ABI 交叉编译、strip 并打入同一 release APK；release APK **7,860,960 B（7.50 MiB）**；stripped `.so`：x86_64 2,998,816 B / arm64-v8a 2,704,808 B；arm64 仅本机交叉编译与打包，未在 arm64 真机/镜像运行 | 旁路 `feat/android-ffi-spike` 的 `android/docs/FFI_SPIKE.md` §1、§3.4、§8.2；`android-evidence/m2-batch4-spike/INDEX.md` §3 |
| API 29 与 16 KB 页环境启动 | **部分验证**：模拟器实测通过（spike app 与主 app release 均验）；真实 API 29 设备与 arm64 16 KB 设备**待复核** | 新建 `ff_api29`（API 29，4 KB 页）与 `ff_16k`（API 35 `google_apis_ps16k`，`getconf PAGE_SIZE=16384`）两台 x86_64 AVD，安装 release APK、冷启动、读取目录均成功，无本应用 FATAL/ANR；API 29 模拟器大响应截断已定位为模拟器网络栈 slirp 在「大响应 + 写出后立即关闭」时截断，非超时/ureq/协议问题。主 app release（`com.lzjin.fullfold`）在两台 AVD 上安装、默认剪藏与图库/阅读器/搜索/设置渲染正常，冷启动 API 29 **658/708 ms**、16 KB **805/606 ms**，PSS 58,816 KB（API 29）/ 32,862→41,130 KB（16 KB），logcat 无 FATAL/ANR | `FFI_SPIKE.md` §6.1–§6.4、§7.5；`android-evidence/m2-env/INDEX.md`；`android-evidence/m2-app-api29-16k/SUMMARY.md` |
| 16 KB 对齐（ELF/APK） | **已验证** | 两 ABI 的 `libfullfold_android_ffi.so` 各 4 个 `LOAD` 段 `Align=0x4000`；APK 内全部 6 个 `.so`（FFI、JNA、androidx.graphics.path × 2 ABI）均 `0x4000`；`zipalign -c -P 16 -v 4 app-release.apk` `Verification successful`（exit 0） | `FFI_SPIKE.md` §6.3；`android-evidence/m2-env/INDEX.md` §2 |
| 签名构建 APK/`.so` 体积与冷启动 | **部分验证**：当前为 **debug 签名**的 R8 release 基线；正式签名**待配** | 主 app（`android-v1`，`com.lzjin.fullfold`）release **5,577,944 B / 5.58 MB**（debug 43,933,789 B 的 12.7%），双机冷启动 **712 ms（手机）/ 875.5 ms（平板）**；spike app release（含双 ABI FFI）**7,860,960 B**；两者均复用 debug 签名，仅用于模拟器实测，不可分发。spike release 冷启动按运行与设备不同见 §3.2 | `android/docs/M2_SIZE_BASELINE.md` §1–§6；`FFI_SPIKE.md` §3.2、§6.4、§7.5 |
| 依赖树体积瓶颈 | **已验证（拆解与符号级估算）**；对照构建**待验证** | `cargo tree` 显示 `fullfold-core` 带入 rusqlite/image/resvg/usvg 等，但 LTO + `--gc-sections` 后 **SQLite/image/resvg 实际 0 符号**（stripped `.so` 原始字节命中 0）；真实瓶颈是 **TLS 栈（rustls+ring+webpki）**，占 `.so` 符号字节 **42.8%（x86_64）/ 39.5%（arm64-v8a）**；主 app release 中 **assets 占 50.5%**（其中随包合成演示图 2,819,032 B，占 50.4%），**dex 占 41.0%**（单 dex 2.30 MB） | `FFI_SPIKE.md` §8.2；`M2_SIZE_BASELINE.md` §3–§5；`android-evidence/m2-batch4-spike/INDEX.md` §3；`android-evidence/m2-app-release/INDEX.md` |
| 取消/超时/杀进程/续拉 | **已验证（语义与边界）**；可中断传输**待 M2/M3 实现** | 取消为协作式 `AtomicBool`：慢请求下 `Cancelled` 于 **1206 ms** 返回（≤ 当前请求超时，非立即中断）；超时在 `timeout_ms=600` 下 **607 ms** 返回 `TimedOut`。在途 `force-stop` 不产生半成品或 `.part`，已有旧成品保持不变；续拉为**从 `head.json` 全量重拉**（无断点续传），请求数回到 11（目录）或 13（目录 + 媒体） | `FFI_SPIKE.md` §3.3、§8.1；`android-evidence/m2-batch4-spike/INDEX.md` §2 |
| 10k 目录/缩略图请求数、字节数、峰值内存 | **已验证（合成样本 + 估算）**；真实限速网络/WebDAV 与 arm64 真机**待测** | 10k 样本：tree 3,120,149 B / 20,001 条目；10,000 份 `item.json` 6,228,096 B；树内媒体即 128×128 缩略图（256 唯一 PNG，669,252 B）。宿主首屏（绑定 + `fetch_catalog(0,8)`）**11 请求 / 3,125,532 B**；全库扫描 **10,003 请求 / 9,348,702 B**（12.2 s 短连接 / 7.2 s keep-alive）；8 张缩略图 **16 请求**（每条 `item.json` + 媒体）。宿主峰值工作集 **24.68 MB**（+17.70 MB）；设备 PSS：API 35 16 KB 机 +7,130 KB，API 29 机 +18,918 KB（keep-alive 路径）。100/350 ms RTT 外推见 §2.3 | `FFI_SPIKE.md` §7.1–§7.5；`android-evidence/m2-catalog/INDEX.md`；`android-evidence/m2-batch4-spike/INDEX.md` §1 |
| 只读权限与目录/预览来源的兼容决定 | **证据已足够定性；正式方案/优先级待决策** | 只读侧：本地测试服务仅 GET/HEAD、写方法 405，证明的是**客户端行为**，不是服务端权限；现有云同步协议树不含缩略图、目录需逐条 `item.json`。数据已足以证明「逐条 GET 不可行」「缩略图须独立对象」「目录/树需分片或压缩」，但**具体协议与兼容路径、服务端只读凭据方案需方案侧/Fullstop 决策**（见 §3） | `FFI_SPIKE.md` §2、§7.2–§7.6、§8.2；`android/docs/TECH_PLAN.md` §6；`review.md` §1–§2 |

## 2. 关键实测数字汇总

### 2.1 环境

- 工具链：Rust 1.100.1、NDK 29.0.14206865、UniFFI 0.33.0、JNA 5.17.0；主 app AGP 9.5.3 / Kotlin 2.2.20 / Compose BOM 2026.12.00。
- 主 app 基线：`emulator-5554`（API 35 x86_64 手机 1080×2400）、`emulator-5556`（API 35 x86_64 平板 2560×1600）。
- M2 环境：`emulator-5558`（API 29 x86_64，`ff_api29`，页大小 4096）与 `emulator-5560`（API 35 x86_64 `google_apis_ps16k`，`ff_16k`，页大小 16384）；均为 2048 MB RAM、1080×2400@420。
- 样本：10k 合成目录（`test_service.py --catalog-size 10000`，确定性生成，写方法仍 405）；参考源文档 `FFI_SPIKE.md` §7.1、`m2-env/INDEX.md`。

### 2.2 体积与对齐

| 产物 | 字节 | 备注 |
|---|---|---|
| 主 app `app-debug.apk` | 43,933,789 | dex 39.48 MB（8 dex） |
| 主 app `app-release.apk` | 5,577,944 | R8 + shrinkResources；dex 2,296,440 B（41.0%），assets 2,826,106 B（50.5%，含演示图 2,819,032 B） |
| spike `app-release.apk`（x86_64 + arm64-v8a） | 7,860,960 | FFI `.so` 双 ABI 合计 5,703,624 B（72.6%），dex 1,641,324 B（20.9%），JNA 282,896 B（3.6%） |
| spike 单 ABI 估算（同配置） | x86_64-only ≈ 4,980,208；arm64-only ≈ 4,735,136 | 按去除非目标 ABI 原生库估算 |
| `libfullfold_android_ffi.so` x86_64 | 未 strip 4,053,440 / stripped 2,998,816 | 4 个 LOAD 段 `0x4000` |
| `libfullfold_android_ffi.so` arm64-v8a | 未 strip 4,231,368 / stripped 2,704,808 | 4 个 LOAD 段 `0x4000`；未上机运行 |

- TLS 符号占比：x86_64 913,111 B / 42.8%；arm64-v8a 750,667 B / 39.5%。SQLite/image/resvg 符号 0。
- 主 app 冷启动（release，debug 签名，`am force-stop` 后 2 次均值）：手机 TotalTime 712 ms，平板 875.5 ms（`M2_SIZE_BASELINE.md` §6）。
- spike release 冷启动（不同设备/轮次）：`emulator-5556` 397 ms（`FFI_SPIKE.md` §3.2）；API 29 5558 首次 879 ms（§6.4）及后续轮次 623 ms（`m2-batch4-spike/INDEX.md` §1）；16 KB 5560 首次 1008 ms、`force-stop` 后 316 ms（§6.4）、10k 抽样轮次 336 ms（§7.5）。波动来自系统状态，不作单点性能承诺。

### 2.3 10k 目录/缩略图：请求、字节、耗时与内存

样本构成：tree 20,001 条目 / **3,120,149 B**；item.json 10,000 份 / **6,228,096 B**（539–768 B，均值 622.8 B）；缩略图即树内媒体对象，256 张唯一 128×128 PNG / 669,252 B（均值 2,614 B）；总对象 10,260 / 10,018,984 B。

| 场景 | 请求数 | 响应/落盘字节 | 实测耗时 | 峰值/增量内存 |
|---|---|---|---|---|
| 宿主：绑定 `head→commit→tree` | 3 | 3,120,606 B | 28 ms（keep-alive 43 ms） | 空载 6.98 MB → 峰值 **24.68 MB**（+17.70 MB；keep-alive 23.85 MB） |
| 宿主：首屏 `fetch_catalog(0,8)`（含绑定） | 11 | 3,125,532 B | 31 ms（keep-alive 27 ms） | 同上；全库逐页扫描仅保留当前页，不累积 |
| 宿主：全库扫 10,000 条（501 页） | 10,003 | 9,348,702 B | 12,228 ms 短连接 / 7,173 ms keep-alive | 同上 |
| 宿主：缩略图 8 张 | 16（每张 `item.json` + 媒体） | 20,315 B | 23 ms（keep-alive 11 ms） | 同上 |
| 设备 5560（API 35，16 KB 页） | 11 | 3,125,532 B | **5,947 ms**（模拟器每请求约 500 ms） | PSS 35,256 → 42,386 KB（**+7,130 KB**）；Native +6,360 KB；RSS 161,148 → 167,304 KB |
| 设备 5558（API 29，keep-alive 单连接） | 11 | 3,125,532 B | **192 ms**（首次）/ **269 ms**（干净重跑） | PSS 34,027 → 52,945 KB（**+18,918 KB**）；Native +14,292 KB；Java +1,804 KB |

- 连接复用核验：keep-alive 下 1,000 条扫描 1,030 请求仅 **2 条 TCP 连接**；10k 首屏 11 请求全部同一连接。API 29 模拟器默认短连接下 10k 失败已定位为 slirp 截断（127 ms 即失败，非 4 s 超时；`toybox nc` 同机复现；keep-alive 或延迟关闭后成功），真实 API 29 设备待复核。
- 外推假设：每对象 1 次串行请求、RTT 即每请求延迟（WebDAV 默认 350 ms / 蜂窝 100 ms）、不计响应体传输与 TLS 握手、并发恒为 1。

| 场景（串行） | 100 ms RTT | 350 ms RTT |
|---|---|---|
| 首屏目录（11 请求） | 1.1 s + tree 3.12 MB 传输 | 3.85 s + 3.12 MB |
| 首屏 + 8 张缩略图（27 请求） | 2.7 s + 3.14 MB | 9.45 s + 3.14 MB |
| 全库目录 10k（10,003 请求，仅请求间隔） | ≈ 1,000 s ≈ **16.7 min** | ≈ 3,501 s ≈ **58.4 min** |
| 全库缩略图 10k（20,000 请求） | ≈ 2,000 s ≈ **33.3 min** | ≈ 7,000 s ≈ **116.7 min**（另计约 26.1 MB） |

- 缩略图缓存外推：10k 条均唯一时约 **26.1 MB**（样本 256 唯一图池去重后仅 669 KB）。FFI 当前不缓存 `item.json`。
- 取消/超时：`prefix=slow`（1200 ms）取消实测 1206 ms 返回 `Cancelled`；`prefix=stall`（2500 ms）+ `timeout_ms=600` 实测 607 ms 返回 `TimedOut`。
- 强杀/续拉：A 目录在途杀（杀前 1 请求 / 170 B）→ 重启后 11 请求 / 3,125,532 B；B 媒体在途杀（杀前 2 请求）→ 重启后 13 请求 / 3,127,803 B；C 已有成品重拉在途杀 → 旧成品 1732 B 保持不变，续拉 13 请求后原子替换，sha 一致；均无 `.part`/半成品残留。

## 3. 对 M3 的结论与待决事项

### 3.1 已可下结论的工程事实（不需要再测即可排期）

1. **逐条 `item.json` 拉目录不可行**：10k 需要 10,003 请求，350 ms 串行间隔下仅间隔约 58.4 min，100 ms 下仍 16.7 min；首屏渲染至少需要目录摘要，不能靠分页掩盖。
2. **tree 是首屏主载荷与内存主占用**：3.12 MB / 20,001 条目占首屏字节 99.8%；host 峰值 +17.7 MB，设备 Native Heap +6.4 MB（API 35）/ +14.3 MB（API 29）。3.12 MB 单响应在低速链路或 100 ms 高丢包下可能触碰 4 s 单请求超时。
3. **缩略图单独成对象是硬需求**：当前树内媒体是原图/缩略图混合且无独立缩略图对象，随机取图 = 2 请求（`item.json` + 媒体）；10k 全量即 20,000 请求。独立对象/确定性路径 + 客户端缓存（约 26 MB/10k）才能避免请求放大。
4. **连接复用与并发需提升为契约**：keep-alive 下 10k 首屏 11 请求走单连接，扫描从 12.2 s 降到 7.2 s；API 29 模拟器短连接大响应截断表明「大响应 + 立刻关闭」不可靠，真实网络下还应处理截断/重试。串行 `Mutex` 并发=1 是当前基线，item/缩略图并发 2–4 需在保持单对象校验与取消语义下评估。
5. **取消与超时语义有边界**：`cancel()` 是协作式标志，不打断阻塞读；要秒级中断大对象需要可中断传输（分块读 + 取消句柄或更低单请求超时）。超时映射准确（607 ms vs 600 ms 配置）。
6. **体积瓶颈不是 SQLite/image/resvg**：它们已是 0 符号，不要以「减包」为由误删 core 能力；真正可裁的是 TLS 栈（42.8% / 39.5% 符号）与 ABI 数量。
7. **强杀安全成立**：校验全部通过后才写 `.part` 并原子改名，杀进程不留半成品、不破坏旧成品；但续拉是整对象/整目录重拉，无字节级断点续传。孤儿 `.part` 仅在写临时文件到改名之间的微秒窗口可能出现，可在启动时清理。

### 3.2 待决事项清单（按优先级，供方案侧 / Fullstop 决策）

| 优先级 | 待决事项 | 证据现状 | 建议方向 / 需谁定 |
|---|---|---|---|
| P0（M3 阻断） | **目录元数据方案**：摘要并入 tree / 独立 manifest / 分片对象；tree 是否压缩或按年月分片 | 10k tree 3.12 MB、逐条 `item.json` 已证不可行；`Head/Tree` 严格拒绝未知字段 | 方案侧出协议设计 + 旧库降级路径（限量分批显示并明示「目录仍在同步，搜索仅含已就绪条目」）；Fullstop 定是否接受协议扩展/发布范围。**另立需求，不在本批** |
| P0（M3 阻断） | **缩略图独立对象 + 确定性路径 + 客户端缓存** | 现协议 `cache/thumbs` 不参与同步；取一张图 2 请求 | 方案侧定对象布局与受限尺寸预览对象；与目录方案一起验收 |
| P0（M3 阻断） | **手机真只读凭据**（服务端强制只读、可撤销） | 现有 S3/WebDAV 探测含写；Cloudflare 配对码换共享密钥；测试服务 405 只证明客户端只读 | Worker 发放按库限定的只读凭据，测试验证服务端拒写删；**另立需求，不在本批**；本报告只列依赖关系 |
| P1 | **连接复用、并发 2–4 与单请求超时策略** | 串行 11 请求首屏；4 s 超时对 3.12 MB tree 偏紧 | 明确 keep-alive 契约、单请求超时与重试/截断处理；评估 item/媒体并发 2–4 下的校验与取消语义 |
| P1 | **可中断传输** | `cancel()` 协作式，响应 ≤ 当前请求超时 | 若要求大对象秒级取消，改为分块读 + 取消句柄，或降低单对象超时 |
| P1 | **TLS 栈与 ABI 范围取舍** | TLS 占 `.so` 符号 42.8%（x86_64）/ 39.5%（arm64）；收口 TLS feature 估算省约 0.9–1.2 MB/ABI；拆分 `sync/protocol` 为独立 crate 不直接减小 `.so` 但缩短构建、收敛依赖；ABI 拆分每设备省约 2.88–3.13 MB | 方案侧/Fullstop 决策：是否保留 rustls+ring、是否用平台 TLS（需 Android 实测信任根/私有 CA）、是否仅发 arm64-v8a 或用 App Bundle 按 ABI 拆分；`panic=abort` 为需评审备选 |
| P1 | **正式签名、Baseline Profile、演示图裁剪** | 当前 release 为 debug 签名；主 app assets 演示图 2,819,032 B 占 APK 50.4%；默认 baseline.prof 仅 6.3 KB | 方案侧/Fullstop：定正式 keystore 与签名校验清单、是否本批做 Baseline Profile、演示图转 WebP/降采样或 M3 接远端库后整体移除（可降至约 2.7 MB） |
| P2 | **外部真机复核** | 仅 x86_64 AVD；arm64 未运行；真实 API 29 设备未验；真实 WebDAV/限速未测 | 派真机/外部验收：arm64 真机（含 16 KB 页）、真实 API 29 设备大响应、真实 WebDAV 限速与 100/350 ms RTT 替换估算 |

### 3.3 与 M3 的衔接

- M3 若接入同步，**目录与缩略图进入同步协议、手机真只读凭据**两项必须先解（`TECH_PLAN.md` §6.1/§6.2）；本报告只提供排期所需的实测依赖：目录方案决定首屏请求数次数量级（从 10,003 → 个位数），缩略图方案决定首屏/全库请求数（从 2×N → 1×N 或复用），凭据方案决定服务端是否真正只读。
- 在两项落地前，M3 可继续用 MinIO / 测试 WebDAV / 本地 Worker 验证只读逻辑，但建议保留现有合成样本入口与 405 只读测试服务作为回归基线。

## 4. 复现入口

- **文档**：本仓 `android/docs/TECH_PLAN.md`、`android/docs/M2_SIZE_BASELINE.md`；旁路 `feat/android-ffi-spike` 的 `android/docs/FFI_SPIKE.md`（§1–§8，最新结论）；评审条款 `review.md` §1–§2、§5。
- **仓库外证据索引**：`android-evidence/m2-env/INDEX.md`（环境启动/对齐/截图）、`android-evidence/m2-catalog/INDEX.md`（10k 宿主/设备样本）、`android-evidence/m2-batch4-spike/INDEX.md`（API 29 keep-alive、强杀续拉、体积/依赖）、`android-evidence/m2-app-release/INDEX.md`（主 app release 体积/冷启动/冒烟）。
- **关键命令**（均见对应 INDEX；需固定 `JAVA_HOME`/`ANDROID_HOME`）：
  - Rust 构建与 16 KB 对齐：`android/scripts/build_rust.sh aarch64-linux-android`（`RUSTFLAGS` 已含 `-Wl,-z,max-page-size=16384`）；`llvm-readelf -l`、`zipalign -c -P 16 -v 4`。
  - 10k 只读服务：`python android/tools/test_service.py --catalog-size 10000 --keep-alive --port 8787 --summary ...`；宿主测量：`cargo run -p fullfold-android-ffi --example measure_catalog --locked -- http://127.0.0.1:8787 sync <dir> 10000 8 5000`。
  - 设备：`adb -s emulator-5558 install -r android/app/build/outputs/apk/release/app-release.apk`；`am start -W -n com.lzjin.fullfold.spike/.MainActivity`；强杀/续拉用 `test_service_delay_sync.py --sync-delay-ms 1000` + `am force-stop` + `run-as ... ls/sha256sum`。
  - 主 app release：`./gradlew.bat testDebugUnitTest assembleDebug assembleRelease --no-daemon`；依赖树 `:app:dependencies --configuration releaseRuntimeClasspath`。

## 5. 风险与遗留

- **未实机验证**：arm64-v8a 仅交叉编译/打包/strip 体积，未在 arm64 真机或 arm64 16 KB 镜像上运行目录/媒体/取消/超时；API 29 仅模拟器（真实 API 29 设备的大响应行为待复核）；16 KB 仅 x86_64 镜像，arm64 16 KB 设备待验；所有 RTT 外推均非真实限速/WebDAV 实测。
- **模拟器特异性**：API 29 大响应截断由模拟器 slirp「大响应 + 立即关闭」触发，不能直接等同真机；16 KB 镜像单请求约 500 ms 延迟也属模拟器特性；测试结果不代表真实网络性能。
- **估算性质**：TLS 裁剪 0.9–1.2 MB/ABI、单 ABI 4.7–5.0 MB、缩略图 26.1 MB/10k、全库耗时均为符号级或外推估算，需一次对照构建/真实链路确认。
- **语义边界**：取消不中断在途 HTTP，响应 ≤ 当前请求超时；续拉无断点续传；`.part` 孤儿仅在微秒窗口可能出现（启动清理未实现）；测试服务为只读桩，不能替代服务端强制只读。
- **未决配置**：正式 release 签名、Baseline Profile 生成、演示图裁剪、ABI 发布范围均未定，当前 release APK 不可对外分发。
- **核对记录**：本仓 `TECH_PLAN.md` §3 状态行仍写「arm64/API 29/16 KB 页待进行」，与旁路 `FFI_SPIKE.md` §6–§8 已落盘证据不一致（本报告以证据为准，未改 TECH_PLAN）；`M2_SIZE_BASELINE.md` 的「assets 50.5%」含 `baseline.prof/profm` 7,074 B，演示图本身为 2,819,032 B（50.4%），本报告已按原始拆解区分。
