//! 开发版（Fullfold Dev）与正式版（Fullfold）的身份判定与端口/目录隔离契约。

/// 构建期 / 运行期身份开关的环境变量名。
pub const EDITION_ENV: &str = "FULLFOLD_DEV_EDITION";
/// 本地桥端口段的运行期覆盖（`47810-47819`）；扩展固定探测两个默认段，通常不需要设置。
pub const BRIDGE_PORTS_ENV: &str = "FULLFOLD_BRIDGE_PORTS";
/// 开发版点击「检查更新」时的说明文案（设置页与顶部提示共用）。
pub const DEV_UPDATE_DISABLED: &str = "开发版不检查更新（避免正式版安装包覆盖本机开发版）";

/// 正式版本地桥默认端口段起点（与 `fullfold-bridge` / 扩展同源，由 `payload_limits.py` 校验）。
pub const RELEASE_PORT_RANGE_START: u16 = 47800;
/// 正式版本地桥默认端口段终点（闭区间）。
pub const RELEASE_PORT_RANGE_END: u16 = 47809;
/// 开发版本地桥默认端口段起点（与正式版严格错开）。
pub const DEV_PORT_RANGE_START: u16 = 47810;
/// 开发版本地桥默认端口段终点（闭区间）。
pub const DEV_PORT_RANGE_END: u16 = 47819;

/// 端口段覆盖允许的最大跨度：防止误配成 `1-65535` 让启动探测变得很慢。
const MAX_PORT_SPAN: u16 = 99;
/// 本地桥端口下界：桌面应用不该去抢系统保留端口。
const MIN_PORT: u16 = 1024;

/// 一次构建 / 一次运行使用的应用身份。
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
    pub const fn bundle_id(self) -> &'static str {
        match self {
            Edition::Release => "com.lzjin.fullfold",
            Edition::Dev => "com.lzjin.fullfold.dev",
        }
    }

    /// 是否向系统设置显式 AppUserModelID（仅开发版设置，避免正式版任务栏重复图标）。
    pub const fn sets_explicit_aumid(self) -> bool {
        self.is_dev()
    }

    /// 配置、日志与本地数据（含 WebView 缓存、引擎目录）的目录名。
    ///
    /// 正式版沿用历史路径 `fullfold`，开发版用同级兄弟目录 `fullfold-dev`。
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

    /// 是否允许应用内自动更新（开发版永远关闭）。
    pub const fn auto_update_enabled(self, user_pref: bool) -> bool {
        matches!(self, Edition::Release) && user_pref
    }

    /// 该身份默认使用的本地桥端口段（闭区间）。
    pub const fn bridge_port_range(self) -> (u16, u16) {
        match self {
            Edition::Release => (RELEASE_PORT_RANGE_START, RELEASE_PORT_RANGE_END),
            Edition::Dev => (DEV_PORT_RANGE_START, DEV_PORT_RANGE_END),
        }
    }
}

/// 合并运行期覆盖与构建期默认值。
///
/// 正式构建固定为 Release，Windows 试用构建固定为 Dev。普通开发构建可用
/// `FULLFOLD_DEV_EDITION=0` 临时切回正式版对照验证。
pub fn resolve(runtime_override: Option<&str>, compiled_dev: bool) -> Edition {
    if cfg!(fullfold_windows_trial) {
        return Edition::Dev;
    }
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

/// 解析 `起点-终点`（含两端）；非法或过宽的范围返回 `None`。
pub fn parse_port_range(raw: &str) -> Option<(u16, u16)> {
    let (start, end) = raw.trim().split_once('-')?;
    let start: u16 = start.trim().parse().ok()?;
    let end: u16 = end.trim().parse().ok()?;
    (start >= MIN_PORT && start <= end && end - start <= MAX_PORT_SPAN).then_some((start, end))
}

/// 按当前环境变量 `FULLFOLD_BRIDGE_PORTS` 优先、否则按给定身份返回桥端口段。
#[cfg(not(target_family = "wasm"))]
pub fn bridge_port_range_for(edition: Edition) -> (u16, u16) {
    std::env::var(BRIDGE_PORTS_ENV)
        .ok()
        .and_then(|raw| parse_port_range(&raw))
        .unwrap_or_else(|| edition.bridge_port_range())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev_and_release_directories_and_ports_are_strictly_isolated() {
        assert_eq!(Edition::Release.app_dir(), "fullfold");
        assert_eq!(Edition::Dev.app_dir(), "fullfold-dev");
        assert!(!std::path::Path::new(Edition::Dev.app_dir()).starts_with(Edition::Release.app_dir()));

        let rel = Edition::Release.bridge_port_range();
        let dev = Edition::Dev.bridge_port_range();
        assert_eq!(rel, (47800, 47809));
        assert_eq!(dev, (47810, 47819));
        assert!(rel.1 < dev.0);
    }

    #[test]
    fn edition_identity_and_auto_update_rules_hold() {
        assert!(!Edition::Release.is_dev());
        assert!(Edition::Dev.is_dev());
        assert!(Edition::Dev.window_title().contains("[DEV]"));
        assert!(Edition::Dev.sets_explicit_aumid());
        assert!(!Edition::Release.sets_explicit_aumid());
        assert!(Edition::Release.auto_update_enabled(true));
        assert!(!Edition::Release.auto_update_enabled(false));
        assert!(!Edition::Dev.auto_update_enabled(true));
    }

    #[cfg(not(fullfold_windows_trial))]
    #[test]
    fn ordinary_dev_can_select_release_and_release_stays_release() {
        assert_eq!(resolve(None, true), Edition::Dev);
        assert_eq!(resolve(Some("0"), true), Edition::Release);
        assert_eq!(resolve(Some("release"), true), Edition::Release);
        assert_eq!(resolve(Some("1"), false), Edition::Release);
    }

    #[cfg(fullfold_windows_trial)]
    #[test]
    fn windows_trial_stays_dev_with_release_overrides() {
        assert_eq!(resolve(Some("release"), false), Edition::Dev);
        for runtime_override in [None, Some("0"), Some("release")] {
            let edition = resolve(runtime_override, true);
            assert_eq!(edition, Edition::Dev);
            assert_eq!(edition.app_dir(), "fullfold-dev");
            assert_eq!(edition.bridge_port_range(), (47810, 47819));
            assert!(!edition.auto_update_enabled(true));
        }
    }

    #[test]
    fn parse_port_range_rejects_invalid_ranges() {
        assert_eq!(parse_port_range("47810-47819"), Some((47810, 47819)));
        assert_eq!(parse_port_range("47819-47810"), None);
        assert_eq!(parse_port_range("80-89"), None);
        assert_eq!(parse_port_range("1024-65535"), None);
    }
}
