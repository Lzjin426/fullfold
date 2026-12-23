//! 内嵌的自部署 Worker 源文件、协议定义与 D1 迁移 SQL。
//!
//! 源文件通过 `include_bytes!` 与仓库内 `services/cloud-sync-worker/` 逐字节一致，
//! 上传时按 Cloudflare Workers multipart 模块格式原样送出；新增源文件时本表与
//! 一致性回归测试会同时拦截遗漏。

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

/// 内嵌的 D1 初始化迁移 SQL（与 `migrations/0001_init.sql` 一致）。
pub(crate) const D1_MIGRATION_SQL: &str =
    include_str!("../../../../../services/cloud-sync-worker/migrations/0001_init.sql");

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
