//! 图库外独立的本机同步安装标识。
//!
//! 只在显式启用/加入同步或读取已启用的同步状态时访问；普通未启用同步的图库不会创建
//! 任何配置。标识不依赖硬件指纹，不写入远端；同步状态只保存其哈希摘要。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::api::{CoreError, Result};
use crate::backend::Fullfold;
use crate::config::Edition;
use crate::config::edition::EDITION_ENV;
use crate::config::paths::config_dir_for;
use crate::sync::state::SyncStore;
use crate::util::new_ulid;

const INSTALL_ID_FILE: &str = "sync-install-id";
const MAX_INSTALL_ID_BYTES: usize = 128;

fn current_edition() -> Edition {
    match std::env::var(EDITION_ENV).ok().as_deref().map(str::trim) {
        Some("1" | "true" | "yes" | "on" | "dev") => Edition::Dev,
        _ => Edition::Release,
    }
}

fn install_id_path() -> Option<PathBuf> {
    config_dir_for(current_edition()).map(|dir| dir.join(INSTALL_ID_FILE))
}

pub(crate) fn validate_install_id(install_id: &str) -> Result<()> {
    if install_id.is_empty() || install_id.len() > MAX_INSTALL_ID_BYTES {
        return Err(CoreError::Unsupported(
            "本机同步安装标识长度非法".to_string(),
        ));
    }
    if !install_id
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err(CoreError::Unsupported(
            "本机同步安装标识包含非法字符".to_string(),
        ));
    }
    Ok(())
}

fn read_existing(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(raw) => {
            let id = raw.trim().to_string();
            validate_install_id(&id).map_err(|_| {
                CoreError::Corrupt("本机同步安装标识损坏，请检查或修复该文件".to_string())
            })?;
            Ok(Some(id))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn create_install_id(path: &Path) -> Result<String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let id = format!("inst_{}", new_ulid());
    // 先写同目录临时文件并持久化，再以不覆盖的硬链接原子发布；并发读者只会看到
    // 不存在的最终名或一个完整文件，不会看到空文件/半截内容。
    let temp = path.with_file_name(format!(".{INSTALL_ID_FILE}.{}.tmp", new_ulid()));
    let prepared = (|| -> std::io::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        file.write_all(id.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()
    })();
    if let Err(error) = prepared {
        let _ = fs::remove_file(&temp);
        return Err(error.into());
    }
    let published = fs::hard_link(&temp, path);
    let _ = fs::remove_file(&temp);
    match published {
        Ok(()) => {
            #[cfg(unix)]
            if let Some(parent) = path.parent() {
                let _ = fs::File::open(parent).and_then(|dir| dir.sync_all());
            }
            Ok(id)
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => read_existing(path)?
            .ok_or_else(|| CoreError::Corrupt("本机同步安装标识竞争创建后不可读".to_string())),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn load_or_create_install_id(path: &Path, create: bool) -> Result<String> {
    if let Some(existing) = read_existing(path)? {
        return Ok(existing);
    }
    if !create {
        return Err(CoreError::Unsupported(
            "本机同步安装标识缺失，无法确认设备身份，请重新启用同步或修复配置".to_string(),
        ));
    }
    create_install_id(path)
}

/// 解析当前图库使用的本机安装标识：显式传入优先，否则使用图库外配置目录文件。
pub(crate) fn resolve_install_id(ff: &Fullfold, create: bool) -> Result<String> {
    if let Some(explicit) = ff.sync_install_id_override() {
        validate_install_id(explicit)?;
        return Ok(explicit.to_string());
    }
    let path = install_id_path().ok_or_else(|| {
        CoreError::Unsupported("无法解析本机配置目录，无法确认同步安装标识".to_string())
    })?;
    load_or_create_install_id(&path, create)
}

/// 针对当前图库解析安装标识并打开已存在的同步状态库（不创建安装标识）。
pub(crate) fn open_existing_store(ff: &Fullfold, library_id: &str) -> Result<SyncStore> {
    let install_id = resolve_install_id(ff, false)?;
    SyncStore::open_existing(ff.meta_path(), library_id, &install_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_id_is_created_lazily_stably_and_validated() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config").join(INSTALL_ID_FILE);
        let missing = load_or_create_install_id(&path, false)
            .unwrap_err()
            .to_string();
        assert!(missing.contains("缺失"), "{missing}");
        assert!(!path.exists(), "只读探测未创建配置");

        let first = load_or_create_install_id(&path, true).unwrap();
        validate_install_id(&first).unwrap();
        let again = load_or_create_install_id(&path, false).unwrap();
        assert_eq!(first, again, "重启后安装标识保持稳定，不依赖图库路径");
        assert!(path.is_file());

        fs::write(&path, "bad id with space").unwrap();
        let corrupt = load_or_create_install_id(&path, true)
            .unwrap_err()
            .to_string();
        assert!(corrupt.contains("损坏"), "{corrupt}");
    }

    #[test]
    fn concurrent_install_id_creation_publishes_one_complete_value() {
        use std::sync::{Arc, Barrier};
        use std::thread;

        let root = tempfile::tempdir().unwrap();
        for round in 0..12 {
            let dir = root.path().join(format!("round-{round}"));
            let path = dir.join("config").join(INSTALL_ID_FILE);
            let workers = 16usize;
            let barrier = Arc::new(Barrier::new(workers));
            let values: Vec<String> = thread::scope(|scope| {
                let mut handles = Vec::new();
                for _ in 0..workers {
                    let barrier = barrier.clone();
                    let path = path.clone();
                    handles.push(scope.spawn(move || {
                        barrier.wait();
                        load_or_create_install_id(&path, true)
                            .unwrap_or_else(|error| panic!("并发首次创建安装标识失败：{error}"))
                    }));
                }
                handles.into_iter().map(|h| h.join().unwrap()).collect()
            });
            let expected = &values[0];
            validate_install_id(expected).unwrap();
            assert!(
                values.iter().all(|value| value == expected),
                "并发竞争者必须读到同一个完整安装标识：{values:?}"
            );
            let raw = fs::read_to_string(&path).unwrap();
            assert_eq!(raw, format!("{expected}\n"));
            let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap())
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .filter(|name| name != INSTALL_ID_FILE)
                .collect();
            assert!(leftovers.is_empty(), "发布后不得残留临时文件：{leftovers:?}");
        }
    }
}
