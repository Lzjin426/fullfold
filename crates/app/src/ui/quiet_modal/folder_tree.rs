//! 导出弹窗存放目录的层级树构建（Quiet 与 Obsidian 共用）。
//!
//! - 按父子层级排序并给出每层缩进深度，每行只展示当前目录名；
//! - 有子目录的节点提供折叠/展开状态（默认展开顶层，深层可点击展开）；
//! - 搜索命中时保留并展开完整祖先链，确保子目录的父级上下文清晰可辨。

use std::collections::{HashMap, HashSet};

use crate::quiet_cli::QuietFolder;

/// 每层目录缩进像素（对齐主稿目录树层级：顶层 20 → 孙级 38）。
pub(crate) const FOLDER_TREE_INDENT: f32 = 18.0;
/// 库根目录行的左内边距。
pub(crate) const FOLDER_TREE_ROOT_INDENT: f32 = 8.0;
/// 顶层子目录行的左内边距（相对库根再缩进一层）。
pub(crate) const FOLDER_TREE_BASE_INDENT: f32 = 20.0;
/// 默认展开到第几层（0 = 顶层节点默认展开，其直接子目录可见）。
const DEFAULT_EXPANDED_DEPTH: usize = 0;

/// 目录树输入项：稳定选择值 + 展示名 + 相对路径分段。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FolderTreeItem {
    pub key: String,
    pub name: String,
    pub segments: Vec<String>,
}

/// 树展开后的一行可见目录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FolderTreeRow {
    pub key: String,
    pub name: String,
    pub depth: usize,
    pub has_children: bool,
    pub expanded: bool,
    pub parent_path: String,
    /// 搜索态下是否真正命中关键词（祖先上下文行为 false）。
    pub matched: bool,
}

/// Quiet 目录列表 → 树输入项（去掉 `<lib>/` 前缀分段，key 保留原选择路径）。
/// 若上游只返回叶子目录，会补齐缺失的祖先链条目以维持树形上下文。
pub(crate) fn quiet_folder_tree_items(folders: &[QuietFolder], lib: &str) -> Vec<FolderTreeItem> {
    let prefix = format!("{lib}/");
    let mut out: Vec<FolderTreeItem> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for f in folders {
        let has_lib_prefix = f.path.starts_with(&prefix);
        let rel = f.path.strip_prefix(&prefix).unwrap_or(&f.path);
        let segments = split_segments(rel);
        if segments.is_empty() {
            continue;
        }
        let name = if f.title.trim().is_empty() {
            segments.last().cloned().unwrap_or_default()
        } else {
            f.title.clone()
        };
        if seen.insert(f.path.clone()) {
            out.push(FolderTreeItem {
                key: f.path.clone(),
                name,
                segments: segments.clone(),
            });
        }
        for depth in 1..segments.len() {
            let rel_prefix = segments[..depth].join("/");
            let key = if has_lib_prefix {
                format!("{lib}/{rel_prefix}")
            } else {
                rel_prefix.clone()
            };
            if seen.insert(key.clone()) {
                out.push(FolderTreeItem {
                    key,
                    name: segments[depth - 1].clone(),
                    segments: segments[..depth].to_vec(),
                });
            }
        }
    }
    out
}

/// Obsidian 目录列表（库内相对路径）→ 树输入项，统一 `/` 分隔；
/// 同样自动补齐缺失祖先，保证搜索与折叠都有完整父级链。
pub(crate) fn obsidian_folder_tree_items(folders: &[String]) -> Vec<FolderTreeItem> {
    let mut out: Vec<FolderTreeItem> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for raw in folders {
        let normalized = raw.replace('\\', "/");
        let segments = split_segments(&normalized);
        if segments.is_empty() {
            continue;
        }
        if seen.insert(normalized.clone()) {
            out.push(FolderTreeItem {
                key: normalized,
                name: segments.last().cloned().unwrap_or_default(),
                segments: segments.clone(),
            });
        }
        for depth in 1..segments.len() {
            let key = segments[..depth].join("/");
            if seen.insert(key.clone()) {
                out.push(FolderTreeItem {
                    key,
                    name: segments[depth - 1].clone(),
                    segments: segments[..depth].to_vec(),
                });
            }
        }
    }
    out
}

fn split_segments(path: &str) -> Vec<String> {
    path.split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn segment_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

/// 按父子层级排序：父目录总在其子目录之前，兄弟目录大小写不敏感排序。
fn sort_tree_items(items: &mut [FolderTreeItem]) {
    items.sort_by(|a, b| {
        for (sa, sb) in a.segments.iter().zip(b.segments.iter()) {
            let ord = segment_cmp(sa, sb);
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        }
        a.segments
            .len()
            .cmp(&b.segments.len())
            .then_with(|| a.key.cmp(&b.key))
    });
}

fn default_expanded_at(depth: usize) -> bool {
    depth <= DEFAULT_EXPANDED_DEPTH
}

fn has_children_map(items: &[FolderTreeItem]) -> HashSet<Vec<String>> {
    let mut parents = HashSet::new();
    for item in items {
        if item.segments.len() > 1 {
            parents.insert(item.segments[..item.segments.len() - 1].to_vec());
        }
    }
    parents
}

fn effective_expanded(
    item: &FolderTreeItem,
    has_children: bool,
    toggled: &HashSet<String>,
    search_active: bool,
) -> bool {
    if !has_children {
        return false;
    }
    if search_active {
        return true;
    }
    let depth = item.segments.len().saturating_sub(1);
    default_expanded_at(depth) != toggled.contains(&item.key)
}

/// 构建当前可见的层级树行；`toggled` 记录用户手动翻转过默认展开态的节点 key。
pub(crate) fn build_folder_tree_rows(
    items: &[FolderTreeItem],
    query: &str,
    toggled: &HashSet<String>,
) -> Vec<FolderTreeRow> {
    let mut items = items.to_vec();
    sort_tree_items(&mut items);
    // 同一路径重复返回时只保留第一项，避免树中出现重复行。
    let mut seen = HashSet::new();
    items.retain(|item| seen.insert(item.segments.clone()));
    if items.is_empty() {
        return Vec::new();
    }

    let parent_paths = has_children_map(&items);
    let mut by_segments: HashMap<Vec<String>, usize> = HashMap::new();
    for (ix, item) in items.iter().enumerate() {
        by_segments.entry(item.segments.clone()).or_insert(ix);
    }

    let q = query.trim().to_lowercase();
    let search_active = !q.is_empty();
    let mut kept: HashSet<Vec<String>> = HashSet::new();
    let mut matched: HashSet<Vec<String>> = HashSet::new();
    if search_active {
        for item in &items {
            let name = item.name.to_lowercase();
            let full = item.segments.join("/").to_lowercase();
            if name.contains(&q) || full.contains(&q) {
                // 命中项及其所有祖先链全部保留，父级上下文一目了然。
                for depth in 1..=item.segments.len() {
                    kept.insert(item.segments[..depth].to_vec());
                }
                matched.insert(item.segments.clone());
            }
        }
    }

    let mut rows = Vec::new();
    for item in &items {
        if search_active && !kept.contains(&item.segments) {
            continue;
        }
        let depth = item.segments.len().saturating_sub(1);
        // 任一祖先折叠时，当前节点不可见。
        if !search_active {
            let hidden = (1..item.segments.len()).any(|prefix_len| {
                let prefix = &item.segments[..prefix_len];
                let Some(&anc_ix) = by_segments.get(prefix) else {
                    return false;
                };
                let ancestor = &items[anc_ix];
                let anc_children = parent_paths.contains(&ancestor.segments);
                anc_children
                    && !effective_expanded(ancestor, anc_children, toggled, false)
            });
            if hidden {
                continue;
            }
        }
        let has_children = parent_paths.contains(&item.segments);
        let expanded = effective_expanded(item, has_children, toggled, search_active);
        rows.push(FolderTreeRow {
            key: item.key.clone(),
            name: item.name.clone(),
            depth,
            has_children,
            expanded,
            parent_path: item.segments[..depth].join("/"),
            matched: !search_active || matched.contains(&item.segments),
        });
    }
    rows
}

/// 点击折叠/展开箭头：翻转节点的展开态（首次点击即不对称地展开/折叠）。
pub(crate) fn toggle_folder_node(toggled: &mut HashSet<String>, key: &str) {
    if !toggled.remove(key) {
        toggled.insert(key.to_string());
    }
}

/// 行的左缩进像素。
pub(crate) fn folder_row_indent(depth: usize) -> f32 {
    FOLDER_TREE_BASE_INDENT + depth as f32 * FOLDER_TREE_INDENT
}
