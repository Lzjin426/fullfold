//! 面向用户展示的版本串。
//!
//! 正式版 = Cargo 包版本（与安装器、README、更新检查一致）；开发版 = 包版本 +
//! `-dev+g<短 sha>[.dirty]`。版本比较、当前版本匹配仍用包版本，见各调用点。

/// 当前身份下应显示的版本串（跟随运行期身份，`FULLFOLD_DEV_EDITION=0`
/// 把开发版构建切回正式版身份做对照时同样显示纯包版本）。
pub fn display() -> String {
    fullfold_core::version::display_version(
        env!("CARGO_PKG_VERSION"),
        crate::edition::current().is_dev(),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn display_matches_the_compiled_identity() {
        let shown = super::display();
        let package = env!("CARGO_PKG_VERSION");
        let dev = crate::edition::current().is_dev();
        if dev {
            assert!(
                shown.starts_with(&format!("{package}-dev")),
                "开发版应带 -dev 后缀：{shown}"
            );
            // 有 git 信息时必须是 `-dev+g<hex>[.dirty]`。
            if fullfold_core::version::build_sha().is_some() {
                let suffix = shown
                    .strip_prefix(&format!("{package}-dev+g"))
                    .expect("开发版应带短 sha");
                let sha = suffix.strip_suffix(".dirty").unwrap_or(suffix);
                assert!(!sha.is_empty());
                assert!(sha.chars().all(|c| c.is_ascii_hexdigit()), "{shown}");
            }
        } else {
            assert_eq!(shown, package, "正式版身份必须显示纯包版本");
        }
        assert!(!shown.contains(' '), "展示版本串不应含空格：{shown}");
    }
}
