//! 构建脚本：为开发版展示版本串采集 git 短 sha 与工作区脏标记。
//!
//! 只在开发版构建（显式 `FULLFOLD_DEV_EDITION=1`，或未显式设置时的 debug 档）
//! 里调用 git；正式版构建注入空值，产物与仓库状态无关、可复现。
//!
//! 脏标记是「构建时刻」的快照。脚本监听全部 git 跟踪文件、常见源码目录与
//! git 的 HEAD/index，工作区再发生变化时构建脚本会重跑并刷新标记。

use std::path::{Path, PathBuf};
use std::process::Command;

/// 目录递归监听：兜住「新增未跟踪文件」这类没有既有路径可监听的变化。
const WATCH_DIRS: &[&str] = &[
    "crates",
    "scripts",
    "docs",
    "assets",
    "packaging",
    "skills",
    "tools",
    "extension/src",
    "extension/test",
    ".github",
];

fn main() {
    println!("cargo:rerun-if-env-changed=FULLFOLD_DEV_EDITION");
    println!("cargo:rerun-if-env-changed=FULLFOLD_WINDOWS_TRIAL");
    println!("cargo:rustc-check-cfg=cfg(fullfold_dev_edition)");
    println!("cargo:rustc-check-cfg=cfg(fullfold_windows_trial)");
    let root = repo_root();
    if !dev_edition() {
        // 正式版：不碰 git、不监听工作区，注入确定值，产物可复现。
        print_stamp("", false);
        return;
    }
    // 开发版构建：编译期开关，测试样例种子等能力只在开发版二进制里存在。
    println!("cargo:rustc-cfg=fullfold_dev_edition");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows")
        && std::env::var("FULLFOLD_WINDOWS_TRIAL").is_ok_and(|value| value == "1")
    {
        println!("cargo:rustc-cfg=fullfold_windows_trial");
    }
    watch_worktree(&root);
    match git_stamp(&root) {
        Some((sha, dirty)) => print_stamp(&sha, dirty),
        None => {
            println!(
                "cargo:warning=开发版构建拿不到 git 提交信息，版本串将只显示 -dev 后缀"
            );
            print_stamp("", false);
        }
    }
}

fn print_stamp(sha: &str, dirty: bool) {
    println!("cargo:rustc-env=FULLFOLD_BUILD_SHA={sha}");
    println!(
        "cargo:rustc-env=FULLFOLD_BUILD_DIRTY={}",
        if dirty { "1" } else { "0" }
    );
}

/// 仓库根目录：`crates/core` 往上两级。
fn repo_root() -> PathBuf {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    Path::new(&manifest)
        .parent()
        .and_then(Path::parent)
        .expect("crates/core 应有仓库根目录")
        .to_path_buf()
}

/// 与 `crates/app/build.rs` 相同的开发版判定，避免两个 crate 的身份漂移。
fn dev_edition() -> bool {
    match std::env::var("FULLFOLD_DEV_EDITION")
        .ok()
        .as_deref()
        .map(str::trim)
    {
        Some(value) if is_truthy(value) => true,
        Some(value) if is_falsey(value) => false,
        _ => std::env::var("PROFILE").is_ok_and(|profile| profile == "debug"),
    }
}

fn is_truthy(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on" | "dev"
    )
}

fn is_falsey(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "0" | "false" | "no" | "off" | "release"
    )
}

/// 监听工作区：任何跟踪文件、常见目录与 git 元数据变化都会让本脚本重跑。
fn watch_worktree(root: &Path) {
    if let Some(files) = git(root, &["ls-files", "-z"]) {
        for raw in files.split('\0').filter(|path| !path.is_empty()) {
            println!("cargo:rerun-if-changed={}", root.join(raw).display());
        }
    }
    for dir in WATCH_DIRS {
        let path = root.join(dir);
        if path.exists() {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
    // checkout / commit / add 改变 HEAD 与 index，但不一定改到被监听的文件内容。
    for name in ["HEAD", "index"] {
        if let Some(out) = git(root, &["rev-parse", "--git-path", name]) {
            let raw = PathBuf::from(out.trim());
            let path = if raw.is_absolute() { raw } else { root.join(raw) };
            if path.exists() {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
}

/// 采集 (短 sha, 工作区是否脏)。不在 git 仓库或 git 不可用时返回 None。
fn git_stamp(root: &Path) -> Option<(String, bool)> {
    let sha = git(root, &["rev-parse", "--short", "HEAD"])?.trim().to_string();
    if sha.is_empty() {
        return None;
    }
    let dirty = match git(root, &["status", "--porcelain", "--untracked-files=normal"]) {
        Some(status) => !status.trim().is_empty(),
        // 拿不到状态时保守标脏，避免把「不确定」当成干净。
        None => true,
    };
    Some((sha, dirty))
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}
