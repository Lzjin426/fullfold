//! 内嵌的自部署 Worker 源文件、协议定义与 D1 迁移 SQL。
//!
//! 源文件通过 `include_str!` 与仓库内 `services/cloud-sync-worker/` 逐字节一致，
//! 一致性回归校验以 [`WORKER_MODULES`] 为准；实际上传时由 [`upload_worker_modules`]
//! 打包：Cloudflare raw module 上传不接受 `application/json`，因此跳过独立的
//! `shared/protocol.json` 模块，并把其 JSON 字面量内联进 `src/constants.js`。
//! 新增源文件时本表与一致性回归测试会同时拦截遗漏。

use super::{DeployError, DeployErrorKind};

/// 上传给 Cloudflare Workers 的模块清单项。
pub(crate) struct WorkerModule {
    /// 模块路径名（与 `wrangler.toml` 的 `main` 及相对 ESM 导入一致）。
    pub name: &'static str,
    /// multipart part 的 `Content-Type`。
    pub content_type: &'static str,
    /// 模块原始字节。
    pub bytes: &'static [u8],
}

/// Worker 入口模块名（对应 `wrangler.toml` 的 `main`）。
pub(crate) const WORKER_MAIN_MODULE: &str = "src/index.js";

/// 全部内嵌 Worker 模块（`src/*.js` 与 `shared/protocol.json`）。
pub(crate) static WORKER_MODULES: &[WorkerModule] = &[
    WorkerModule {
        name: "src/account.js",
        content_type: "application/javascript+module",
        bytes: include_str!("../../../../../services/cloud-sync-worker/src/account.js").as_bytes(),
    },
    WorkerModule {
        name: "src/auth.js",
        content_type: "application/javascript+module",
        bytes: include_str!("../../../../../services/cloud-sync-worker/src/auth.js").as_bytes(),
    },
    WorkerModule {
        name: "src/blobs.js",
        content_type: "application/javascript+module",
        bytes: include_str!("../../../../../services/cloud-sync-worker/src/blobs.js").as_bytes(),
    },
    WorkerModule {
        name: "src/catalog.js",
        content_type: "application/javascript+module",
        bytes: include_str!("../../../../../services/cloud-sync-worker/src/catalog.js").as_bytes(),
    },
    WorkerModule {
        name: "src/constants.js",
        content_type: "application/javascript+module",
        bytes: include_str!("../../../../../services/cloud-sync-worker/src/constants.js").as_bytes(),
    },
    WorkerModule {
        name: "src/do_helpers.js",
        content_type: "application/javascript+module",
        bytes: include_str!("../../../../../services/cloud-sync-worker/src/do_helpers.js").as_bytes(),
    },
    WorkerModule {
        name: "src/errors.js",
        content_type: "application/javascript+module",
        bytes: include_str!("../../../../../services/cloud-sync-worker/src/errors.js").as_bytes(),
    },
    WorkerModule {
        name: "src/head.js",
        content_type: "application/javascript+module",
        bytes: include_str!("../../../../../services/cloud-sync-worker/src/head.js").as_bytes(),
    },
    WorkerModule {
        name: "src/index.js",
        content_type: "application/javascript+module",
        bytes: include_str!("../../../../../services/cloud-sync-worker/src/index.js").as_bytes(),
    },
    WorkerModule {
        name: "src/mobile.js",
        content_type: "application/javascript+module",
        bytes: include_str!("../../../../../services/cloud-sync-worker/src/mobile.js").as_bytes(),
    },
    WorkerModule {
        name: "src/objects.js",
        content_type: "application/javascript+module",
        bytes: include_str!("../../../../../services/cloud-sync-worker/src/objects.js").as_bytes(),
    },
    WorkerModule {
        name: "shared/protocol.json",
        content_type: "application/json",
        bytes: include_str!("../../../../../services/cloud-sync-worker/shared/protocol.json").as_bytes(),
    },
];

/// 实际上传给 Cloudflare Workers 的模块项（字节可能由上传打包变换生成）。
pub(crate) struct UploadWorkerModule {
    /// 模块路径名（同时作为 multipart part 的 `name` 与 `filename`）。
    pub name: &'static str,
    /// multipart part 的 `Content-Type`。
    pub content_type: &'static str,
    /// 实际上传的模块字节。
    pub bytes: Vec<u8>,
}

/// 协议 JSON 模块名：Cloudflare raw module 上传拒绝 `application/json`，只内联不单传。
pub(crate) const PROTOCOL_MODULE_NAME: &str = "shared/protocol.json";

/// `src/constants.js` 中加载协议 JSON 的唯一导入行（上传前替换为内联字面量）。
pub(crate) const PROTOCOL_IMPORT_LINE: &str =
    "import protocol from \"../shared/protocol.json\" with { type: \"json\" };";

/// 内嵌的 D1 初始化迁移 SQL（与 `migrations/0001_init.sql` 一致）。
pub(crate) const D1_MIGRATION_SQL: &str =
    include_str!("../../../../../services/cloud-sync-worker/migrations/0001_init.sql");

fn pack_error(detail: impl Into<String>) -> DeployError {
    let detail = detail.into();
    DeployError::new(DeployErrorKind::Protocol(detail.clone()), detail)
}

/// 把 `src/constants.js` 的 JSON 导入行替换为内联的 `const protocol = <字面量>;`。
///
/// 缺失导入行或协议 JSON 非法时返回明确 [`DeployError`]，绝不生成坏包上传。
fn inline_protocol_into_constants(
    constants: &str,
    protocol_bytes: &[u8],
) -> Result<String, DeployError> {
    if !constants.contains(PROTOCOL_IMPORT_LINE) {
        return Err(pack_error(
            "Worker 源码 src/constants.js 缺少 protocol.json 导入行，无法打包上传。",
        ));
    }
    let protocol: serde_json::Value = serde_json::from_slice(protocol_bytes)
        .map_err(|_| pack_error("内嵌的 Worker 协议 JSON 解析失败，无法打包上传。"))?;
    let mut literal = serde_json::to_string(&protocol)
        .map_err(|_| pack_error("内嵌的 Worker 协议 JSON 序列化失败，无法打包上传。"))?;
    // JS 字面量中 U+2028/U+2029 虽为合法 JSON，但按旧版 ECMAScript 会被视为行终止符，统一转义。
    literal = literal
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    Ok(constants.replace(PROTOCOL_IMPORT_LINE, &format!("const protocol = {literal};")))
}

/// 生成实际用于 multipart 上传的模块表：跳过独立的 `shared/protocol.json`，
/// 并把其 JSON 字面量内联进 `src/constants.js`；其余模块原样上传。
pub(crate) fn upload_worker_modules() -> Result<Vec<UploadWorkerModule>, DeployError> {
    let protocol = WORKER_MODULES
        .iter()
        .find(|module| module.name == PROTOCOL_MODULE_NAME)
        .ok_or_else(|| pack_error("内嵌的 Worker 协议模块 shared/protocol.json 缺失。"))?;
    let mut modules = Vec::with_capacity(WORKER_MODULES.len() - 1);
    for module in WORKER_MODULES {
        if module.name == PROTOCOL_MODULE_NAME {
            continue;
        }
        let bytes = if module.name == "src/constants.js" {
            let source = std::str::from_utf8(module.bytes)
                .map_err(|_| pack_error("Worker 源码 src/constants.js 不是合法 UTF-8。"))?;
            inline_protocol_into_constants(source, protocol.bytes)?.into_bytes()
        } else {
            module.bytes.to_vec()
        };
        modules.push(UploadWorkerModule {
            name: module.name,
            content_type: module.content_type,
            bytes,
        });
    }
    Ok(modules)
}

/// 把迁移 SQL 去掉注释并按语句拆分（忽略单引号字符串内的分号），跳过空白语句。
pub(crate) fn migration_statements(sql: &str) -> Vec<String> {
    let mut cleaned = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    let mut in_single = false;
    while let Some(ch) = chars.next() {
        if in_single {
            cleaned.push(ch);
            if ch == '\'' {
                if chars.peek() == Some(&'\'') {
                    cleaned.push(chars.next().unwrap_or('\''));
                } else {
                    in_single = false;
                }
            }
            continue;
        }
        match ch {
            '\'' => {
                in_single = true;
                cleaned.push(ch);
            }
            '-' if chars.peek() == Some(&'-') => {
                chars.next();
                for next in chars.by_ref() {
                    if next == '\n' {
                        cleaned.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                while let Some(next) = chars.next() {
                    if next == '*' && chars.peek() == Some(&'/') {
                        chars.next();
                        break;
                    }
                }
                cleaned.push(' ');
            }
            _ => cleaned.push(ch),
        }
    }
    cleaned
        .split(';')
        .map(str::trim)
        .filter(|statement| !statement.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn protocol_module() -> &'static WorkerModule {
        WORKER_MODULES
            .iter()
            .find(|module| module.name == PROTOCOL_MODULE_NAME)
            .expect("内嵌协议模块应存在")
    }

    #[test]
    fn upload_modules_inline_protocol_and_drop_json_module() {
        let modules = upload_worker_modules().expect("应生成上传模块表");
        assert_eq!(modules.len(), WORKER_MODULES.len() - 1);
        assert!(modules.iter().all(|module| module.name != PROTOCOL_MODULE_NAME));
        let constants = modules
            .iter()
            .find(|module| module.name == "src/constants.js")
            .expect("缺少 constants 模块");
        let text = std::str::from_utf8(&constants.bytes).expect("constants 应为 UTF-8");
        assert!(text.contains("const protocol = "));
        assert!(!text.contains(PROTOCOL_IMPORT_LINE));
        assert!(!text.contains("with { type: \"json\" }"));
        let start = text.find("const protocol = ").unwrap() + "const protocol = ".len();
        let end = text[start..].find(";\n").expect("内联字面量应以分号结尾") + start;
        let inline: serde_json::Value = serde_json::from_str(&text[start..end]).unwrap();
        let protocol: serde_json::Value = serde_json::from_slice(protocol_module().bytes).unwrap();
        assert_eq!(inline, protocol);
        for module in WORKER_MODULES {
            if matches!(module.name, PROTOCOL_MODULE_NAME | "src/constants.js") {
                continue;
            }
            let uploaded = modules
                .iter()
                .find(|item| item.name == module.name)
                .expect("缺少模块");
            assert_eq!(uploaded.bytes, module.bytes);
            assert_eq!(uploaded.content_type, module.content_type);
        }
    }

    #[test]
    fn inline_protocol_missing_import_line_errors() {
        let error = inline_protocol_into_constants("export const X = 1;\n", protocol_module().bytes)
            .expect_err("缺少导入行必须报错");
        assert!(matches!(error.kind, DeployErrorKind::Protocol(_)));
        assert!(!error.retryable());
        assert!(error.detail.contains("导入行"));
    }

    #[test]
    fn inline_protocol_escapes_line_separators() {
        let protocol = format!("{{\"k\":\"a{}b{}c\"}}", '\u{2028}', '\u{2029}');
        let output = inline_protocol_into_constants(PROTOCOL_IMPORT_LINE, protocol.as_bytes())
            .expect("应可内联");
        assert!(output.contains("\\u2028"));
        assert!(output.contains("\\u2029"));
        let literal = output
            .strip_prefix("const protocol = ")
            .expect("应生成内联声明")
            .strip_suffix(';')
            .expect("内联声明应以分号结尾");
        let value: serde_json::Value = serde_json::from_str(literal).unwrap();
        assert_eq!(value.get("k").and_then(serde_json::Value::as_str), Some("a\u{2028}b\u{2029}c"));
    }
}
