//! 桌面端 Agent 一键接入步骤：技能物化与链接安装、CLI 命令路径与用户 PATH 配置。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::platform::{caps, process};

use super::{
    central_skill_link, detect_tools, installed_cli_path, link_present, managed_skill_source,
    resolve_cli, shell_quote, user_bin_dir, AgentSetupContext,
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

fn ensure_unix_profile_path(home: &Path, bin_dir: &Path) -> Result<(), String> {
    let needle = bin_dir.display().to_string();
    let profile = [
        home.join(".zshrc"),
        home.join(".bashrc"),
        home.join(".profile"),
    ]
    .into_iter()
    .find(|path| path.is_file())
    .unwrap_or_else(|| home.join(".profile"));
    let existing = fs::read_to_string(&profile).unwrap_or_default();
    if existing.contains(&needle) {
        return Ok(());
    }
    let export_dir = if bin_dir == home.join(".local").join("bin") {
        "$HOME/.local/bin".to_string()
    } else {
        shell_quote(&needle)
    };
    let mut next = existing;
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    next.push_str(&format!("export PATH=\"{export_dir}:$PATH\"\n"));
    fs::write(&profile, next)
        .map_err(|error| format!("无法更新 {}：{error}", profile.display()))
}

#[cfg(unix)]
fn ensure_user_path(home: &Path, bin_dir: &Path) -> Result<(), String> {
    ensure_unix_profile_path(home, bin_dir)
}

#[cfg(windows)]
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

#[cfg(windows)]
fn ensure_user_path(_home: &Path, bin_dir: &Path) -> Result<(), String> {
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
    if path_contains(&current, bin_dir) {
        return Ok(());
    }
    let mut next = current.trim_end().trim_matches(';').to_string();
    if !next.is_empty() {
        next.push(';');
    }
    next.push_str(&bin_dir.display().to_string());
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
        ensure_user_path(&ctx.home, &bin_dir)?;
    }
    Ok(format!("已配置 fullfold-cli：{}", dest.display()))
}
