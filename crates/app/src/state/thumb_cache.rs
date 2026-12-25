//! 图库缩略图内存缓存与单帧加载闸门：按条目 / 尺寸保存派生缩略图路径，
//! 清缓存与换库推进代际以丢弃迟到后台回包。

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;

use fullfold_core::ItemId;

/// 缩略图单帧加载闸门（纯逻辑，便于单测）：
/// 命中缓存永远放行且不占配额；未命中时每帧最多 `quota` 个，超出的记 `deferred`，
/// 由渲染结束处再要一帧，下一帧继续按可见卡片加载。
#[derive(Default)]
pub(crate) struct ThumbFrameGate {
    started: usize,
    pub(crate) deferred: bool,
}

impl ThumbFrameGate {
    pub(crate) fn reset(&mut self) {
        self.started = 0;
        self.deferred = false;
    }

    /// 返回本帧是否允许发起这次加载。`cache_hit` 直接放行且不计配额。
    pub(crate) fn admit(&mut self, cache_hit: bool, quota: usize) -> bool {
        if cache_hit {
            return true;
        }
        if self.started < quota {
            self.started += 1;
            return true;
        }
        self.deferred = true;
        false
    }
}

#[derive(Default)]
pub(crate) struct ThumbCache {
    entries: HashMap<(ItemId, u32), PathBuf>,
    order: HashMap<u32, VecDeque<ItemId>>,
    pub(crate) pending: HashSet<(ItemId, u32)>,
    pub(crate) failed: HashSet<(ItemId, u32)>,
    /// 单帧新缩略图配额；桌面端配额为 `usize::MAX`，行为与旧版完全一致。
    pub(crate) gate: ThumbFrameGate,
    /// 缩略图代际：换库后递增，迟到旧请求回包据此丢弃，避免写回旧路径。
    generation: u64,
}

/// 512 缩略图路径表上限：大库滚动后切空间回来不能把可见卡片路径挤出内存表。
/// 路径字符串很小（约 100 字节），20k 条仅占数 MB，远低于解码位图预算红线。
const THUMB_CAP_512: usize = 20_000;
const THUMB_CAP_1024: usize = 48;

/// 缩略图路径索引目录（位于 `cache/thumbs/` 下）：由后台在生成成功后写入
/// `<item_id>-<px>.path`，记录带版本的可验证元数据（库 ID、条目 ID、px、最终缩略图文件名、
/// 源文件相对路径 + 大小 + mtime）。界面命中前逐项校验并 `is_file`，失效/损坏/跨库/越界
/// 直接拒绝并清理，回退正常缩略图请求；整目录可随 `thumbs/` 删除重建。
pub(crate) const THUMB_HINT_DIR: &str = ".by-item";
/// v4：旧 v3 索引对旧版宽横图文章封面曾登记普通 `v2-...-512.jpg`，命中后会让
/// `card_cover` 永不触发；升级头版本让旧 v3 索引一律拒绝并首次显示时按需重建一次
/// （`.by-item` 为可删重建缓存，不触碰用户原件与普通缩略图）。
const THUMB_HINT_HEADER: &str = "ff-thumb-hint-v4";
const THUMB_HINT_MAX: usize = 20_000;
const THUMB_HINT_PRUNE_EVERY: usize = 512;
const THUMB_HINT_SCAN_MAX: usize = 32_000;
const THUMB_HINT_SIZES: [u32; 4] = [128, 256, 512, 1024];
static HINT_WRITES: AtomicUsize = AtomicUsize::new(0);

/// 资料库缩略图缓存目录：`<meta>/cache/thumbs`。
pub(crate) fn thumbs_cache_dir(root: &Path) -> PathBuf {
    fullfold_core::meta_dir(root).join("cache").join("thumbs")
}

fn safe_hint_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn thumb_hint_path(thumbs_dir: &Path, id: &str, px: u32) -> Option<PathBuf> {
    safe_hint_id(id).then(|| {
        thumbs_dir
            .join(THUMB_HINT_DIR)
            .join(format!("{id}-{px}.path"))
    })
}

fn file_mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// 源文件相对库根的 `/` 分隔路径；含 `..`/非 UTF-8 或越界时拒绝。
fn relative_source_string(root: &Path, source: &Path) -> Option<String> {
    let relative = source.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_str()?.to_string()),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// 把已验证的相对路径还原为库内绝对路径（拒绝绝对路径、父目录与空段）。
fn source_path_from_relative(root: &Path, relative: &str) -> Option<PathBuf> {
    if relative.is_empty() || relative.contains('\\') || relative.contains(':') {
        return None;
    }
    let mut path = root.to_path_buf();
    for part in relative.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        path.push(part);
    }
    Some(path)
}

/// 校验最终缓存文件名确实是 core 对当前条目/尺寸产出的新版名字：
/// 普通缩略图为 `v2-<key>-<mtime>-<norm_px>.jpg|png`；
/// 文章卡片封面为 `v2-<key>-<mtime>-card2-1024.jpg|png`，只允许登记在 512 请求槽位
/// （旧 `-card512` 不在 decode 接受范围，旧 hint 会自动失效重建）；
/// 返回 `(文件名内的源 mtime, 是否为文章卡片封面)` 供与源文件当前 mtime 交叉校验。
fn hint_target(file: &str, id: &str, px: u32) -> Option<(i64, bool)> {
    let parsed = fullfold_core::thumb_names::decode(file)?;
    let norm = fullfold_core::thumb_names::normalize_px(px);
    if parsed.card_crop {
        if px != fullfold_core::thumb_names::CARD_REQUEST_PX {
            return None;
        }
    } else if parsed.px != norm {
        return None;
    }
    let vid_key = format!("vid-{id}");
    let valid_key = parsed.key == vid_key
        || (parsed.key.len() == 64
            && parsed
                .key
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    if !valid_key {
        return None;
    }
    Some((parsed.mtime, parsed.card_crop))
}

/// 从展示源文件向上找到所属条目目录（含 `item.json` 的最近祖先）。
#[cfg(not(target_family = "wasm"))]
fn enclosing_item_dir(library_root: &Path, source: &Path) -> Option<PathBuf> {
    let mut dir = source.parent()?;
    while dir.starts_with(library_root) && dir != library_root {
        if dir.join("item.json").is_file() {
            return Some(dir.to_path_buf());
        }
        dir = dir.parent()?;
    }
    None
}

/// 该展示源是否属于「带封面的文章」：512 槽位的普通缩略图索引不得登记或命中这类条目，
/// 否则 `card_cover` 会被跳过、旧 512 缩略图永久占位（B1）。`item.json` 损坏时不误判。
#[cfg(not(target_family = "wasm"))]
fn source_is_article_cover(library_root: &Path, source: &Path) -> bool {
    enclosing_item_dir(library_root, source)
        .and_then(|dir| fullfold_core::item_dir_is_article_cover(&dir))
        == Some(true)
}

#[cfg(target_family = "wasm")]
fn source_is_article_cover(_library_root: &Path, _source: &Path) -> bool {
    false
}

struct ThumbHintRecord {
    library_id: String,
    item_id: String,
    px: u32,
    file: String,
    source_rel: String,
    source_mtime_ms: i64,
    source_len: u64,
}

fn parse_thumb_hint(raw: &str) -> Option<ThumbHintRecord> {
    let mut lines = raw.lines();
    if lines.next()? != THUMB_HINT_HEADER {
        return None;
    }
    let mut library_id = None;
    let mut item_id = None;
    let mut px = None;
    let mut file = None;
    let mut source_rel = None;
    let mut source_mtime_ms = None;
    let mut source_len = None;
    for line in lines {
        let (key, value) = line.split_once('=')?;
        match key {
            "lib" => {
                if library_id.replace(value.to_string()).is_some() || value.is_empty() {
                    return None;
                }
            }
            "item" => {
                if item_id.replace(value.to_string()).is_some() {
                    return None;
                }
            }
            "px" => {
                if px.replace(value.parse::<u32>().ok()?).is_some() {
                    return None;
                }
            }
            "file" => {
                if file.replace(value.to_string()).is_some() {
                    return None;
                }
            }
            "src" => {
                if source_rel.replace(value.to_string()).is_some() {
                    return None;
                }
            }
            "mtime" => {
                if source_mtime_ms.replace(value.parse::<i64>().ok()?).is_some() {
                    return None;
                }
            }
            "len" => {
                if source_len.replace(value.parse::<u64>().ok()?).is_some() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some(ThumbHintRecord {
        library_id: library_id?,
        item_id: item_id?,
        px: px?,
        file: file?,
        source_rel: source_rel?,
        source_mtime_ms: source_mtime_ms?,
        source_len: source_len?,
    })
}

/// 后台生成/取回缩略图后登记带源文件身份的路径索引；非法/越界/缺源文件时不写。
pub(crate) fn write_thumb_hint(
    final_path: &Path,
    library_root: &Path,
    library_id: &str,
    id: &str,
    px: u32,
    source_path: &Path,
) {
    if library_id.is_empty() || library_id.contains(['\n', '\r']) {
        return;
    }
    let expected_thumbs = thumbs_cache_dir(library_root);
    if final_path.parent() != Some(expected_thumbs.as_path()) {
        return;
    }
    let Some(file_name) = final_path.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    let Some((target_mtime, card_crop)) = hint_target(file_name, id, px) else {
        return;
    };
    let Some(source_rel) = relative_source_string(library_root, source_path) else {
        return;
    };
    if source_rel.contains(['\n', '\r']) {
        return;
    }
    if px == fullfold_core::thumb_names::CARD_REQUEST_PX
        && !card_crop
        && source_is_article_cover(library_root, source_path)
    {
        return;
    }
    let Ok(source_meta) = std::fs::metadata(source_path) else {
        return;
    };
    if !source_meta.is_file() || file_mtime_ms(&source_meta) != target_mtime {
        return;
    }
    let thumbs_dir = expected_thumbs;
    let Some(hint) = thumb_hint_path(&thumbs_dir, id, px) else {
        return;
    };
    let content = format!(
        "{THUMB_HINT_HEADER}\nlib={library_id}\nitem={id}\npx={px}\nfile={file_name}\nsrc={source_rel}\nmtime={}\nlen={}\n",
        file_mtime_ms(&source_meta),
        source_meta.len()
    );
    if std::fs::read_to_string(&hint).ok().as_deref() == Some(content.as_str()) {
        return;
    }
    if let Some(parent) = hint.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&hint, content);
    if HINT_WRITES.fetch_add(1, Ordering::Relaxed) % THUMB_HINT_PRUNE_EVERY == 0 {
        prune_thumb_hints(&thumbs_dir, THUMB_HINT_MAX);
    }
}

/// 直接解析路径索引并逐项校验（版本/库/条目/px/文件名结构/源文件身份/target is_file）。
/// 任何一项不匹配都拒绝并清掉坏索引，调用方回退正常缩略图请求。
pub(crate) fn resolve_thumb_hint(
    thumbs_dir: &Path,
    library_root: &Path,
    library_id: &str,
    id: &str,
    px: u32,
) -> Option<PathBuf> {
    let hint = thumb_hint_path(thumbs_dir, id, px)?;
    let reject = |hint: &Path| {
        let _ = std::fs::remove_file(hint);
        None
    };
    let Ok(raw) = std::fs::read_to_string(&hint) else {
        return reject(&hint);
    };
    let Some(record) = parse_thumb_hint(&raw) else {
        return reject(&hint);
    };
    if record.library_id != library_id
        || record.item_id != id
        || record.px != px
    {
        return reject(&hint);
    }
    let Some((target_mtime, card_crop)) = hint_target(&record.file, id, px) else {
        return reject(&hint);
    };
    if target_mtime != record.source_mtime_ms {
        return reject(&hint);
    }
    let Some(source) = source_path_from_relative(library_root, &record.source_rel) else {
        return reject(&hint);
    };
    let Ok(source_meta) = std::fs::metadata(&source) else {
        return reject(&hint);
    };
    if !source_meta.is_file()
        || source_meta.len() != record.source_len
        || file_mtime_ms(&source_meta) != record.source_mtime_ms
    {
        return reject(&hint);
    }
    if px == fullfold_core::thumb_names::CARD_REQUEST_PX
        && !card_crop
        && source_is_article_cover(library_root, &source)
    {
        return reject(&hint);
    }
    let path = thumbs_dir.join(&record.file);
    if !path.is_file() {
        return reject(&hint);
    }
    Some(path)
}

/// 条目失效（重抓/换封面/视频下载/删除）时清掉该条目所有尺寸的路径索引（含 128px）。
pub(crate) fn remove_thumb_hints(thumbs_dir: &Path, id: &str) {
    if !safe_hint_id(id) {
        return;
    }
    for px in THUMB_HINT_SIZES {
        if let Some(hint) = thumb_hint_path(thumbs_dir, id, px) {
            let _ = std::fs::remove_file(hint);
        }
    }
    let dir = thumbs_dir.join(THUMB_HINT_DIR);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let prefix = format!("{id}-");
    for (index, entry) in entries.flatten().enumerate() {
        if index >= THUMB_HINT_SCAN_MAX {
            break;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let matches_size_key = name
            .strip_prefix(&prefix)
            .and_then(|rest| rest.strip_suffix(".path"))
            .is_some_and(|px| !px.is_empty() && px.bytes().all(|b| b.is_ascii_digit()));
        if matches_size_key {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// 换库时清掉旧库全部路径索引（有界：整个 `.by-item` 目录可随缓存删除重建）。
pub(crate) fn clear_thumb_hints(thumbs_dir: &Path) {
    let _ = std::fs::remove_dir_all(thumbs_dir.join(THUMB_HINT_DIR));
}

/// 有界清理路径索引目录：按 mtime 淘汰最旧条目，保证条数不超过 `max_entries`。
pub(crate) fn prune_thumb_hints(thumbs_dir: &Path, max_entries: usize) {
    let dir = thumbs_dir.join(THUMB_HINT_DIR);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for (index, entry) in entries.flatten().enumerate() {
        if index >= THUMB_HINT_SCAN_MAX {
            break;
        }
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("path") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        files.push((meta.modified().unwrap_or(UNIX_EPOCH), path));
    }
    if files.len() <= max_entries {
        return;
    }
    files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let excess = files.len() - max_entries;
    for (_, path) in files.into_iter().take(excess) {
        let _ = std::fs::remove_file(path);
    }
}

/// 该路径是否是 Gallery 网格共用规格（512 普通缩略图或文章卡封面）的新版缓存文件（jpg/png 均可）。
pub(crate) fn is_gallery_grid_thumb_path(path: &Path, thumbs_dir: &Path) -> bool {
    path.parent() == Some(thumbs_dir)
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(fullfold_core::thumb_names::decode)
            .is_some_and(|parsed| parsed.px == 512 || parsed.card_crop)
}

/// 释放队列过滤：与 Gallery 网格共享/正在保留区里的路径一律跳过，交给 LRU 自然回收。
pub(crate) fn filter_gallery_shared_release_paths(
    paths: Vec<PathBuf>,
    protected: &std::collections::VecDeque<PathBuf>,
    thumbs_dir: Option<&Path>,
) -> Vec<PathBuf> {
    paths
        .into_iter()
        .filter(|path| {
            !protected.iter().any(|item| item == path)
                && !thumbs_dir.is_some_and(|dir| is_gallery_grid_thumb_path(path, dir))
        })
        .collect()
}

/// 保守的「可能为动图」扩展名路由提示；真实动静以 `media_sniff` 嗅探为准，禁止据此直连原件。
pub(crate) fn is_animated_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "gif" | "webp" | "apng" | "avif"
    )
}

/// Quiet 静态预览是否需要后台转成静态 JPEG：动图与 GPUI 不一定能直接解码的格式都走缩略图。
pub(crate) fn quiet_needs_static_thumb(ext: &str) -> bool {
    let ext = ext.to_ascii_lowercase();
    is_animated_ext(&ext) || !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "svg" | "bmp")
}

impl ThumbCache {
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.pending.clear();
        self.failed.clear();
        self.gate.reset();
        self.generation = self.generation.wrapping_add(1);
    }

    /// 当前缩略图代际：随后台请求发出，回包时校验。
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// 接收后台缩略图结果前校验代际与在途登记：换库后的迟到旧回包直接丢弃。
    pub(crate) fn accept_result(&mut self, id: &str, px: u32, generation: u64) -> bool {
        if generation != self.generation {
            return false;
        }
        self.pending.contains(&(id.to_string(), px))
    }

    pub(crate) fn get(&mut self, id: &str, px: u32) -> Option<PathBuf> {
        let key = (id.to_string(), px);
        let path = self.entries.get(&key).cloned()?;
        if let Some(q) = self.order.get_mut(&px) {
            if let Some(pos) = q.iter().position(|x| x == id) {
                q.remove(pos);
            }
            q.push_back(id.to_string());
        }
        Some(path)
    }

    /// 只读查询、不刷新 LRU 顺序：供「能否释放」判定使用，避免副作用把条目触热。
    pub(crate) fn peek(&self, id: &str, px: u32) -> Option<PathBuf> {
        self.entries.get(&(id.to_string(), px)).cloned()
    }

    pub(crate) fn insert(&mut self, id: String, px: u32, path: PathBuf) {
        let key = (id.clone(), px);
        self.entries.insert(key, path);
        self.pending.remove(&(id.clone(), px));
        let q = self.order.entry(px).or_default();
        // 同一 (id, px) 重复写入时先去重，避免顺序表残留重复项导致误淘汰。
        if let Some(pos) = q.iter().position(|entry| entry == &id) {
            q.remove(pos);
        }
        q.push_back(id.clone());
        let cap = if px >= 1024 {
            THUMB_CAP_1024
        } else {
            THUMB_CAP_512
        };
        while q.len() > cap {
            if let Some(old) = q.pop_front() {
                self.entries.remove(&(old, px));
            }
        }
    }

    pub(crate) fn mark_failed(&mut self, id: &str, px: u32) {
        self.pending.remove(&(id.to_string(), px));
        self.failed.insert((id.to_string(), px));
    }

    pub(crate) fn failed(&self, id: &str, px: u32) -> bool {
        self.failed.contains(&(id.to_string(), px))
    }

    /// 当前内存路径表中属于某条目的全部尺寸路径（封面失效时同步清理保护/回访键）。
    pub(crate) fn paths_for_item(&self, id: &str) -> Vec<PathBuf> {
        self.entries
            .iter()
            .filter(|((entry_id, _), _)| entry_id == id)
            .map(|(_, path)| path.clone())
            .collect()
    }

    /// 条目封面变了（如视频下载后补抽首帧）：清掉该条目所有尺寸的缓存与负缓存，
    /// 下一帧按新封面重新取缩略图。
    pub(crate) fn evict_item(&mut self, id: &str) {
        self.entries.retain(|(entry_id, _), _| entry_id != id);
        for order in self.order.values_mut() {
            while let Some(pos) = order.iter().position(|entry_id| entry_id == id) {
                order.remove(pos);
            }
        }
        self.pending.retain(|(entry_id, _)| entry_id != id);
        self.failed.retain(|(entry_id, _)| entry_id != id);
    }
}

#[cfg(test)]
mod tests {
    use super::ThumbCache;
    use std::path::PathBuf;

    #[test]
    fn evict_item_clears_all_sizes_entries_failed_and_pending() {
        let mut cache = ThumbCache::default();
        cache.insert("cap_a".to_string(), 256, PathBuf::from("/tmp/a256.jpg"));
        cache.insert("cap_a".to_string(), 512, PathBuf::from("/tmp/a512.jpg"));
        cache.mark_failed("cap_a", 1024);
        cache.pending.insert(("cap_a".to_string(), 128));
        cache.insert("cap_b".to_string(), 512, PathBuf::from("/tmp/b512.jpg"));
        cache.mark_failed("cap_b", 256);

        // 下载补出首帧封面后：动态改写的条目缓存必须整体驱逐。
        cache.evict_item("cap_a");

        assert!(cache.peek("cap_a", 256).is_none(), "旧缩略图必须清掉");
        assert!(cache.peek("cap_a", 512).is_none());
        assert!(!cache.failed("cap_a", 1024), "负缓存必须驱逐");
        assert!(!cache.failed("cap_a", 256));
        assert!(!cache.pending.contains(&("cap_a".to_string(), 128)));
        assert!(
            cache.order.values().all(|order| !order.contains(&"cap_a".to_string())),
            "LRU 顺序表不得残留被驱逐条目"
        );

        // 其它条目不受影响。
        assert_eq!(cache.peek("cap_b", 512), Some(PathBuf::from("/tmp/b512.jpg")));
        assert!(cache.failed("cap_b", 256));
    }

    #[test]
    fn clear_discards_paths_failures_pending_and_rejects_old_generation() {
        let mut cache = ThumbCache::default();
        cache.insert("cap_a".to_string(), 512, PathBuf::from("/tmp/old-a.jpg"));
        cache.mark_failed("cap_b", 256);
        cache.pending.insert(("cap_c".to_string(), 512));
        let before = cache.generation();

        cache.clear();

        assert!(cache.peek("cap_a", 512).is_none(), "旧缩略图路径必须清空");
        assert!(!cache.failed("cap_b", 256), "旧失败状态必须清空");
        assert!(!cache.pending.contains(&("cap_c".to_string(), 512)));
        assert_eq!(cache.generation(), before.wrapping_add(1), "清理必须推进代际");
        assert!(
            !cache.accept_result("cap_c", 512, before),
            "清理前发出的迟到回包必须按旧代际丢弃"
        );
        assert!(
            !cache.accept_result("cap_c", 512, cache.generation()),
            "清理后不在途的条目也不得接收结果"
        );

        // 清理后重新发起的请求可正常接收并写入新路径。
        cache.pending.insert(("cap_d".to_string(), 512));
        let current_gen = cache.generation();
        assert!(cache.accept_result("cap_d", 512, current_gen));
        cache.insert("cap_d".to_string(), 512, PathBuf::from("/tmp/new-d.jpg"));
        assert_eq!(cache.peek("cap_d", 512), Some(PathBuf::from("/tmp/new-d.jpg")));
    }
}

#[cfg(test)]
#[path = "../../tests/unit/thumb_frame_gate_tests.rs"]
mod thumb_frame_gate_tests;

#[cfg(test)]
#[path = "../../tests/unit/thumb_hint_tests.rs"]
mod thumb_hint_tests;
