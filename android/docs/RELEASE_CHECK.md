# Android Release 构建校验（RELEASE_CHECK）

`scripts/android_release_check.py` 对 `android/` 现有构建配置产出的 release APK 做只读自检：不修改签名、包名、版本或 ABI，不联网、不执行上传；仅依赖 Python 3 标准库，Windows / Linux / macOS 通用。

## 前置环境

- Android SDK：设置 `ANDROID_HOME`（或传 `--android-home`）；脚本自动选用 `build-tools/` 下版本号最高的可用 `aapt2`、`zipalign`、`lib/apksigner.jar`。
- JDK：设置 `JAVA_HOME`（或传 `--java-home`）；未设置时回退 PATH 中的 `java`。
- Gradle：使用仓库内 `android/gradlew`（Windows 为 `gradlew.bat`），不改 wrapper 版本。

## 当前阶段：演练（不动签名配置）

当前 release 复用 debug 签名（`android/app/build.gradle.kts` 未改），只能用于体积/安装/启动演练，**不得对外分发**。

```bash
# 在仓库根目录执行；环境变量按实际 SDK/JDK 目录设置，证据路径放仓库外
export ANDROID_HOME="<Android SDK 目录>"
export JAVA_HOME="<JDK 目录>"
python scripts/android_release_check.py --build --allow-debug-sign \
  --json-out <证据目录>/android_release_check_dryrun.json
```

- 省略 `--build` 只校验已有 APK；默认路径为 `android/app/build/outputs/apk/release/app-release.apk`。
- `--allow-debug-sign` 仅把 debug 证书降级为 WARN「仅演练，不得对外分发」，状态仍为 `dry-run`、退出码 0；不加此参数时 debug 证书直接 FAIL。
- 正式签名由发布负责人另行配置，本脚本不会修改 `signingConfig`。

## 正式发版前（配置正式签名后启用）

1. 由发布负责人配置正式 keystore（keystore 与口令不入库、不写入脚本或文档），确认 `signingConfig` 指向正式签名。
2. 按决策确定 ABI 范围：单 ABI 用 `--expect-abi arm64-v8a`；双 ABI 用 `--expect-abi arm64-v8a,x86_64`（精确匹配实际打包集合）。
3. 用正式签名产物记录证书指纹（输出中的 `证书 SHA-256`），作为 `--expect-cert-sha256` 固定进发版命令。
4. 执行全量断言（不传 `--allow-debug-sign`）：

```bash
python scripts/android_release_check.py \
  --expect-version <versionName> --expect-code <versionCode> --expect-min-sdk <minSdk> \
  --expect-abi <arm64-v8a 或 arm64-v8a,x86_64> \
  --expect-cert-sha256 <正式证书 64 位 SHA-256> \
  --json-out <证据目录>/android_release_check_release.json
```

5. 官网 / `update.json` 上传：**待确认**（上传渠道、目标地址与发版清单尚未批准）。本脚本不联网、不写固定 URL、不执行上传；批准后再补步骤。

## 输出解读

- 状态：`release-ready` 要求无 FAIL 且无未完成项——非 debug 证书验签通过、`--expect-cert-sha256` 匹配、`--expect-version/--expect-code/--expect-min-sdk/--expect-abi` 全部提供并匹配、16 KB 对齐通过、`lib/arm64-v8a/libfullfold_android_ffi.so` 存在。其余情况为 `dry-run`，「未完成项」列出缺失项（正式签名未配置、缺少期望断言、缺少 zipalign 等）。
- 检查项状态：`PASS / WARN / FAIL / SKIP`。任一 `FAIL` 退出码为 1；`WARN` 不单独导致失败，但会阻止判为 `release-ready` 或提示风险（debug 证书、ABI 与 badging 不一致、多签名者等）。
- 16 KB 对齐：执行 `zipalign -c -P 16 -v 4 <apk>`；未找到 `zipalign` 时明确 WARN「16 KB 对齐未验证」，不会静默通过，也不能判为 `release-ready`。
- 验签：通过 `JAVA_HOME` 的 `java -jar apksigner.jar verify --verbose --print-certs <apk>` 执行，输出证书 DN 与 SHA-256；debug 证书按 `CN=Android Debug` 识别。
- `--json-out`：记录 APK 大小/SHA-256、badging 字段（package/versionCode/versionName/minSdk/targetSdk/native-code）、zip 内 `.so` 清单、ABI、对齐、签名者/证书、断言结果、检查项与未完成项。
- 常见失败处理：
  - `gradle_build`：构建失败，查看 stderr 尾部；先核对 `ANDROID_HOME` / `JAVA_HOME`。
  - `badging` / `signing_verify`：SDK、build-tools 或 Java 路径不可用；修正环境后重跑。
  - `zipalign_16kb`：APK 未满足 16 KB 页对齐；检查原生库打包与 `useLegacyPackaging = false`，不要用 `--allow-debug-sign` 绕过。
  - `expect_*`：断言与产物不符；核对构建配置或期望值，禁止改配置迁就错误期望。
