//! 系统版本描述：仅用于意见反馈自动附带的系统版本，跨平台收口在此。
//!
//! 不读取硬件序列号、用户名或任何可识别个人身份的信息，只给出系统名称与内核版本。

/// 规范化 Windows 版本字符串（纯函数便于单测）。
pub(crate) fn format_windows_version(major: u32, minor: u32, build: u32) -> String {
    let family = if major == 10 && build >= 22000 {
        "Windows 11"
    } else if major == 10 {
        "Windows 10"
    } else {
        "Windows"
    };
    format!("{family} {major}.{minor}.{build}")
}

/// 从 `/etc/os-release` 文本中提取 `PRETTY_NAME`，去掉引号。
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn parse_linux_pretty_name(raw: &str) -> Option<String> {
    for line in raw.lines() {
        let Some(value) = line.trim().strip_prefix("PRETTY_NAME=") else {
            continue;
        };
        let value = value.trim().trim_matches('"').trim_matches('\'').trim();
        if !value.is_empty() {
            return Some(value.to_string());
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn windows_version_parts() -> Option<(u32, u32, u32)> {
    #[repr(C)]
    struct RtlOsVersionInfoW {
        dw_os_version_info_size: u32,
        dw_major_version: u32,
        dw_minor_version: u32,
        dw_build_number: u32,
        dw_platform_id: u32,
        sz_csd_version: [u16; 128],
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut RtlOsVersionInfoW) -> i32;
    }

    let mut info = RtlOsVersionInfoW {
        dw_os_version_info_size: std::mem::size_of::<RtlOsVersionInfoW>() as u32,
        dw_major_version: 0,
        dw_minor_version: 0,
        dw_build_number: 0,
        dw_platform_id: 0,
        sz_csd_version: [0; 128],
    };
    // RtlGetVersion 返回 NTSTATUS（0 = STATUS_SUCCESS），不受兼容清单影响。
    let status = unsafe { RtlGetVersion(&mut info) };
    (status == 0).then_some((
        info.dw_major_version,
        info.dw_minor_version,
        info.dw_build_number,
    ))
}

/// 当前系统版本短描述（用于意见反馈自动附带，不含用户名/路径）。
pub(crate) fn os_version_string() -> String {
    let arch = std::env::consts::ARCH;
    #[cfg(target_os = "windows")]
    {
        if let Some((major, minor, build)) = windows_version_parts() {
            return format!("{} ({arch})", format_windows_version(major, minor, build));
        }
        return format!("Windows (unknown build, {arch})");
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(output) = crate::platform::process::run_capture(
            "sw_vers",
            &["-productVersion"],
            None,
            std::time::Duration::from_secs(2),
        ) && output.status.success()
        {
            let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !version.is_empty() {
                return format!("macOS {version} ({arch})");
            }
        }
        return format!("macOS ({arch})");
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(raw) = std::fs::read_to_string("/etc/os-release")
            && let Some(name) = parse_linux_pretty_name(&raw)
        {
            return format!("{name} ({arch})");
        }
        if let Ok(raw) = std::fs::read_to_string("/proc/sys/kernel/osrelease") {
            let release = raw.trim();
            if !release.is_empty() {
                return format!("Linux {release} ({arch})");
            }
        }
        return format!("Linux ({arch})");
    }
    #[cfg(target_family = "wasm")]
    {
        return "Web (wasm32)".to_string();
    }
    #[cfg(not(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "linux",
        target_family = "wasm"
    )))]
    {
        format!("{} ({arch})", std::env::consts::OS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_version_family_is_derived_from_build() {
        assert_eq!(format_windows_version(10, 0, 22631), "Windows 11 10.0.22631");
        assert_eq!(format_windows_version(10, 0, 19045), "Windows 10 10.0.19045");
        assert_eq!(format_windows_version(6, 3, 9600), "Windows 6.3.9600");
    }

    #[test]
    fn linux_pretty_name_parses_quotes_and_ignores_other_lines() {
        let raw = "NAME=\"Ubuntu\"\nPRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nID=ubuntu\n";
        assert_eq!(
            parse_linux_pretty_name(raw).as_deref(),
            Some("Ubuntu 24.04.1 LTS")
        );
        assert_eq!(parse_linux_pretty_name("PRETTY_NAME=\n"), None);
        assert_eq!(parse_linux_pretty_name("NAME=Only"), None);
    }

    #[test]
    fn current_os_string_is_non_empty_without_local_paths() {
        let text = os_version_string();
        assert!(!text.trim().is_empty());
        assert!(!text.contains('/'));
        assert!(!text.contains('\\'));
    }
}
