//! 开发版（Fullfold Dev）与正式版（Fullfold）的 app 侧身份适配层。
//!
//! 身份枚举、端口与目录隔离规则的唯一真相源在 `fullfold_core::config::edition`；
//! 本文件仅负责绑定 `crates/app/build.rs` 注入的编译期 `FULLFOLD_DEV_EDITION` 开关。

pub use fullfold_core::config::edition::{resolve, Edition, DEV_UPDATE_DISABLED, EDITION_ENV};

/// 构建时写入的身份（`crates/app/build.rs` 通过 `cargo:rustc-env` 注入）。
fn compiled_dev() -> bool {
    matches!(option_env!("FULLFOLD_DEV_EDITION"), Some("1"))
}

/// 本次进程的身份。
pub fn current() -> Edition {
    resolve(
        std::env::var(EDITION_ENV).ok().as_deref(),
        compiled_dev(),
    )
}

/// 本地桥实际使用的端口段：`FULLFOLD_BRIDGE_PORTS=起点-终点` 优先，否则按身份默认。
#[cfg(not(target_family = "wasm"))]
pub fn bridge_port_range() -> (u16, u16) {
    fullfold_core::config::edition::bridge_port_range_for(current())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_script_bakes_a_definite_edition_switch() {
        assert!(matches!(
            option_env!("FULLFOLD_DEV_EDITION"),
            Some("0") | Some("1")
        ));
    }

    #[test]
    fn bridge_ports_match_core_and_bridge_constants() {
        assert_eq!(
            Edition::Release.bridge_port_range(),
            (fullfold_bridge::PORT_RANGE_START, fullfold_bridge::PORT_RANGE_END)
        );
        assert_eq!(
            Edition::Dev.bridge_port_range(),
            (fullfold_bridge::DEV_PORT_RANGE_START, fullfold_bridge::DEV_PORT_RANGE_END)
        );
    }
}
