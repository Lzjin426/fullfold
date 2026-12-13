//! 面向用户的展示版本串。
//!
//! 正式版显示 Cargo 包版本（与安装器、README、更新检查完全一致）；开发版追加
//! `-dev+g<短 sha>[.dirty]`，让本机构建与正式版一眼可区分。包版本保持纯
//! `x.y.z`：更新检查、何为当前版本、内置亮点匹配都仍用包版本。
//!
//! git 短 sha 与脏标记由本 crate 的 `build.rs` 在构建时刻采集并以
//! `cargo:rustc-env` 注入；正式版构建不调用 git，产物不受本机仓库状态影响。

/// 构建期注入的 git 短 sha（开发版构建且源码处于 git 仓库内时存在）。
pub fn build_sha() -> Option<&'static str> {
    option_env!("FULLFOLD_BUILD_SHA").filter(|sha| !sha.trim().is_empty())
}

/// 构建时刻工作区是否有未提交改动（仅开发版构建会采集）。
pub fn build_dirty() -> bool {
    matches!(option_env!("FULLFOLD_BUILD_DIRTY"), Some("1"))
}

/// 组合展示版本串。`package` 是 Cargo 包版本，`dev` 表示当前是否开发版身份。
///
/// - 正式版：原样返回包版本；
/// - 开发版：`{package}-dev+g{sha}`，构建时工作区不干净再追加 `.dirty`；
///   拿不到 git 信息（如源码压缩包）时退化为 `{package}-dev`。
pub fn display_version(package: &str, dev: bool) -> String {
    compose(package, dev, build_sha(), build_dirty())
}

fn compose(package: &str, dev: bool, sha: Option<&str>, dirty: bool) -> String {
    if !dev {
        return package.to_string();
    }
    let Some(sha) = sha.map(str::trim).filter(|sha| !sha.is_empty()) else {
        return format!("{package}-dev");
    };
    if dirty {
        format!("{package}-dev+g{sha}.dirty")
    } else {
        format!("{package}-dev+g{sha}")
    }
}

#[cfg(test)]
mod tests {
    use super::compose;

    const PKG: &str = "0.0.5";

    #[test]
    fn release_version_is_the_package_version_verbatim() {
        // 正式版不受 git 状态影响：干净/脏/无 sha 都显示包版本本身。
        assert_eq!(compose(PKG, false, Some("abc1234"), false), PKG);
        assert_eq!(compose(PKG, false, Some("abc1234"), true), PKG);
        assert_eq!(compose(PKG, false, None, true), PKG);
    }

    #[test]
    fn clean_dev_build_carries_the_short_sha() {
        assert_eq!(compose(PKG, true, Some("abc1234"), false), "0.0.5-dev+gabc1234");
    }

    #[test]
    fn dirty_dev_build_is_marked() {
        assert_eq!(
            compose(PKG, true, Some("abc1234"), true),
            "0.0.5-dev+gabc1234.dirty"
        );
    }

    #[test]
    fn dev_build_without_git_falls_back_to_plain_dev_suffix() {
        assert_eq!(compose(PKG, true, None, false), "0.0.5-dev");
        // 没有 sha 时无从判断 .dirty，忽略脏标记而不是露出孤立的 .dirty。
        assert_eq!(compose(PKG, true, None, true), "0.0.5-dev");
        assert_eq!(compose(PKG, true, Some("  "), false), "0.0.5-dev");
    }

    #[test]
    fn package_version_is_kept_as_a_prefix() {
        // 展示串必须以包版本开头，其它逻辑（高亮匹配等）仍能按前缀协商。
        for shown in [
            compose(PKG, true, Some("abc1234"), false),
            compose(PKG, true, Some("abc1234"), true),
            compose(PKG, true, None, false),
        ] {
            assert!(shown.starts_with(PKG), "{shown}");
        }
    }
}
