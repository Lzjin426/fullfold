//! 只读轻量目录客户端：分页目录、独立小预览与按需校验正文/媒体。
//!
//! 只调用远端 `get`，绝不 `put`/`list` 全历史，也不创建写设备状态；本机缓存只写入
//! 调用方缓存根下专属子目录，所有读写与清理都不跟随符号链接，清理只移除自有缓存内容。

use std::fs::{self, Metadata, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::api::{CoreError, Result};
use crate::sync::catalog::{
    CATALOG_PAGE_SIZE, CATALOG_PREVIEWS_PREFIX, CATALOG_RECENT_LIMIT, CatalogBlobRef, CatalogEntry,
    CatalogItem, CatalogManifest, CatalogPage, CatalogPageMeta, CatalogSlice, fetch_manifest,
    parse_page, sha256_hex, validate_blob,
};
use crate::sync::storage::SyncStorage;
use crate::util::new_id;

const MAX_PAGE_LIMIT: usize = 100;
const CURSOR_PREFIX: &str = "p:";
const CACHE_OWNER_DIR: &str = "fullfold-catalog-cache-v1";
const CACHE_OWNER_MARKER: &str = ".owner";
const CACHE_OWNER_MAGIC: &[u8] = b"fullfold-catalog-cache-v1\n";
const CACHE_PAGES_DIR: &str = "pages";
const CACHE_OBJECTS_DIR: &str = "objects";
const CACHE_TEMP_PREFIX: &str = ".tmp-";

/// 只读轻量目录访问器。
pub struct CatalogReader<'a> {
    storage: &'a dyn SyncStorage,
    library_id: String,
    cache_dir: PathBuf,
}

impl<'a> CatalogReader<'a> {
    /// 创建只读访问器；构造不会访问远端或写本机缓存。
    pub fn new(
        storage: &'a dyn SyncStorage,
        library_id: impl Into<String>,
        cache_dir: impl Into<PathBuf>,
    ) -> Self {
        Self {
            storage,
            library_id: library_id.into(),
            cache_dir: cache_dir.into(),
        }
    }

    /// 首次打开：只读取最近 30 条所需目录页及其独立小预览。
    pub fn open_recent(&self) -> Result<CatalogSlice> {
        self.open_page(None, CATALOG_RECENT_LIMIT)
    }

    /// 读取一页目录；`cursor=None` 为从头开始，`limit` 范围为 1..=100。
    pub fn open_page(&self, cursor: Option<&str>, limit: usize) -> Result<CatalogSlice> {
        if limit == 0 || limit > MAX_PAGE_LIMIT {
            return Err(CoreError::Unsupported(format!(
                "轻量目录分页条数应在 1..={MAX_PAGE_LIMIT}"
            )));
        }
        let manifest = fetch_manifest(self.storage, &self.library_id)?;
        if manifest
            .pages
            .iter()
            .any(|page| page.count > CATALOG_PAGE_SIZE)
        {
            return Err(CoreError::Corrupt("轻量目录页条目数超过上限".to_string()));
        }
        let (mut page_index, mut offset) = match cursor {
            None => (0usize, 0usize),
            Some(raw) => parse_cursor(raw, &manifest)?,
        };
        let mut items = Vec::new();
        let mut next_cursor = None;
        while page_index < manifest.pages.len() {
            let meta = &manifest.pages[page_index];
            let page = self.load_page(meta)?;
            if offset > page.entries.len() {
                return Err(CoreError::Corrupt("轻量目录分页偏移越界".to_string()));
            }
            let mut index = offset;
            let mut reached_limit = false;
            while index < page.entries.len() {
                let entry = &page.entries[index];
                index += 1;
                if entry.deleted {
                    continue;
                }
                let preview = match &entry.preview {
                    Some(blob) => Some(self.read_preview(blob)?),
                    None => None,
                };
                items.push(CatalogItem {
                    entry: entry.clone(),
                    preview,
                });
                if items.len() >= limit {
                    reached_limit = true;
                    break;
                }
            }
            if reached_limit {
                if index < page.entries.len() {
                    next_cursor = Some(format!("{CURSOR_PREFIX}{}:{index}", meta.page_id));
                } else if page_index + 1 < manifest.pages.len() {
                    next_cursor = Some(format!(
                        "{CURSOR_PREFIX}{}:0",
                        manifest.pages[page_index + 1].page_id
                    ));
                }
                break;
            }
            page_index += 1;
            offset = 0;
        }
        Ok(CatalogSlice { items, next_cursor })
    }

    /// 按需读取条目正文（校验长度与 SHA-256）；条目没有正文时明确拒绝。
    pub fn read_body(&self, entry: &CatalogEntry) -> Result<Vec<u8>> {
        let blob = entry
            .body
            .as_ref()
            .ok_or_else(|| CoreError::Unsupported(format!("条目 {} 没有可读取正文", entry.id)))?;
        self.read_blob(blob, "attachments/", true)
    }

    /// 按需读取媒体对象（例如图片原件或文章配图），读取前后都校验长度与 SHA-256。
    pub fn read_media(&self, blob: &CatalogBlobRef) -> Result<Vec<u8>> {
        self.read_blob(blob, "attachments/", true)
    }

    /// 读取独立小预览并校验长度与 SHA-256。
    pub fn read_preview(&self, blob: &CatalogBlobRef) -> Result<Vec<u8>> {
        self.read_blob(blob, CATALOG_PREVIEWS_PREFIX, false)
    }

    /// 清理本访问器创建的自有缓存内容；保留缓存根内无关文件/目录，不跟随链接，零远端访问。
    pub fn clear_cache(&self) -> Result<()> {
        clear_owned_cache(&self.cache_dir)
    }

    fn load_page(&self, meta: &CatalogPageMeta) -> Result<CatalogPage> {
        let filename = format!("{}.json", meta.sha256);
        if let Some(dir) = ensure_cache_subdir(&self.cache_dir, CACHE_PAGES_DIR, false)? {
            let cache_path = dir.join(&filename);
            if let Some(bytes) = read_regular_nofollow(&cache_path)? {
                match parse_page(&bytes, meta, &self.library_id) {
                    Ok(page) => return Ok(page),
                    Err(_) => remove_regular_nofollow(&cache_path)?,
                }
            }
        }
        let bytes = self
            .storage
            .get(&meta.key)?
            .ok_or_else(|| CoreError::NotFound(format!("远端缺少轻量目录页：{}", meta.key)))?;
        let page = parse_page(&bytes, meta, &self.library_id)?;
        let dir = ensure_cache_subdir(&self.cache_dir, CACHE_PAGES_DIR, true)?
            .ok_or_else(|| CoreError::Io(std::io::Error::other("缓存目录未创建")))?;
        write_regular_nofollow(&dir, &filename, &bytes)?;
        Ok(page)
    }

    fn read_blob(
        &self,
        blob: &CatalogBlobRef,
        prefix: &str,
        require_path: bool,
    ) -> Result<Vec<u8>> {
        validate_blob(blob, prefix, require_path)?;
        if let Some(dir) = ensure_cache_subdir(&self.cache_dir, CACHE_OBJECTS_DIR, false)? {
            let cache_path = dir.join(&blob.sha256);
            if let Some(bytes) = read_regular_nofollow(&cache_path)? {
                if bytes.len() as u64 == blob.bytes && sha256_hex(&bytes) == blob.sha256 {
                    return Ok(bytes);
                }
                remove_regular_nofollow(&cache_path)?;
            }
        }
        let bytes = self
            .storage
            .get(&blob.key)?
            .ok_or_else(|| CoreError::NotFound(format!("远端缺少目录引用对象：{}", blob.key)))?;
        if bytes.len() as u64 != blob.bytes || sha256_hex(&bytes) != blob.sha256 {
            return Err(CoreError::Corrupt(format!(
                "远端目录对象校验失败：{}",
                blob.key
            )));
        }
        let dir = ensure_cache_subdir(&self.cache_dir, CACHE_OBJECTS_DIR, true)?
            .ok_or_else(|| CoreError::Io(std::io::Error::other("缓存目录未创建")))?;
        write_regular_nofollow(&dir, &blob.sha256, &bytes)?;
        Ok(bytes)
    }
}

fn lstat(path: &Path) -> Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(CoreError::Io(error)),
    }
}

fn require_real_dir(meta: &Metadata, what: &str) -> Result<()> {
    if meta.file_type().is_symlink() {
        return Err(CoreError::Corrupt(format!("{what}不能是符号链接，已拒绝")));
    }
    if !meta.is_dir() {
        return Err(CoreError::Corrupt(format!("{what}不是普通目录，已拒绝")));
    }
    Ok(())
}

fn require_regular_file(meta: &Metadata, what: &str) -> Result<()> {
    if meta.file_type().is_symlink() {
        return Err(CoreError::Corrupt(format!("{what}不能是符号链接，已拒绝")));
    }
    if !meta.is_file() {
        return Err(CoreError::Corrupt(format!("{what}不是普通文件，已拒绝")));
    }
    Ok(())
}

fn dir_is_empty(path: &Path) -> Result<bool> {
    Ok(fs::read_dir(path)?.next().is_none())
}

fn read_regular_nofollow(path: &Path) -> Result<Option<Vec<u8>>> {
    let Some(meta) = lstat(path)? else {
        return Ok(None);
    };
    require_regular_file(&meta, "缓存文件")?;
    let mut file = fs::File::open(path)?;
    let opened = file.metadata()?;
    require_regular_file(&opened, "缓存文件")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if opened.dev() != meta.dev() || opened.ino() != meta.ino() {
            return Err(CoreError::Corrupt(
                "缓存文件在读取前发生变化，已拒绝".to_string(),
            ));
        }
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

fn remove_regular_nofollow(path: &Path) -> Result<()> {
    let Some(meta) = lstat(path)? else {
        return Ok(());
    };
    require_regular_file(&meta, "缓存文件")?;
    fs::remove_file(path)?;
    Ok(())
}

fn write_regular_nofollow(dir: &Path, filename: &str, bytes: &[u8]) -> Result<()> {
    let destination = dir.join(filename);
    if let Some(meta) = lstat(&destination)? {
        require_regular_file(&meta, "缓存目标")?;
    }
    let tmp = dir.join(format!("{CACHE_TEMP_PREFIX}{}", new_id("cache")));
    let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let written = (|| -> std::io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()
    })();
    drop(file);
    if let Err(error) = written {
        let _ = fs::remove_file(&tmp);
        return Err(CoreError::Io(error));
    }
    if let Some(meta) = lstat(&destination)?
        && (meta.file_type().is_symlink() || !meta.is_file())
    {
        let _ = fs::remove_file(&tmp);
        require_regular_file(&meta, "缓存目标")?;
    }
    if let Err(error) = fs::rename(&tmp, &destination) {
        let _ = fs::remove_file(&tmp);
        return Err(CoreError::Io(error));
    }
    Ok(())
}

fn validate_marker(own: &Path) -> Result<bool> {
    let marker = own.join(CACHE_OWNER_MARKER);
    let Some(meta) = lstat(&marker)? else {
        return Ok(false);
    };
    require_regular_file(&meta, "缓存归属标记")?;
    let bytes = read_regular_nofollow(&marker)?.unwrap_or_default();
    if bytes != CACHE_OWNER_MAGIC {
        return Err(CoreError::Corrupt(
            "缓存归属标记内容异常，已拒绝".to_string(),
        ));
    }
    Ok(true)
}

fn write_marker(own: &Path) -> Result<()> {
    let marker = own.join(CACHE_OWNER_MARKER);
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker)
    {
        Ok(mut file) => {
            file.write_all(CACHE_OWNER_MAGIC)?;
            file.sync_all()?;
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            if validate_marker(own)? {
                Ok(())
            } else {
                Err(CoreError::Corrupt(
                    "缓存归属标记缺失或异常，已拒绝".to_string(),
                ))
            }
        }
        Err(error) => Err(CoreError::Io(error)),
    }
}

fn ensure_root(root: &Path, create: bool) -> Result<bool> {
    match lstat(root)? {
        Some(meta) => {
            require_real_dir(&meta, "目录缓存根")?;
            Ok(true)
        }
        None => {
            if !create {
                return Ok(false);
            }
            fs::create_dir_all(root)?;
            let meta = lstat(root)?
                .ok_or_else(|| CoreError::Io(std::io::Error::other("目录缓存根未创建")))?;
            require_real_dir(&meta, "目录缓存根")?;
            Ok(true)
        }
    }
}

fn ensure_owned_dir(root: &Path, create: bool) -> Result<bool> {
    if !ensure_root(root, create)? {
        return Ok(false);
    }
    let own = root.join(CACHE_OWNER_DIR);
    match lstat(&own)? {
        Some(meta) => {
            require_real_dir(&meta, "目录缓存专用子目录")?;
            if validate_marker(&own)? {
                return Ok(true);
            }
            if !create {
                return Ok(false);
            }
            if !dir_is_empty(&own)? {
                return Err(CoreError::Corrupt(
                    "缓存专用子目录缺少归属标记，已拒绝使用".to_string(),
                ));
            }
            write_marker(&own)?;
            Ok(true)
        }
        None => {
            if !create {
                return Ok(false);
            }
            match fs::create_dir(&own) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(CoreError::Io(error)),
            }
            let meta = lstat(&own)?
                .ok_or_else(|| CoreError::Io(std::io::Error::other("缓存专用子目录未创建")))?;
            require_real_dir(&meta, "目录缓存专用子目录")?;
            if !validate_marker(&own)? {
                write_marker(&own)?;
            }
            Ok(true)
        }
    }
}

fn ensure_cache_subdir(root: &Path, sub: &str, create: bool) -> Result<Option<PathBuf>> {
    if !ensure_owned_dir(root, create)? {
        return Ok(None);
    }
    let dir = root.join(CACHE_OWNER_DIR).join(sub);
    match lstat(&dir)? {
        Some(meta) => {
            require_real_dir(&meta, "缓存子目录")?;
            Ok(Some(dir))
        }
        None => {
            if !create {
                return Ok(None);
            }
            match fs::create_dir(&dir) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(CoreError::Io(error)),
            }
            let meta = lstat(&dir)?
                .ok_or_else(|| CoreError::Io(std::io::Error::other("缓存子目录未创建")))?;
            require_real_dir(&meta, "缓存子目录")?;
            Ok(Some(dir))
        }
    }
}

fn is_sha256_name(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn is_owned_cache_name(sub: &str, name: &str) -> bool {
    if name.starts_with(CACHE_TEMP_PREFIX) {
        return true;
    }
    match sub {
        CACHE_PAGES_DIR => name.strip_suffix(".json").is_some_and(is_sha256_name),
        CACHE_OBJECTS_DIR => is_sha256_name(name),
        _ => false,
    }
}

fn clear_owned_cache(root: &Path) -> Result<()> {
    let Some(meta) = lstat(root)? else {
        return Ok(());
    };
    require_real_dir(&meta, "目录缓存根")?;
    let own = root.join(CACHE_OWNER_DIR);
    let Some(own_meta) = lstat(&own)? else {
        return Ok(());
    };
    require_real_dir(&own_meta, "目录缓存专用子目录")?;
    if !validate_marker(&own)? {
        if dir_is_empty(&own)? {
            return Ok(());
        }
        return Err(CoreError::Corrupt(
            "缓存专用子目录缺少归属标记，已拒绝清理".to_string(),
        ));
    }

    // 先完整检查待清理子树，遇到任何链接/非常规文件立即拒绝，不先删再报错。
    let mut owned_files = Vec::new();
    let mut owned_dirs = Vec::new();
    for sub in [CACHE_PAGES_DIR, CACHE_OBJECTS_DIR] {
        let dir = own.join(sub);
        let Some(meta) = lstat(&dir)? else {
            continue;
        };
        require_real_dir(&meta, "缓存子目录")?;
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            if meta.file_type().is_symlink() {
                return Err(CoreError::Corrupt(
                    "缓存目录包含符号链接，已拒绝清理".to_string(),
                ));
            }
            if meta.is_dir() {
                continue;
            }
            if !meta.is_file() {
                return Err(CoreError::Corrupt(
                    "缓存目录包含非常规文件，已拒绝清理".to_string(),
                ));
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_owned_cache_name(sub, &name) {
                owned_files.push(path);
            }
        }
        owned_dirs.push(dir);
    }
    for path in owned_files {
        remove_regular_nofollow(&path)?;
    }
    for dir in owned_dirs {
        if dir_is_empty(&dir)? {
            let _ = fs::remove_dir(&dir);
        }
    }
    let remaining: Vec<String> = fs::read_dir(&own)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    if remaining.is_empty() || (remaining.len() == 1 && remaining[0] == CACHE_OWNER_MARKER) {
        remove_regular_nofollow(&own.join(CACHE_OWNER_MARKER))?;
        let _ = fs::remove_dir(&own);
    }
    Ok(())
}

fn parse_cursor(raw: &str, manifest: &CatalogManifest) -> Result<(usize, usize)> {
    let rest = raw
        .strip_prefix(CURSOR_PREFIX)
        .ok_or_else(|| CoreError::Corrupt("轻量目录分页游标非法".to_string()))?;
    let (page_id, offset) = rest
        .rsplit_once(':')
        .ok_or_else(|| CoreError::Corrupt("轻量目录分页游标非法".to_string()))?;
    let offset: usize = offset
        .parse()
        .map_err(|_| CoreError::Corrupt("轻量目录分页游标偏移非法".to_string()))?;
    let index = manifest
        .pages
        .iter()
        .position(|page| page.page_id == page_id)
        .ok_or_else(|| CoreError::Corrupt("轻量目录分页游标已失效，请重新打开目录".to_string()))?;
    Ok((index, offset))
}
