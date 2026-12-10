//! 开发版（Fullfold Dev）与正式版（Fullfold）的身份判定。
//!
//! 开发版满足任一条件即成立：
//! 1. 构建时 `FULLFOLD_DEV_EDITION=1`（`scripts/build_app.sh` 显式设置）；
//! 2. 没有显式构建开关时，debug 档构建（`cargo run` / `cargo test`）按开发版处理。
//!
//! 正式发版脚本（`scripts/package_release.sh`、`scripts/package_windows.ps1`）在构建前
//! 显式设置 `FULLFOLD_DEV_EDITION=0`，因此 dist/release 产物永远是正式版身份。
//!
//! 运行期同名环境变量只能把**开发版构建**切回正式版身份（`0/false/release`），方便在
//! 同一个二进制里核对正式版界面；正式版构建的身份不能被环境变量翻转。它决定窗口/系统
//! 身份、本地桥端口、自动更新，以及配置、日志与本地数据的目录名。
//!
//! **数据隔离：开发版使用独立的 `fullfold-dev` 目录，正式版保持 `fullfold` 不变。**
//! 开发版首次启动读不到正式版的 `last`/`recent`，因此不会自动打开正式版的真实图库；
//! `FULLFOLD_DEMO_LIB`、`FULLFOLD_LOG_DIR` 等显式环境变量仍然优先。正式版的目录与
//! 老用户升级路径完全不变。

use fullfold_bridge::{
    DEV_PORT_RANGE_END, DEV_PORT_RANGE_START, PORT_RANGE_END, PORT_RANGE_START,
};

/// 构建期 / 运行期身份开关的环境变量名。
pub const EDITION_ENV: &str = "FULLFOLD_DEV_EDITION";
/// 本地桥端口段的运行期覆盖（`47810-47819`）；扩展固定探测两个默认段，通常不需要设置。
pub const BRIDGE_PORTS_ENV: &str = "FULLFOLD_BRIDGE_PORTS";
/// 开发版点击「检查更新」时的说明文案（设置页与顶部提示共用）。
pub const DEV_UPDATE_DISABLED: &str = "开发版不检查更新（避免正式版安装包覆盖本机开发版）";
/// 端口段覆盖允许的最大跨度：防止误配成 `1-65535` 让启动探测变得很慢。
const MAX_PORT_SPAN: u16 = 99;
/// 本地桥端口下界：桌面应用不该去抢系统保留端口。
const MIN_PORT: u16 = 1024;

/// 一次构建 / 一次运行使用的身份。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edition {
    /// 正式版：`Fullfold`，发布给用户。
    Release,
    /// 开发版：`Fullfold Dev`，仅本机开发调试。
    Dev,
}

impl Edition {
    /// 是否开发版。
    pub const fn is_dev(self) -> bool {
        matches!(self, Edition::Dev)
    }

    /// 面向用户的应用名（macOS 菜单、Windows 通知、日志）。
    pub const fn app_name(self) -> &'static str {
        match self {
            Edition::Release => "Fullfold",
            Edition::Dev => "Fullfold Dev",
        }
    }

    /// 原生窗口标题：开发版必须一眼看到 `[DEV]`。
    pub const fn window_title(self) -> &'static str {
        match self {
            Edition::Release => "Fullfold",
            Edition::Dev => "Fullfold Dev [DEV]",
        }
    }

    /// 系统身份：macOS Bundle ID；开发版在 Windows 也用它作为显式 AppUserModelID。
    ///
    /// 两个身份不同，系统才会把开发版当成另一个应用：不会激活/复用已安装的正式版，
    /// 通知与任务栏分组也各归各的。
    pub const fn bundle_id(self) -> &'static str {
        match self {
            Edition::Release => "com.lzjin.fullfold",
            Edition::Dev => "com.lzjin.fullfold.dev",
        }
    }

    /// 是否向系统设置显式 AppUserModelID（Windows `SetCurrentProcessExplicitAppUserModelID`）。
    ///
    /// **只有开发版设置。** 正式版保持系统按 exe 路径推导的隐式身份，与安装器
    /// （`packaging/windows/fullfold.iss`）未写 `System.AppUserModel.ID` 的快捷方式一致，
    /// 避免已固定任务栏的用户出现重复图标；本应用也没有用系统通知，设置显式 AUMID 无收益。
    pub const fn sets_explicit_aumid(self) -> bool {
        self.is_dev()
    }

    /// 配置、日志与本地数据（含 WebView 缓存）的目录名。
    ///
    /// 正式版沿用历史路径 `fullfold`，老用户升级不受影响；开发版用同级的
    /// `fullfold-dev`，绝不读写正式版的设置、日志与真实图库记录。
    pub const fn app_dir(self) -> &'static str {
        match self {
            Edition::Release => "fullfold",
            Edition::Dev => "fullfold-dev",
        }
    }

    /// 日志里的短标签。
    pub const fn tag(self) -> &'static str {
        match self {
            Edition::Release => "release",
            Edition::Dev => "dev",
        }
    }

    /// 是否允许应用内自动更新。
    ///
    /// 开发版永远关闭：正式版安装包会覆盖本机开发版，开发版也不该提示「有新版本」。
    pub const fn auto_update_enabled(self, user_pref: bool) -> bool {
        matches!(self, Edition::Release) && user_pref
    }

    /// 该身份默认使用的本地桥端口段（闭区间）。
    pub const fn bridge_port_range(self) -> (u16, u16) {
        match self {
            Edition::Release => (PORT_RANGE_START, PORT_RANGE_END),
            Edition::Dev => (DEV_PORT_RANGE_START, DEV_PORT_RANGE_END),
        }
    }
}

/// 构建时写入的身份（`build.rs` 通过 `cargo:rustc-env` 注入）。
fn compiled_dev() -> bool {
    matches!(option_env!("FULLFOLD_DEV_EDITION"), Some("1"))
}

/// 合并运行期覆盖与构建期默认值。
///
/// 正式版构建恒为 [`Edition::Release`]：发出去的包不会因为用户环境里的一个变量就变成
/// 「开发版」并改端口、关更新。开发版构建可用 `FULLFOLD_DEV_EDITION=0` 临时切回正式版
/// 身份做对照验证；无法识别的值按开发版处理。
pub fn resolve(runtime_override: Option<&str>, compiled_dev: bool) -> Edition {
    if !compiled_dev {
        return Edition::Release;
    }
    match runtime_override.map(str::trim).and_then(parse_switch) {
        Some(false) => Edition::Release,
        _ => Edition::Dev,
    }
}

fn parse_switch(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" | "dev" => Some(true),
        "0" | "false" | "no" | "off" | "release" => Some(false),
        _ => None,
    }
}

/// 本次进程的身份。
pub fn current() -> Edition {
    resolve(
        std::env::var(EDITION_ENV).ok().as_deref(),
        compiled_dev(),
    )
}

/// 本地桥实际使用的端口段：`FULLFOLD_BRIDGE_PORTS=起点-终点` 优先，否则按身份默认。
pub fn bridge_port_range() -> (u16, u16) {
    std::env::var(BRIDGE_PORTS_ENV)
        .ok()
        .and_then(|raw| parse_port_range(&raw))
        .unwrap_or_else(|| current().bridge_port_range())
}

/// 解析 `起点-终点`（含两端）；非法或过宽的范围返回 `None`，调用方回退默认段。
pub fn parse_port_range(raw: &str) -> Option<(u16, u16)> {
    let (start, end) = raw.trim().split_once('-')?;
    let start: u16 = start.trim().parse().ok()?;
    let end: u16 = end.trim().parse().ok()?;
    (start >= MIN_PORT && start <= end && end - start <= MAX_PORT_SPAN).then_some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_keeps_the_official_identity() {
        let release = Edition::Release;
        assert!(!release.is_dev());
        assert_eq!(release.app_name(), "Fullfold");
        assert_eq!(release.window_title(), "Fullfold");
        assert_eq!(release.bundle_id(), "com.lzjin.fullfold");
        assert_eq!(release.bridge_port_range(), (47800, 47809));
        assert_eq!(release.tag(), "release");
    }

    #[test]
    fn dev_is_visibly_distinct_from_release() {
        let dev = Edition::Dev;
        assert!(dev.is_dev());
        assert_eq!(dev.app_name(), "Fullfold Dev");
        assert!(
            dev.window_title().contains("[DEV]"),
            "开发版窗口标题必须带 [DEV]：{}",
            dev.window_title()
        );
        assert_ne!(dev.app_name(), Edition::Release.app_name());
        assert_ne!(dev.window_title(), Edition::Release.window_title());
        // macOS 用 Bundle ID 区分两个应用：开发版不激活、不复用正式版。
        assert_eq!(dev.bundle_id(), "com.lzjin.fullfold.dev");
        assert_ne!(dev.bundle_id(), Edition::Release.bundle_id());
        assert_eq!(dev.tag(), "dev");
    }

    #[test]
    fn dev_and_release_use_isolated_data_dirs() {
        // 正式版目录是历史路径，必须原样保留；开发版用独立的兄弟目录。
        assert_eq!(Edition::Release.app_dir(), "fullfold");
        assert_eq!(Edition::Dev.app_dir(), "fullfold-dev");
        // 不能用 `fullfold/dev` 这类嵌套目录：开发版数据不能落在正式版目录里面。
        assert!(
            !std::path::Path::new(Edition::Dev.app_dir())
                .starts_with(Edition::Release.app_dir()),
            "开发版目录必须是正式版目录的兄弟，而不是子目录"
        );
    }

    #[test]
    fn only_dev_sets_an_explicit_windows_app_id() {
        // 正式版必须保持系统按 exe 路径推导的隐式身份：安装器快捷方式没写 AppUserModelID，
        // 显式 AUMID 会让已固定任务栏的用户出现重复图标；开发版才需要独立身份。
        assert!(Edition::Dev.sets_explicit_aumid());
        assert!(!Edition::Release.sets_explicit_aumid());
    }

    #[test]
    fn auto_update_only_runs_for_release_and_user_preference() {
        assert!(Edition::Release.auto_update_enabled(true));
        assert!(!Edition::Release.auto_update_enabled(false));
        // 开发版无论用户偏好如何都不自动更新，避免下载正式包覆盖本机。
        assert!(!Edition::Dev.auto_update_enabled(true));
        assert!(!Edition::Dev.auto_update_enabled(false));
    }

    #[test]
    fn bridge_port_ranges_never_overlap() {
        let release = Edition::Release.bridge_port_range();
        let dev = Edition::Dev.bridge_port_range();
        assert_eq!(release, (47800, 47809));
        assert_eq!(dev, (47810, 47819));
        assert!(
            release.1 < dev.0,
            "正式版端口段必须整体位于开发版之前"
        );
    }

    #[test]
    fn build_script_bakes_a_definite_edition_switch() {
        // build.rs 必须显式写入 0/1：缺失时 debug 构建会悄悄退回正式版身份。
        assert!(matches!(
            option_env!("FULLFOLD_DEV_EDITION"),
            Some("0") | Some("1")
        ));
    }

    #[test]
    fn runtime_override_can_only_downgrade_dev_builds() {
        // 开发版构建：默认开发版，可用 0/false/release 切回正式版身份做对照验证。
        assert_eq!(resolve(None, true), Edition::Dev);
        assert_eq!(resolve(Some("1"), true), Edition::Dev);
        assert_eq!(resolve(Some("dev"), true), Edition::Dev);
        assert_eq!(resolve(Some("0"), true), Edition::Release);
        assert_eq!(resolve(Some("release"), true), Edition::Release);
        assert_eq!(resolve(Some(" TRUE "), true), Edition::Dev);
        assert_eq!(resolve(Some("maybe"), true), Edition::Dev);
        assert_eq!(resolve(Some(""), true), Edition::Dev);
        // 正式版构建：任何环境变量都不能把它翻成开发版（发出去的包身份固定）。
        assert_eq!(resolve(None, false), Edition::Release);
        assert_eq!(resolve(Some("1"), false), Edition::Release);
        assert_eq!(resolve(Some("dev"), false), Edition::Release);
        assert_eq!(resolve(Some("true"), false), Edition::Release);
    }

    #[test]
    fn port_range_override_parser_accepts_only_sane_ranges() {
        assert_eq!(parse_port_range("47810-47819"), Some((47810, 47819)));
        assert_eq!(parse_port_range(" 48000 - 48009 "), Some((48000, 48009)));
        assert_eq!(parse_port_range("47810-47810"), Some((47810, 47810)));
        // 反向、特权端口、过宽或格式错误一律拒绝。
        assert_eq!(parse_port_range("47819-47810"), None);
        assert_eq!(parse_port_range("80-89"), None);
        assert_eq!(parse_port_range("1024-65535"), None);
        assert_eq!(parse_port_range("47810"), None);
        assert_eq!(parse_port_range("47810-"), None);
        assert_eq!(parse_port_range("abc-def"), None);
    }
}
