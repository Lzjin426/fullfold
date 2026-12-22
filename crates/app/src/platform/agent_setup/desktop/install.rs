//! 桌面端 Agent 一键接入步骤：技能物化与链接安装、CLI 命令路径与用户 PATH 配置。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::platform::{caps, process};

use super::{
    central_skill_link, detect_tools, link_present, managed_skill_source, resolve_cli,
    user_bin_dir, AgentSetupContext,
};

/// 内置 `skills/fullfold` 的 embed 文件集合（与仓库同一份源文件）。
const BUNDLED_SKILL_FILES: &[(&str, &str)] = &[
    ("SKILL.md", include_str!("../../../../../../skills/fullfold/SKILL.md")),
    (
        "references/guide.md",
        include_str!("../../../../../../skills/fullfold/references/guide.md"),
    ),
    (
        "version.json",
        include_str!("../../../../../../skills/fullfold/version.json"),
    ),
    (
        "scripts/check_update.py",
        include_str!("../../../../../../skills/fullfold/scripts/check_update.py"),
    ),
    (
        "scripts/test_check_update.py",
        include_str!("../../../../../../skills/fullfold/scripts/test_check_update.py"),
    ),
];

fn write_bundled_skill(source: &Path) -> Result<(), String> {
    for (rel, content) in BUNDLED_SKILL_FILES {
        let path = source.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                format!("无法创建技能源目录 {}：{error}", parent.display())
            })?;
        }
        let unchanged = fs::read(&path)
            .map(|existing| existing == content.as_bytes())
            .unwrap_or(false);
        if !unchanged {
            fs::write(&path, content)
                .map_err(|error| format!("无法写入内置技能文件 {}：{error}", path.display()))?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn create_dir_link(link: &Path, target: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn create_dir_link(link: &Path, target: &Path) -> io::Result<()> {
    match std::os::windows::fs::symlink_dir(target, link) {
        Ok(()) => Ok(()),
        Err(symlink_error) => {
            // 普通用户没有创建符号链接权限时退回 NTFS 目录联接（无需管理员）。
            let out = process::new_command("cmd")
                .arg("/C")
                .arg("mklink")
                .arg("/J")
                .arg(link)
                .arg(target)
                .output();
            match out {
                Ok(output) if output.status.success() => Ok(()),
                Ok(output) => {
                    let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
                    let message = if detail.is_empty() {
                        format!("{symlink_error}")
                    } else {
                        format!("{symlink_error}；mklink /J：{detail}")
                    };
                    Err(io::Error::new(io::ErrorKind::Other, message))
                }
                Err(error) => Err(error),
            }
        }
    }
}

/// 步骤 1：物化内置技能源，优先用软链安装到中心目录与各 AI 工具目录，不覆写已有用户内容。
pub(super) fn install_skill(ctx: &AgentSetupContext) -> Result<String, String> {
    let source = managed_skill_source(ctx);
    write_bundled_skill(&source)?;
    let source_abs = std::path::absolute(&source).unwrap_or_else(|_| source.clone());
    let central_link = central_skill_link(&ctx.home);
    if let Some(parent) = central_link.parent() {
        if parent.exists() && !parent.is_dir() {
            return Err(format!("无法创建技能目录 {}：同名文件已存在", parent.display()));
        }
        fs::create_dir_all(parent)
            .map_err(|error| format!("无法创建技能目录 {}：{error}", parent.display()))?;
    }
    let canonical: PathBuf;
    if link_present(&central_link) {
        if central_link.join("SKILL.md").is_file() {
            // 已有用户自己的 fullfold 技能或软链真相源：尊重它，不覆写。
            canonical = central_link.clone();
        } else {
            return Err(format!(
                "目标已存在但不是 Fullfold 技能，未覆盖：{}",
                central_link.display()
            ));
        }
    } else {
        create_dir_link(&central_link, &source_abs).map_err(|error| {
            format!(
                "无法创建技能软链接 {} → {}：{error}",
                central_link.display(),
                source_abs.display()
            )
        })?;
        canonical = central_link.clone();
    }

    let tools = detect_tools(ctx);
    for tool in tools {
        let existing_bases: Vec<PathBuf> = tool
            .home_bases(&ctx.home)
            .into_iter()
            .filter(|base| base.is_dir())
            .collect();
        let bases = if existing_bases.is_empty() {
            vec![tool.home_bases(&ctx.home).into_iter().next().unwrap()]
        } else {
            existing_bases
        };
        for base in bases {
            let link = base.join("skills").join("fullfold");
            if link_present(&link) {
                if link.join("SKILL.md").is_file() {
                    continue;
                }
                return Err(format!(
                    "目标已存在但不是 Fullfold 技能，未覆盖：{}",
                    link.display()
                ));
            }
            if let Some(parent) = link.parent() {
                fs::create_dir_all(parent).map_err(|error| {
                    format!("无法创建技能目录 {}：{error}", parent.display())
                })?;
            }
            create_dir_link(&link, &canonical).map_err(|error| {
                format!(
                    "无法为 {} 创建 Fullfold 技能链接 {}：{error}",
                    tool.label(),
                    link.display()
                )
            })?;
        }
    }
    Ok(format!("已安装 Fullfold 技能：{}", canonical.display()))
}

#[cfg(unix)]
fn create_file_link(source: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(source, link)
}

#[cfg(windows)]
fn create_file_link(source: &Path, link: &Path) -> io::Result<()> {
    fs::copy(source, link).map(|_| ())
}

const FULLFOLD_PATH_MARKER: &str = "# Fullfold CLI PATH";

fn shell_name(shell: Option<&str>) -> String {
    shell
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(value)
                .to_ascii_lowercase()
        })
        .unwrap_or_default()
}

/// 按平台与用户 shell 选择启动文件：macOS 干净环境默认 `~/.zshrc`；Linux bash 用 `~/.bashrc`、
/// POSIX sh 用 `~/.profile`；已有 `.zshrc` 时优先沿用。
pub(crate) fn select_unix_profile(home: &Path, is_macos: bool, shell: Option<&str>) -> PathBuf {
    let zshrc = home.join(".zshrc");
    let bashrc = home.join(".bashrc");
    let profile = home.join(".profile");
    match shell_name(shell).as_str() {
        "zsh" => zshrc,
        "bash" => {
            if is_macos {
                home.join(".bash_profile")
            } else {
                bashrc
            }
        }
        "fish" => home.join(".config").join("fish").join("config.fish"),
        "sh" | "dash" | "ash" | "ksh" | "mksh" | "posix" => profile,
        "" => {
            if is_macos {
                zshrc
            } else if zshrc.is_file() {
                zshrc
            } else if bashrc.is_file() {
                bashrc
            } else {
                profile
            }
        }
        _ => {
            if zshrc.is_file() {
                zshrc
            } else if bashrc.is_file() {
                bashrc
            } else if profile.is_file() {
                profile
            } else if is_macos {
                zshrc
            } else {
                profile
            }
        }
    }
}

fn posix_double_quote_content(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '"' | '$' | '`' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            c => out.push(c),
        }
    }
    out
}

fn path_export_line(home: &Path, bin_dir: &Path, fish: bool) -> String {
    let relative = bin_dir
        .strip_prefix(home)
        .ok()
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .filter(|path| !path.is_empty());
    if fish {
        match relative {
            Some(rel) => format!("fish_add_path \"$HOME/{rel}\""),
            None => format!(
                "fish_add_path \"{}\"",
                posix_double_quote_content(&bin_dir.display().to_string())
            ),
        }
    } else {
        match relative {
            Some(rel) => format!("export PATH=\"$HOME/{rel}:$PATH\""),
            None => format!(
                "export PATH=\"{}\"",
                {
                    let quoted = posix_double_quote_content(&bin_dir.display().to_string());
                    format!("{quoted}:$PATH")
                }
            ),
        }
    }
}

fn line_contains_bin(line: &str, home: &Path, bin_dir: &Path) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    let is_path_stmt = lower.starts_with("export path=")
        || lower.starts_with("path=")
        || lower.starts_with("export path =")
        || lower.starts_with("set -gx path")
        || lower.starts_with("set -x path")
        || lower.starts_with("fish_add_path")
        || lower.starts_with("typeset -x path");
    if !is_path_stmt {
        return false;
    }
    let expanded = bin_dir.display().to_string();
    if trimmed.contains(&expanded) || trimmed.contains(&expanded.replace('\\', "/")) {
        return true;
    }
    if let Ok(rel) = bin_dir.strip_prefix(home) {
        let rel = rel.to_string_lossy().replace('\\', "/");
        if !rel.is_empty() {
            for prefix in ["$HOME/", "${HOME}/", "~/", "$home/", "${home}/"] {
                if trimmed.contains(&format!("{prefix}{rel}")) {
                    return true;
                }
            }
        }
    }
    false
}

fn profile_needs_append(existing: &[u8], home: &Path, bin_dir: &Path) -> bool {
    let text = String::from_utf8_lossy(existing);
    if text.lines().any(|line| line.trim() == FULLFOLD_PATH_MARKER) {
        return false;
    }
    !text.lines().any(|line| line_contains_bin(line, home, bin_dir))
}

static TEMP_FILE_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 原子写文件：临时文件写完后再替换目标；Windows 目标存在时先备份并在失败时恢复。
fn write_file_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("profile");
    let counter = TEMP_FILE_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_file_name(format!(
        ".{file_name}.fullfold-{}-{counter}.tmp",
        std::process::id()
    ));
    #[cfg(unix)]
    let existing_perms = fs::metadata(path).ok().map(|meta| meta.permissions());
    {
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        file.write_all(bytes)?;
        let _ = file.sync_all();
    }
    #[cfg(unix)]
    if let Some(perms) = existing_perms {
        let _ = fs::set_permissions(&tmp, perms);
    }
    let result = {
        #[cfg(unix)]
        {
            fs::rename(&tmp, path)
        }
        #[cfg(windows)]
        {
            if path.exists() {
                let backup = path.with_file_name(format!(
                    ".{file_name}.fullfold-bak-{}-{counter}.tmp",
                    std::process::id()
                ));
                let _ = fs::remove_file(&backup);
                fs::rename(path, &backup).and_then(|_| match fs::rename(&tmp, path) {
                    Ok(()) => {
                        let _ = fs::remove_file(&backup);
                        Ok(())
                    }
                    Err(error) => {
                        let _ = fs::rename(&backup, path);
                        Err(error)
                    }
                })
            } else {
                fs::rename(&tmp, path)
            }
        }
    };
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// 确保用户 shell 启动文件包含目标命令目录的 PATH 片段：按字节追加（原内容逐字节保留），
/// 使用固定 marker 与 PATH 行双重去重，重复调用不重复追加。
pub(crate) fn ensure_unix_profile_path_for(
    home: &Path,
    bin_dir: &Path,
    is_macos: bool,
    shell: Option<&str>,
) -> Result<PathBuf, String> {
    let profile = select_unix_profile(home, is_macos, shell);
    if profile.exists() && !profile.is_file() {
        return Err(format!("无法更新 {}：目标不是普通文件", profile.display()));
    }
    let mut bytes = if profile.is_file() {
        fs::read(&profile).map_err(|error| format!("无法读取 {}：{error}", profile.display()))?
    } else {
        Vec::new()
    };
    if !profile_needs_append(&bytes, home, bin_dir) {
        return Ok(profile);
    }
    let fish = profile.file_name().and_then(|name| name.to_str()) == Some("config.fish");
    let line = path_export_line(home, bin_dir, fish);
    if !bytes.is_empty() && !bytes.ends_with(b"\n") {
        bytes.push(b'\n');
    }
    bytes.extend_from_slice(FULLFOLD_PATH_MARKER.as_bytes());
    bytes.push(b'\n');
    bytes.extend_from_slice(line.as_bytes());
    bytes.push(b'\n');
    write_file_atomic(&profile, &bytes)
        .map_err(|error| format!("无法更新 {}：{error}", profile.display()))?;
    Ok(profile)
}

#[cfg(unix)]
fn ensure_unix_profile_path(home: &Path, bin_dir: &Path) -> Result<(), String> {
    let shell = std::env::var("SHELL").ok();
    ensure_unix_profile_path_for(home, bin_dir, cfg!(target_os = "macos"), shell.as_deref())?;
    Ok(())
}

#[cfg(unix)]
fn ensure_user_path(ctx: &AgentSetupContext, bin_dir: &Path) -> Result<(), String> {
    let _ = &ctx.user_path_store;
    ensure_unix_profile_path(&ctx.home, bin_dir)
}

/// Windows PATH 片段大小写 / 引号 / 尾随分隔符不敏感判断。
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn path_contains(path_value: &str, bin_dir: &Path) -> bool {
    let wanted = bin_dir
        .display()
        .to_string()
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase();
    path_value
        .split(';')
        .map(|entry| entry.trim().trim_matches('"').trim_end_matches(['\\', '/']).to_ascii_lowercase())
        .any(|entry| entry == wanted)
}

/// 合并 Windows 用户 PATH：已包含目标目录则原样返回，不清空已有条目、不重复追加。
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn merge_windows_path(current: &str, bin_dir: &Path) -> String {
    if path_contains(current, bin_dir) {
        return current.to_string();
    }
    let mut next = current.trim_end().trim_matches(';').to_string();
    if !next.is_empty() {
        next.push(';');
    }
    next.push_str(&bin_dir.display().to_string());
    next
}

#[cfg(windows)]
fn ensure_user_path(ctx: &AgentSetupContext, bin_dir: &Path) -> Result<(), String> {
    if let Some(store) = &ctx.user_path_store {
        let current = match fs::read_to_string(store) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(format!("无法读取 {}：{error}", store.display())),
        };
        let next = merge_windows_path(&current, bin_dir);
        if next != current {
            write_file_atomic(store, next.as_bytes())
                .map_err(|error| format!("无法更新 {}：{error}", store.display()))?;
        }
        return Ok(());
    }
    let temp = std::env::temp_dir().join(format!(
        "fullfold-user-path-{}-{}.txt",
        std::process::id(),
        web_time::Instant::now().elapsed().as_nanos()
    ));
    let ps_path = temp.display().to_string().replace('\'', "''");
    let script = format!(
        "$p = [Environment]::GetEnvironmentVariable('Path','User'); [IO.File]::WriteAllText('{ps_path}', [string]$p, [Text.UTF8Encoding]::new($false))"
    );
    let status = process::new_command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .status()
        .map_err(|error| format!("无法读取用户 PATH：{error}"))?;
    let current = fs::read_to_string(&temp).unwrap_or_default();
    let _ = fs::remove_file(&temp);
    if !status.success() {
        return Err("无法读取用户 PATH（powershell 返回失败）".to_string());
    }
    let next = merge_windows_path(&current, bin_dir);
    if next == current {
        return Ok(());
    }
    let status = process::new_command("reg")
        .args([
            "add",
            "HKCU\\Environment",
            "/v",
            "Path",
            "/t",
            "REG_EXPAND_SZ",
            "/d",
            &next,
            "/f",
        ])
        .status()
        .map_err(|error| format!("无法写入用户 PATH：{error}"))?;
    if !status.success() {
        return Err("无法写入用户 PATH（reg add 返回失败）".to_string());
    }
    Ok(())
}

/// 步骤 2：把 fullfold-cli 软链 / 复制到用户命令目录，并按需写入用户 PATH。
pub(super) fn configure_cli(ctx: &AgentSetupContext) -> Result<String, String> {
    let source = resolve_cli(ctx).ok_or_else(|| {
        "未找到 fullfold-cli：请确认 Fullfold 桌面端安装完整，或手动指定 fullfold-cli 路径"
            .to_string()
    })?;
    let bin_dir = user_bin_dir(&ctx.home);
    fs::create_dir_all(&bin_dir)
        .map_err(|error| format!("无法创建命令目录 {}：{error}", bin_dir.display()))?;
    let dest = bin_dir.join(caps::caps().fullfold_cli_exe);
    let same_file = fs::canonicalize(&source)
        .ok()
        .zip(fs::canonicalize(&dest).ok())
        .is_some_and(|(a, b)| a == b);
    if !same_file && source != dest {
        let tmp = bin_dir.join(format!(
            ".{}.{}.tmp",
            caps::caps().fullfold_cli_exe,
            std::process::id()
        ));
        let _ = fs::remove_file(&tmp);
        create_file_link(&source, &tmp)
            .map_err(|error| format!("无法写入命令路径 {}：{error}", dest.display()))?;
        #[cfg(windows)]
        let _ = fs::remove_file(&dest);
        if let Err(error) = fs::rename(&tmp, &dest) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("无法写入命令路径 {}：{error}", dest.display()));
        }
    }
    if ctx.persist_user_path {
        ensure_user_path(ctx, &bin_dir)?;
    }
    Ok(format!("已配置 fullfold-cli：{}", dest.display()))
}
