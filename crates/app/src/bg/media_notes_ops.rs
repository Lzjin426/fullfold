//! 后台媒体标注原子操作：读取最新权威条目、合并目标字段并落盘。
//!
//! 所有保存/删除/撤销恢复都只读最新磁盘条目、只写所属媒体字段（图片 `image_notes`
//! 或视频 `video_notes`），绝不从界面可能未加载的空快照整字段覆盖。

use fullfold_core::media_notes::{
    apply_image_notes_patch, apply_image_notes_patch_restoring,
    apply_video_notes_patch, apply_video_notes_patch_restoring, clamp_note_coord,
    new_media_note_id, normalized_video_id,
};
use fullfold_core::{Backend, CoreError, ImageNote, Patch, VideoNote};

use crate::api::{Item, ItemId};
use crate::state::media_notes::{MediaNoteTarget, NoteDraft};
use crate::state::media_notes_queue::{
    DeletedNoteSnapshot, MediaNotesJobOp, MediaNotesOpCapture,
};

fn err(error: CoreError) -> String {
    error.to_string()
}

fn unique_new_id(old_image: &[ImageNote], old_video: &[VideoNote]) -> String {
    loop {
        let candidate = new_media_note_id();
        let used_image = old_image.iter().any(|n| n.id == candidate);
        let used_video = old_video.iter().any(|n| n.id == candidate);
        if !used_image && !used_video {
            return candidate;
        }
    }
}

fn video_matches_slot(note: &VideoNote, video_id: &str) -> bool {
    normalized_video_id(&note.video_id) == video_id
}

fn build_image_save(
    old: &[ImageNote],
    draft: &NoteDraft,
    now: i64,
) -> fullfold_core::Result<Vec<ImageNote>> {
    let mut incoming = old.to_vec();
    if let Some(edit_id) = &draft.edit_id {
        let Some(slot) = incoming.iter_mut().find(|note| &note.id == edit_id) else {
            return Err(CoreError::Unsupported(
                "要编辑的标注已不存在，请重新打开后再试".to_string(),
            ));
        };
        slot.x = clamp_note_coord(draft.x);
        slot.y = clamp_note_coord(draft.y);
        slot.text = draft.text.clone();
        slot.updated_at = now;
    } else {
        let id = unique_new_id(old, &[]);
        incoming.push(ImageNote {
            id,
            x: clamp_note_coord(draft.x),
            y: clamp_note_coord(draft.y),
            text: draft.text.clone(),
            created_at: if draft.created_at > 0 { draft.created_at } else { now },
            updated_at: 0,
        });
    }
    apply_image_notes_patch(old, &incoming)
}

fn build_video_save(
    old_image: &[ImageNote],
    old: &[VideoNote],
    video_id: &str,
    draft: &NoteDraft,
    now: i64,
) -> fullfold_core::Result<Vec<VideoNote>> {
    let mut incoming = old.to_vec();
    if let Some(edit_id) = &draft.edit_id {
        let Some(slot) = incoming
            .iter_mut()
            .find(|note| &note.id == edit_id && video_matches_slot(note, video_id))
        else {
            return Err(CoreError::Unsupported(
                "要编辑的标注已不存在，请重新打开后再试".to_string(),
            ));
        };
        slot.at_ms = draft.at_ms;
        slot.text = draft.text.clone();
        slot.updated_at = now;
    } else {
        let id = unique_new_id(old_image, old);
        incoming.push(VideoNote {
            id,
            video_id: normalized_video_id(video_id),
            at_ms: draft.at_ms,
            text: draft.text.clone(),
            created_at: if draft.created_at > 0 { draft.created_at } else { now },
            updated_at: 0,
        });
    }
    apply_video_notes_patch(old, &incoming)
}

fn build_image_delete(old: &[ImageNote], note_id: &str) -> fullfold_core::Result<Vec<ImageNote>> {
    let incoming: Vec<ImageNote> = old
        .iter()
        .filter(|note| note.id != note_id)
        .cloned()
        .collect();
    apply_image_notes_patch(old, &incoming)
}

fn build_video_delete(
    old: &[VideoNote],
    video_id: &str,
    note_id: &str,
) -> fullfold_core::Result<Vec<VideoNote>> {
    let incoming: Vec<VideoNote> = old
        .iter()
        .filter(|note| !(note.id == note_id && video_matches_slot(note, video_id)))
        .cloned()
        .collect();
    apply_video_notes_patch(old, &incoming)
}

fn build_image_restore(
    old: &[ImageNote],
    image_note: Option<&(usize, ImageNote)>,
) -> fullfold_core::Result<Option<Vec<ImageNote>>> {
    let Some((index, note)) = image_note else {
        return Err(CoreError::Unsupported("缺少要恢复的图片标注".to_string()));
    };
    // 同 ID 已存在（重复撤销/后来编辑）时保留权威现有记录，绝不重复或覆盖。
    if old.iter().any(|existing| existing.id == note.id) {
        return Ok(None);
    }
    let mut incoming = old.to_vec();
    incoming.insert((*index).min(incoming.len()), note.clone());
    apply_image_notes_patch_restoring(old, &incoming, std::slice::from_ref(&note.id)).map(Some)
}

fn build_video_restore(
    old: &[VideoNote],
    video_id: &str,
    video_note: Option<&(usize, VideoNote)>,
) -> fullfold_core::Result<Option<Vec<VideoNote>>> {
    let Some((index, note)) = video_note else {
        return Err(CoreError::Unsupported("缺少要恢复的视频笔记".to_string()));
    };
    if !video_matches_slot(note, video_id) {
        return Err(CoreError::Unsupported("恢复的视频目标不匹配".to_string()));
    }
    if old.iter().any(|existing| existing.id == note.id) {
        return Ok(None);
    }
    let mut incoming = old.to_vec();
    incoming.insert((*index).min(incoming.len()), note.clone());
    apply_video_notes_patch_restoring(old, &incoming, std::slice::from_ref(&note.id)).map(Some)
}

/// 在后台工作线程中执行一笔媒体标注操作；同时返回删除前捕获的权威记录。
/// 保存/恢复的捕获为 `None`；删除返回 `Delete(Some(快照))`，若记录已不在盘上则 `Delete(None)`。
pub(crate) fn run_media_notes_op_with_capture(
    backend: &dyn Backend,
    id: &ItemId,
    op: &MediaNotesJobOp,
) -> std::result::Result<(Item, MediaNotesOpCapture), String> {
    let item = backend.item(id).map_err(err)?;
    let (result, capture) = match op {
        MediaNotesJobOp::Save { target, draft, now } => match target {
            MediaNoteTarget::Image { .. } => {
                let notes = build_image_save(&item.image_notes, draft, *now).map_err(err)?;
                let result = backend
                    .patch(
                        id,
                        &Patch {
                            image_notes: Some(notes),
                            ..Default::default()
                        },
                    )
                    .map_err(err)?;
                (result, MediaNotesOpCapture::None)
            }
            MediaNoteTarget::Video { video_id, .. } => {
                let notes = build_video_save(
                    &item.image_notes,
                    &item.video_notes,
                    video_id,
                    draft,
                    *now,
                )
                .map_err(err)?;
                let result = backend
                    .patch(
                        id,
                        &Patch {
                            video_notes: Some(notes),
                            ..Default::default()
                        },
                    )
                    .map_err(err)?;
                (result, MediaNotesOpCapture::None)
            }
        },
        MediaNotesJobOp::Delete { target, note_id } => match target {
            MediaNoteTarget::Image { .. } => {
                let Some(index) = item.image_notes.iter().position(|n| &n.id == note_id) else {
                    return Ok((item, MediaNotesOpCapture::Delete(None)));
                };
                let snapshot = DeletedNoteSnapshot::Image {
                    index,
                    note: item.image_notes[index].clone(),
                };
                let notes = build_image_delete(&item.image_notes, note_id).map_err(err)?;
                let result = backend
                    .patch(
                        id,
                        &Patch {
                            image_notes: Some(notes),
                            ..Default::default()
                        },
                    )
                    .map_err(err)?;
                (result, MediaNotesOpCapture::Delete(Some(snapshot)))
            }
            MediaNoteTarget::Video { video_id, .. } => {
                let Some(index) = item.video_notes.iter().position(|n| {
                    n.id == *note_id && video_matches_slot(n, video_id)
                }) else {
                    return Ok((item, MediaNotesOpCapture::Delete(None)));
                };
                let snapshot = DeletedNoteSnapshot::Video {
                    index,
                    note: item.video_notes[index].clone(),
                };
                let notes =
                    build_video_delete(&item.video_notes, video_id, note_id).map_err(err)?;
                let result = backend
                    .patch(
                        id,
                        &Patch {
                            video_notes: Some(notes),
                            ..Default::default()
                        },
                    )
                    .map_err(err)?;
                (result, MediaNotesOpCapture::Delete(Some(snapshot)))
            }
        },
        MediaNotesJobOp::Restore {
            target,
            image_note,
            video_note,
        } => match target {
            MediaNoteTarget::Image { .. } => {
                let Some(notes) =
                    build_image_restore(&item.image_notes, image_note.as_ref()).map_err(err)?
                else {
                    return Ok((item, MediaNotesOpCapture::None));
                };
                let restored_ids = image_note
                    .as_ref()
                    .map(|(_, note)| vec![note.id.clone()])
                    .unwrap_or_default();
                let result = backend
                    .patch(
                        id,
                        &Patch {
                            image_notes: Some(notes),
                            restored_image_note_ids: restored_ids,
                            ..Default::default()
                        },
                    )
                    .map_err(err)?;
                (result, MediaNotesOpCapture::None)
            }
            MediaNoteTarget::Video { video_id, .. } => {
                let Some(notes) =
                    build_video_restore(&item.video_notes, video_id, video_note.as_ref())
                        .map_err(err)?
                else {
                    return Ok((item, MediaNotesOpCapture::None));
                };
                let restored_ids = video_note
                    .as_ref()
                    .map(|(_, note)| vec![note.id.clone()])
                    .unwrap_or_default();
                let result = backend
                    .patch(
                        id,
                        &Patch {
                            video_notes: Some(notes),
                            restored_video_note_ids: restored_ids,
                            ..Default::default()
                        },
                    )
                    .map_err(err)?;
                (result, MediaNotesOpCapture::None)
            }
        },
    };
    Ok((result, capture))
}

/// 兼容旧调用：返回操作后的完整条目（丢弃捕获元数据）。
pub(crate) fn run_media_notes_op(
    backend: &dyn Backend,
    id: &ItemId,
    op: &MediaNotesJobOp,
) -> std::result::Result<Item, String> {
    run_media_notes_op_with_capture(backend, id, op).map(|(item, _)| item)
}
