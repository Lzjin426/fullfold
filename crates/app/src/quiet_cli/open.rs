//! `quiet open` 的寻址与兜底策略。
//!
//! Quiet 的 DOC 参数接受「顶层文件夹下的相对路径」，`.xml` / `.md` 扩展名可省略
//! （`quiet path` 说明里明确「every command takes either back as DOC」）。这里把
//! 仓库扫描得到的文档相对路径统一成同一口径，并在本机没有 CLI / 文件已失联时
//! 退回系统文件管理器定位，绝不静默无反应。

use std::path::PathBuf;
#[cfg(not(target_family = "wasm"))]
use std::path::Path;

/// 未检测到 Quiet 命令行工具时的温和提示（同时已在文件夹中定位）。
pub const QUIET_OPEN_NO_CLI: &str = "未检测到 Quiet 命令行工具，已在文件夹中定位文档";
/// 文档文件已不在原处时的温和提示（已在文件夹中定位其所在目录）。
pub const QUIET_OPEN_MISSING_DOC: &str = "文档文件已不在原处，已在文件夹中定位";

/// 文档相对库根的路径 → `quiet open` 的目标参数。
///
/// - 统一正斜杠、去掉 `./` 与前导 `/`；
/// - 去掉 `.xml` / `.md` 扩展名（大小写不敏感）；
/// - 子目录与中文名原样保留，空格也不转义（参数通过 `--` 分隔传递）。
pub fn open_doc_target(doc_rel: &str) -> String {
    let mut target = doc_rel.trim().replace('\\', "/");
    while let Some(rest) = target.strip_prefix("./") {
        target = rest.to_string();
    }
    target = target.trim_start_matches('/').to_string();
    for ext in [".xml", ".md"] {
        if target.len() > ext.len() {
            let tail = &target[target.len() - ext.len()..];
            if tail.eq_ignore_ascii_case(ext) {
                target.truncate(target.len() - ext.len());
                break;
            }
        }
    }
    target
}

/// 打开文档的落点：直接唤起 Quiet，或温和兜底到文件管理器。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuietOpenPlan {
    /// 本机有可用 CLI 且文档仍在：走 `quiet open`。
    Open(PathBuf),
    /// 无法唤起 Quiet：提示文案 + 在系统文件管理器中定位。
    Reveal(&'static str),
}

/// 纯策略：没有 CLI 或文档文件失联时一律兜底定位，绝不静默失败。
pub fn quiet_open_plan(bin: Option<PathBuf>, doc_file_exists: bool) -> QuietOpenPlan {
    match bin {
        None => QuietOpenPlan::Reveal(crate::i18n::t(QUIET_OPEN_NO_CLI)),
        Some(_) if !doc_file_exists => QuietOpenPlan::Reveal(crate::i18n::t(QUIET_OPEN_MISSING_DOC)),
        Some(bin) => QuietOpenPlan::Open(bin),
    }
}

/// `quiet open` 的参数：可选 `--library <库根>`，再用 `--` 保护文档路径。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn open_doc_args(path: &str, library: Option<&Path>) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.push("open".to_string());
    args.push("--".to_string());
    args.push(path.to_string());
    args
}

/// 打开指定文档（`quiet open DOC`）：批量导出时最后一篇失败，用它回退打开上一篇成功的。
#[cfg(not(target_family = "wasm"))]
pub fn open_doc(bin: &Path, path: &str, library: Option<&Path>) -> Result<(), String> {
    let args = open_doc_args(path, library);
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    super::run_quiet(bin, &arg_refs, None).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_target_strips_extension_and_normalizes_subdirs() {
        assert_eq!(open_doc_target("子目录/周报 2026.xml"), "子目录/周报 2026");
        assert_eq!(open_doc_target("Notes/Deep Work.md"), "Notes/Deep Work");
        assert_eq!(open_doc_target(r"folder\中文 名.XML"), "folder/中文 名");
        assert_eq!(open_doc_target("./a/b.md"), "a/b");
        assert_eq!(open_doc_target("/根目录/doc.xml"), "根目录/doc");
        // 不是文档扩展名时原样保留（只归一斜杠）。
        assert_eq!(open_doc_target(r"board/看板.canvas"), "board/看板.canvas");
        assert_eq!(open_doc_target(".md"), ".md", "只有扩展名时不误删成空串");
    }

    #[test]
    fn open_plan_degrades_to_reveal_without_cli_or_missing_doc() {
        let bin = PathBuf::from("/usr/local/bin/quiet");
        assert_eq!(
            quiet_open_plan(Some(bin.clone()), true),
            QuietOpenPlan::Open(bin)
        );
        assert_eq!(
            quiet_open_plan(None, true),
            QuietOpenPlan::Reveal(QUIET_OPEN_NO_CLI)
        );
        assert_eq!(
            quiet_open_plan(Some(PathBuf::from("quiet")), false),
            QuietOpenPlan::Reveal(QUIET_OPEN_MISSING_DOC)
        );
        assert!(QUIET_OPEN_NO_CLI.contains("已在文件夹中定位"));
        assert!(QUIET_OPEN_MISSING_DOC.contains("已在文件夹中定位"));
    }

    #[test]
    #[cfg(not(target_family = "wasm"))]
    fn open_doc_args_keep_library_and_protect_chinese_path() {
        let args = open_doc_args("子目录/周报 2026", Some(Path::new("C:/Quiet/库")));
        assert_eq!(
            args,
            vec![
                "--library".to_string(),
                "C:/Quiet/库".to_string(),
                "open".to_string(),
                "--".to_string(),
                "子目录/周报 2026".to_string(),
            ]
        );
        let no_lib = open_doc_args("doc", None);
        assert_eq!(
            no_lib,
            vec!["open".to_string(), "--".to_string(), "doc".to_string()]
        );
    }
}
