//! 本机所有入口共用的 `library.json` 写事务。

use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;

use crate::api::{CoreError, FolderId, Result, ScopeFilter};
use crate::model::{FolderRecord, LibraryJson, read_library};
use crate::util::{atomic_write_json, lock_file};

const LOCK_FILE: &str = "library.lock";

pub(crate) struct LibraryTxn<'a> {
    path: &'a Path,
    _lock: File,
}

impl<'a> LibraryTxn<'a> {
    pub(crate) fn open_existing_or_initialize(
        path: &'a Path,
        root: &Path,
        name: Option<&str>,
    ) -> Result<(LibraryJson, Option<Self>)> {
        // 打开旧库时保留磁盘布局，直到首次事务改写真相源。
        match read_library(path) {
            Ok(library) if !path.with_file_name(LOCK_FILE).try_exists()? => {
                return Ok((library, None));
            }
            Ok(_) => {}
            Err(CoreError::Io(error)) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let txn = Self::begin(path)?;
        let library = txn.read_or_create(root, name)?;
        Ok((library, Some(txn)))
    }

    pub(crate) fn begin(path: &'a Path) -> Result<Self> {
        Ok(Self {
            path,
            _lock: lock_file(&path.with_file_name(LOCK_FILE))?,
        })
    }

    fn read_or_create(&self, root: &Path, name: Option<&str>) -> Result<LibraryJson> {
        match read_library(self.path) {
            Err(CoreError::Io(error)) if error.kind() == ErrorKind::NotFound => {
                let library = LibraryJson::new(root, name.map(ToOwned::to_owned));
                atomic_write_json(self.path, &library)?;
                Ok(library)
            }
            result => result,
        }
    }

    pub(crate) fn read(&self, seen: &LibraryJson) -> Result<LibraryJson> {
        let disk = read_library(self.path)?;
        if disk.id != seen.id || disk.revision < seen.revision {
            return Err(conflict("图库标识已变更或磁盘版本已回退，请重新打开图库"));
        }
        Ok(disk)
    }

    pub(crate) fn update<T>(
        &self,
        seen: &mut LibraryJson,
        edit: impl FnOnce(&LibraryJson, &mut LibraryJson) -> Result<T>,
    ) -> Result<T> {
        let disk = self.read(seen)?;
        let mut next = disk.clone();
        let result = match edit(seen, &mut next) {
            Ok(result) => result,
            Err(error) => {
                *seen = disk;
                return Err(error);
            }
        };
        if next != disk {
            next.revision = disk
                .revision
                .checked_add(1)
                .ok_or_else(|| conflict("图库版本号已用尽"))?;
            atomic_write_json(self.path, &next)?;
        }
        *seen = next;
        Ok(result)
    }
}

fn conflict(detail: impl std::fmt::Display) -> CoreError {
    CoreError::Locked(format!("图库元数据冲突：{detail}"))
}

pub(crate) fn folder_on_disk<'a>(
    seen: &LibraryJson,
    disk: &'a LibraryJson,
    id: &str,
) -> Result<&'a FolderRecord> {
    disk.folder(id).ok_or_else(|| {
        if seen.folder(id).is_some() {
            conflict(format!("文件夹 {id} 已被删除"))
        } else {
            CoreError::NotFound(format!("文件夹 {id}"))
        }
    })
}

pub(crate) fn check_folder_field<T: PartialEq>(
    seen: &LibraryJson,
    disk: &LibraryJson,
    id: &str,
    field: impl Fn(&FolderRecord) -> &T,
    wanted: &T,
) -> Result<()> {
    let current = field(folder_on_disk(seen, disk, id)?);
    if current != wanted && seen.folder(id).is_some_and(|old| field(old) != current) {
        return Err(conflict(format!("文件夹 {id} 的同一字段已被修改")));
    }
    Ok(())
}

pub(crate) fn folder_subtree_for_delete(
    seen: &LibraryJson,
    disk: &LibraryJson,
    id: &str,
) -> Result<Vec<FolderId>> {
    folder_on_disk(seen, disk, id)?;
    let ids = disk.subtree_ids(id);
    if seen.folder(id).is_some() {
        let previous = seen.subtree_ids(id);
        if previous.len() != ids.len()
            || ids
                .iter()
                .any(|id| !previous.contains(id) || disk.folder(id) != seen.folder(id))
        {
            return Err(conflict(format!("文件夹 {id} 或其子树已被修改")));
        }
    }
    Ok(ids)
}

pub(crate) fn check_tag_membership(
    seen: &LibraryJson,
    disk: &LibraryJson,
    scope: ScopeFilter,
    name: &str,
    wanted: bool,
) -> Result<bool> {
    let has_tag = |library: &LibraryJson| {
        let tags = match scope {
            ScopeFilter::Clips => &library.clip_tags,
            ScopeFilter::Gallery => &library.gallery_tags,
        };
        tags.iter().any(|tag| tag == name)
    };
    let present = has_tag(disk);
    if present != wanted && has_tag(seen) != present {
        return Err(conflict(format!("标签 {name} 的状态已被修改")));
    }
    Ok(present)
}
