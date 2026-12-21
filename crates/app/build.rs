//! 构建脚本：Windows 图标资源 + 开发版/正式版身份开关。
//!
//! 身份判定（与 `src/edition.rs` 的说明保持一致）：
//! - 构建时设置 `FULLFOLD_DEV_EDITION=1/0` 时以它为准；
//! - 未设置时，debug 档（`cargo run` / `cargo test`）按开发版处理；
//! - 正式发版脚本会在构建前显式设置 `FULLFOLD_DEV_EDITION=0`，保证 dist/release
//!   产物永远是正式版身份。
//!
//! 判定结果以 `cargo:rustc-env` 写回，`src/edition.rs` 通过 `option_env!` 读取；
//! 因此切换身份会触发本 crate 重新编译（`rerun-if-env-changed`）。

include!("src/feedback/endpoint_defaults.rs");

fn main() {
    println!("cargo:rerun-if-env-changed=FULLFOLD_DEV_EDITION");
    println!("cargo:rerun-if-env-changed=FULLFOLD_FEEDBACK_ENDPOINT");
    println!("cargo:rerun-if-env-changed=PROFILE");
    println!("cargo:rerun-if-changed=src/feedback/endpoint_defaults.rs");
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.dev.rc");
    println!("cargo:rustc-check-cfg=cfg(fullfold_dev_edition)");

    let dev = dev_edition();

    // 意见反馈 Worker 地址：非空 `FULLFOLD_FEEDBACK_ENDPOINT` 始终优先；未设/空白时，
    // 正式 release/dist（含 CI vars 为空）自动接通默认公开地址；测试/开发构建保持未配置。
    // 运行时仍由 `feedback::resolve_endpoint` 允许非空环境变量覆盖。
    let release_profile = std::env::var("PROFILE").is_ok_and(|profile| profile == "release");
    let feedback_endpoint = resolve_compiled_endpoint(
        std::env::var("FULLFOLD_FEEDBACK_ENDPOINT").ok().as_deref(),
        release_profile && !dev,
    );
    println!("cargo:rustc-env=FULLFOLD_FEEDBACK_ENDPOINT={feedback_endpoint}");
    println!(
        "cargo:rustc-env=FULLFOLD_DEV_EDITION={}",
        if dev { "1" } else { "0" }
    );
    if dev {
        // 开发版编译期开关：测试样例种子与 dev-samples 入口只存在于开发版构建。
        println!("cargo:rustc-cfg=fullfold_dev_edition");
    }

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // 开发版任务栏/资源管理器图标带 DEV 角标，和正式版一眼分开。
        let rc = if dev { "app.dev.rc" } else { "app.rc" };
        let _ = embed_resource::compile(rc, embed_resource::NONE);
    }
}

/// 与运行期覆盖相同的取值约定；无法识别的值退回编译档默认值。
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
