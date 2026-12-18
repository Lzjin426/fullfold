//! 媒体标注（图片坐标标注、视频时间线笔记）的校验、合并与 ID 生成。
//!
//! 旧 `item.json` 缺省字段按空列表读取；读取路径绝不截断/改写历史数据。
//! 800 字与 200 条上限只约束新增或修改的输入：历史超限记录在原样保留的前提下，
//! 允许删除清理，修改后的文字必须重新满足上限，新增记录不得挤掉任何旧记录。

use std::collections::{HashMap, HashSet};

use crate::api::{CoreError, ImageNote, Result, VideoNote};

/// 单条图片标注/视频笔记允许的最大字符数。
pub const MEDIA_NOTE_MAX_CHARS: usize = 800;
/// 每个条目最多保留的图片标注或视频笔记条数。
pub const MEDIA_NOTES_MAX: usize = 200;
/// 旧单槽视频条目的默认视频 ID。
pub const VIDEO_NOTE_DEFAULT_VIDEO_ID: &str = "v0";

/// 把图片归一化坐标限制在有效范围；非有限值退回中心。
pub fn clamp_note_coord(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.01, 0.99)
    } else {
        0.5
    }
}

/// 仅去掉首尾空白，绝不按上限截断用户输入。
pub fn clean_note_text(text: &str) -> String {
    text.trim().to_string()
}

/// 按最终会保存的文字统计字符数（Unicode 标量，中文一字计一）。
pub fn note_char_count(text: &str) -> usize {
    text.trim().chars().count()
}

/// 新输入不符合约束的原因（供 UI 显示计数/内联错误，核心层同样强制校验）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoteTextIssue {
    /// 去空白后为空。
    Empty,
    /// 超过 [`MEDIA_NOTE_MAX_CHARS`] 字。
    TooLong {
        /// 当前字符数。
        count: usize,
    },
}

/// 校验一段新输入文字；历史未改动记录不调用此函数。
pub fn note_text_issue(text: &str) -> Option<NoteTextIssue> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Some(NoteTextIssue::Empty);
    }
    let count = trimmed.chars().count();
    (count > MEDIA_NOTE_MAX_CHARS).then_some(NoteTextIssue::TooLong { count })
}

/// 校验并返回可保存的清理后文字（只 trim，绝不截断）。
pub fn validate_note_text(text: &str) -> Result<String> {
    match note_text_issue(text) {
        None => Ok(clean_note_text(text)),
        Some(NoteTextIssue::Empty) => Err(CoreError::Unsupported("标注内容不能为空".to_string())),
        Some(NoteTextIssue::TooLong { count }) => Err(CoreError::Unsupported(format!(
            "标注不能超过 {MEDIA_NOTE_MAX_CHARS} 字（当前 {count} 字）"
        ))),
    }
}

/// 视频槽位规范化：空值按默认 `v0`。
pub fn normalized_video_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        VIDEO_NOTE_DEFAULT_VIDEO_ID.to_string()
    } else {
        trimmed.to_string()
    }
}

/// 生成稳定标注 ID（`mn_...`）。
#[cfg(not(target_family = "wasm"))]
pub fn new_media_note_id() -> String {
    crate::util::new_id("mn")
}

/// wasm 演示没有系统时钟依赖：同进程单调计数即可保证不重复。
#[cfg(target_family = "wasm")]
pub fn new_media_note_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("mn_w{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn unique_note_id(raw: &str, used: &mut HashSet<String>) -> String {
    let trimmed = raw.trim();
    if !trimmed.is_empty() && used.insert(trimmed.to_string()) {
        return trimmed.to_string();
    }
    loop {
        let generated = new_media_note_id();
        if used.insert(generated.clone()) {
            return generated;
        }
    }
}

fn too_many_notes() -> CoreError {
    CoreError::Unsupported(format!(
        "每个条目最多保存 {MEDIA_NOTES_MAX} 条标注，请先删除不需要的标注"
    ))
}

fn note_text_unchanged(old: Option<&ImageNote>, new: &ImageNote) -> bool {
    old.is_some_and(|old| old == new)
}

fn note_video_unchanged(old: Option<&VideoNote>, new: &VideoNote) -> bool {
    old.is_some_and(|old| old == new)
}

/// 把一次图片标注列表写入应用到现有历史数据上。
///
/// - 与旧记录完全一致的条目原样保留（即使历史超过 800 字或旧列表超过 200 条）；
/// - 变更记录只 trim 文字、校验 800 字上限并修正坐标，保留原 ID/创建时间；
/// - 新记录校验非空与 800 字上限，自动补齐/去重 ID；
/// - 只要结果条数超过 200 就拒绝新增，绝不靠截断旧记录容纳新输入；
/// - 历史超限列表允许纯删除清理（不触发新增限制）。
pub fn apply_image_notes_patch(old: &[ImageNote], incoming: &[ImageNote]) -> Result<Vec<ImageNote>> {
    apply_image_notes_patch_restoring(old, incoming, &[])
}

/// [`apply_image_notes_patch`] 的撤销恢复版本：`restored_ids` 中的 ID 视为被删历史原记录插回，
/// 原样保留文字/坐标/创建时间，不计入新增条数上限（仍拒绝空 ID 与已有同 ID 副本）。
pub fn apply_image_notes_patch_restoring(
    old: &[ImageNote],
    incoming: &[ImageNote],
    restored_ids: &[String],
) -> Result<Vec<ImageNote>> {
    let restored: HashSet<&str> = restored_ids.iter().map(String::as_str).collect();
    let mut used_old = vec![false; old.len()];
    let mut old_ids: HashMap<&str, Vec<usize>> = HashMap::new();
    for (ix, note) in old.iter().enumerate() {
        if !note.id.trim().is_empty() {
            old_ids.entry(note.id.as_str()).or_default().push(ix);
        }
    }
    let mut used_ids: HashSet<String> = old.iter().map(|n| n.id.clone()).collect();
    let mut out: Vec<ImageNote> = Vec::with_capacity(incoming.len());
    let mut additions = 0usize;
    for note in incoming {
        // 1) 完全一致的旧记录：原样保留，绝不改写历史超限内容。
        if let Some((ix, _)) = old
            .iter()
            .enumerate()
            .find(|(ix, existing)| !used_old[*ix] && note_text_unchanged(Some(*existing), note))
        {
            used_old[ix] = true;
            out.push(old[ix].clone());
            continue;
        }
        // 2) 同 ID 旧记录被修改：只允许符合新输入上限的清理/编辑。
        let same_id_ix = if note.id.trim().is_empty() {
            None
        } else {
            old_ids
                .get(note.id.as_str())
                .and_then(|indices| indices.iter().copied().find(|ix| !used_old[*ix]))
        };
        if let Some(ix) = same_id_ix {
            used_old[ix] = true;
            let text = validate_note_text(&note.text)?;
            let id = if out.iter().any(|n| n.id == note.id) {
                unique_note_id(&note.id, &mut used_ids)
            } else {
                used_ids.insert(note.id.clone());
                note.id.clone()
            };
            out.push(ImageNote {
                id,
                x: clamp_note_coord(note.x),
                y: clamp_note_coord(note.y),
                text,
                created_at: old[ix].created_at,
                updated_at: note.updated_at,
            });
            continue;
        }
        // 3) 撤销恢复的历史原记录：原样插回，不按新输入截断/限条数；禁止空 ID 或重复 ID。
        if restored.contains(note.id.as_str()) {
            if note.id.trim().is_empty() || out.iter().any(|existing| existing.id == note.id) {
                return Err(CoreError::Unsupported(
                    "恢复的标注 ID 为空或已存在".to_string(),
                ));
            }
            used_ids.insert(note.id.clone());
            out.push(note.clone());
            continue;
        }
        // 4) 新增：一律校验上限，并在最终条数超限时拒绝（不挤掉旧记录）。
        let text = validate_note_text(&note.text)?;
        additions += 1;
        let id = unique_note_id(&note.id, &mut used_ids);
        out.push(ImageNote {
            id,
            x: clamp_note_coord(note.x),
            y: clamp_note_coord(note.y),
            text,
            created_at: note.created_at,
            updated_at: note.updated_at,
        });
    }
    if additions > 0 && out.len() > MEDIA_NOTES_MAX {
        return Err(too_many_notes());
    }
    Ok(out)
}

/// 把一次视频笔记列表写入应用到现有历史数据上；规则同 [`apply_image_notes_patch`]，
/// 结果按 `(video_id, at_ms, created_at, id)` 稳定排序且绝不截断。
pub fn apply_video_notes_patch(old: &[VideoNote], incoming: &[VideoNote]) -> Result<Vec<VideoNote>> {
    apply_video_notes_patch_restoring(old, incoming, &[])
}

/// [`apply_video_notes_patch`] 的撤销恢复版本：规则同图片恢复版本，结果仍稳定排序。
pub fn apply_video_notes_patch_restoring(
    old: &[VideoNote],
    incoming: &[VideoNote],
    restored_ids: &[String],
) -> Result<Vec<VideoNote>> {
    let restored: HashSet<&str> = restored_ids.iter().map(String::as_str).collect();
    let mut used_old = vec![false; old.len()];
    let mut old_ids: HashMap<&str, Vec<usize>> = HashMap::new();
    for (ix, note) in old.iter().enumerate() {
        if !note.id.trim().is_empty() {
            old_ids.entry(note.id.as_str()).or_default().push(ix);
        }
    }
    let mut used_ids: HashSet<String> = old.iter().map(|n| n.id.clone()).collect();
    let mut out: Vec<VideoNote> = Vec::with_capacity(incoming.len());
    let mut additions = 0usize;
    for note in incoming {
        if let Some((ix, _)) = old
            .iter()
            .enumerate()
            .find(|(ix, existing)| !used_old[*ix] && note_video_unchanged(Some(*existing), note))
        {
            used_old[ix] = true;
            out.push(old[ix].clone());
            continue;
        }
        let same_id_ix = if note.id.trim().is_empty() {
            None
        } else {
            old_ids
                .get(note.id.as_str())
                .and_then(|indices| indices.iter().copied().find(|ix| !used_old[*ix]))
        };
        if let Some(ix) = same_id_ix {
            used_old[ix] = true;
            let text = validate_note_text(&note.text)?;
            let id = if out.iter().any(|n| n.id == note.id) {
                unique_note_id(&note.id, &mut used_ids)
            } else {
                used_ids.insert(note.id.clone());
                note.id.clone()
            };
            out.push(VideoNote {
                id,
                video_id: normalized_video_id(&note.video_id),
                at_ms: note.at_ms,
                text,
                created_at: old[ix].created_at,
                updated_at: note.updated_at,
            });
            continue;
        }
        if restored.contains(note.id.as_str()) {
            if note.id.trim().is_empty() || out.iter().any(|existing| existing.id == note.id) {
                return Err(CoreError::Unsupported(
                    "恢复的标注 ID 为空或已存在".to_string(),
                ));
            }
            used_ids.insert(note.id.clone());
            out.push(note.clone());
            continue;
        }
        let text = validate_note_text(&note.text)?;
        additions += 1;
        let id = unique_note_id(&note.id, &mut used_ids);
        out.push(VideoNote {
            id,
            video_id: normalized_video_id(&note.video_id),
            at_ms: note.at_ms,
            text,
            created_at: note.created_at,
            updated_at: note.updated_at,
        });
    }
    if additions > 0 && out.len() > MEDIA_NOTES_MAX {
        return Err(too_many_notes());
    }
    out.sort_by(|a, b| {
        (
            normalized_video_id(&a.video_id),
            a.at_ms,
            a.created_at,
            a.id.as_str(),
        )
            .cmp(&(
                normalized_video_id(&b.video_id),
                b.at_ms,
                b.created_at,
                b.id.as_str(),
            ))
    });
    Ok(out)
}

/// 兼容旧调用的规范化助手：仅清理显式传入的新列表，不截断到 800 字/200 条。
/// 读取历史 `item.json` 与核心写入路径不得使用它替代应用校验。
pub fn normalize_image_notes(notes: &[ImageNote]) -> Vec<ImageNote> {
    let mut used = HashSet::new();
    notes
        .iter()
        .filter_map(|note| {
            let text = clean_note_text(&note.text);
            if text.is_empty() {
                return None;
            }
            Some(ImageNote {
                id: unique_note_id(&note.id, &mut used),
                x: clamp_note_coord(note.x),
                y: clamp_note_coord(note.y),
                text,
                created_at: note.created_at,
                updated_at: note.updated_at,
            })
        })
        .collect()
}

/// 兼容旧调用的规范化助手：不截断到 800 字/200 条，不丢弃历史超限内容。
pub fn normalize_video_notes(notes: &[VideoNote]) -> Vec<VideoNote> {
    let mut used = HashSet::new();
    let mut out: Vec<VideoNote> = notes
        .iter()
        .filter_map(|note| {
            let text = clean_note_text(&note.text);
            if text.is_empty() {
                return None;
            }
            Some(VideoNote {
                id: unique_note_id(&note.id, &mut used),
                video_id: normalized_video_id(&note.video_id),
                at_ms: note.at_ms,
                text,
                created_at: note.created_at,
                updated_at: note.updated_at,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        (
            normalized_video_id(&a.video_id),
            a.at_ms,
            a.created_at,
            a.id.as_str(),
        )
            .cmp(&(
                normalized_video_id(&b.video_id),
                b.at_ms,
                b.created_at,
                b.id.as_str(),
            ))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(id: &str, text: &str) -> ImageNote {
        ImageNote {
            id: id.into(),
            x: 0.5,
            y: 0.5,
            text: text.into(),
            created_at: 1,
            updated_at: 0,
        }
    }

    #[test]
    fn text_validation_never_truncates() {
        assert_eq!(note_char_count(&"字".repeat(800)), 800);
        assert_eq!(validate_note_text(&format!("  {}  ", "字".repeat(800))).unwrap().chars().count(), 800);
        assert_eq!(note_text_issue(&"字".repeat(801)), Some(NoteTextIssue::TooLong { count: 801 }));
        assert_eq!(note_text_issue("   "), Some(NoteTextIssue::Empty));
    }

    #[test]
    fn image_patch_preserves_history_and_rejects_additions_over_limit() {
        let old: Vec<ImageNote> = (0..200).map(|i| img(&format!("n{i}"), "旧")).collect();
        let mut incoming = old.clone();
        incoming.push(img("new", "新增"));
        assert!(apply_image_notes_patch(&old, &incoming).is_err());

        let mut huge = vec![img("huge", &"a".repeat(900))];
        huge.extend((1..205).map(|i| img(&format!("n{i}"), "旧")));
        assert_eq!(apply_image_notes_patch(&huge, &huge).unwrap(), huge, "历史原样读取/保留");
        let mut cleaned = huge.clone();
        cleaned.retain(|n| n.id != "n1");
        assert_eq!(apply_image_notes_patch(&huge, &cleaned).unwrap().len(), 204);
    }

    #[test]
    fn video_early_insert_keeps_all_and_sorts() {
        let old: Vec<VideoNote> = (0..200)
            .map(|i| VideoNote {
                id: format!("v{i}"),
                video_id: "v0".into(),
                at_ms: (i as u64 + 1) * 1000,
                text: "旧".into(),
                created_at: 1,
                updated_at: 0,
            })
            .collect();
        let mut incoming = old.clone();
        incoming.push(VideoNote {
            id: "early".into(),
            video_id: "v0".into(),
            at_ms: 0,
            text: "零点".into(),
            created_at: 2,
            updated_at: 0,
        });
        assert!(apply_video_notes_patch(&old, &incoming).is_err());
        let mut under = old[..199].to_vec();
        under.push(VideoNote {
            id: "early".into(),
            video_id: "v0".into(),
            at_ms: 0,
            text: "零点".into(),
            created_at: 2,
            updated_at: 0,
        });
        let applied = apply_video_notes_patch(&old[..199], &under).unwrap();
        assert_eq!(applied.len(), 200);
        assert_eq!(applied[0].id, "early");
        assert_eq!(applied[0].at_ms, 0);
    }
}
