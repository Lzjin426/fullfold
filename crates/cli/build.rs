//! 构建脚本：注入开发版身份开关，供 `--version` 追加 `-dev+g<短 sha>`。
//!
//! 判定规则与 `crates/app/build.rs` 完全一致（显式 `FULLFOLD_DEV_EDITION`，
//! 未设置时 debug 档按开发版处理）；正式发版脚本显式设 0，随包 CLI 与正式版
//! 显示一致。git 短 sha 与脏标记来自 `fullfold-core` 的构建脚本。

fn main() {
    println!("cargo:rerun-if-env-changed=FULLFOLD_DEV_EDITION");
    let dev = dev_edition();
    println!(
        "cargo:rustc-env=FULLFOLD_DEV_EDITION={}",
        if dev { "1" } else { "0" }
    );
}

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
