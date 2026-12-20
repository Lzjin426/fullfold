//! Window selection, preview, and cache state.
use crate::*;
use super::dialog_kind::DialogKind;
// ---------- 右键上下文菜单 & 弹窗 ----------
#[derive(Clone)]
pub(crate) enum ContextMenuKind {
    Item(ItemId), ItemMore(ItemId),
    DetailMore, Folder { id: FolderId, name: String }, FolderMore { id: FolderId, name: String },
    Tag(String),
    TrashNav,
    /// Quiet 仓库条目右键：只提供「移除此仓库」（仅移除引用，不删 Quiet 文件）。
    QuietRepo { id: String, name: String, path: String },
    /// Quiet 图库图片：菜单只提供「导入到图库」的目标文件夹选择。
    QuietImage { abs: PathBuf, name: String },
    /// Quiet 图库多选：批量导入所选图片到目标文件夹。
    /// 外部仓库多选：存储当前视图选择键（来源+相对路径，或原目录的 rel）。
    QuietBatch { keys: Vec<String> },
    /// iCloud 照片：只读浏览，仅提供导入到本地图库的目标文件夹选择。
    AppleImage {
        local_id: String,
        name: String,
        is_video: bool,
    },
    /// 阅读器原位视频块右键 / `···` 轻菜单：定位文件 / 重下 / 复制原链 / 删视频仅留封面。
    InlineVideo {
        item_id: ItemId,
        video_id: String,
        is_first_video: bool,
        ready: bool,
        file_path: Option<PathBuf>,
        source_url: Option<String>,
        bytes: u64,
    },
    /// 纯净阅读正文图片：恢复默认宽度。
    ReaderImageWidth { item_id: ItemId, dest: String },
    /// 图库大图（快看/详情）上的媒体标注右键菜单。
    MediaImageNote { item_id: ItemId, x: f32, y: f32 },
}
#[derive(Clone)]
pub(crate) struct ContextMenu {
    pub kind: ContextMenuKind,
    pub pos: Point<Pixels>,
}
pub(crate) struct DialogState {
    pub kind: DialogKind,
    pub input: Option<Entity<InputState>>,
    pub _sub: Option<Subscription>,
    /// 观察 InputState 实体本身：逐键、IME、程序化 set_value 都会通知，
    /// 用于实时刷新清空按钮、禁用态与内联报错。
    pub _observe: Option<Subscription>,
    pub input_focused: bool,
    /// IME 组合态下按下的 Esc/Enter 已由 InputState 消费；键事件层只清标记，
    /// 不再关窗或提交，避免选词时误关弹窗/误建文件夹。
    pub ime_key_consumed: Rc<Cell<bool>>,
    pub anim: Spring,
    pub closing: bool,
    pub busy: bool,
    pub error: Option<String>,
}
pub(crate) struct UndoTrash {
    pub ids: Vec<ItemId>,
}
/// 可撤销的批量状态变更：记录每项改动前的状态，撤销时逐组回滚。
pub(crate) struct UndoStatus {
    pub entries: Vec<(ItemId, ItemStatus)>,
}
/// 多步撤销条目（Cmd/Ctrl+Z 后进先出）：删除进回收站或批量状态变更。
#[derive(Clone, PartialEq)]
pub(crate) enum UndoAction {
    Trash { ids: Vec<ItemId> },
    Status { entries: Vec<(ItemId, ItemStatus)> },
    /// 删除/修改标注前的整组快照：顶部「撤回」与 Cmd/Ctrl+Z 共用。
    HighlightsRestore {
        item_id: ItemId,
        highlights: Vec<Highlight>,
    },
    /// 撤销删除的一条媒体标注：绑定资料库代次与目标，按权威最新列表只恢复被删 ID。
    MediaNotesRestore {
        library_generation: u64,
        item_id: ItemId,
        target: crate::state::media_notes::MediaNoteTarget,
        image_note: Option<(usize, ImageNote)>,
        video_note: Option<(usize, VideoNote)>,
    },
    /// 新建空文件夹撤回（同库且仍空无子目录）。
    CreatedFolder { id: String, name: String, library_root: PathBuf },
    /// 标签浮层提交撤回（同库 + 每条实际增/删差集）。
    TagsRestore { library_root: PathBuf, entries: Vec<(ItemId, Vec<String>, Vec<String>)> },
    /// 外部图片本地标签批次撤回（仅在同库、同图片且非在途时按逆序执行）。
    ExternalTagsRestore { library_root: PathBuf, key: crate::state::quiet_external_tags::ExternalTagKey, ops: Vec<(String, bool)> },
}

/// 撤销栈上限：保留最近 20 步，足够覆盖日常整理节奏。
pub(crate) const UNDO_STACK_MAX: usize = 20;

/// 批量删除确认阈值：一次删 ≥5 项或含带文字批注的高亮时先确认。
pub(crate) const BATCH_DELETE_CONFIRM_MIN: usize = 5;

/// 删除是否需要轻量确认（纯函数，便于单测）。
pub(crate) fn delete_needs_confirm(count: usize, has_noted_highlights: bool) -> bool {
    count >= BATCH_DELETE_CONFIRM_MIN || has_noted_highlights
}

/// 销毁类操作涉及的条目类型汇总（用于「文章 / 视频 / 图片的本地文件将永久删除」）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PurgeSummary {
    pub articles: usize,
    pub videos: usize,
    pub images: usize,
}

impl PurgeSummary {
    pub(crate) fn total(&self) -> usize {
        self.articles + self.videos + self.images
    }

    /// 按真实条目类型拼一句话；一个都不知道时给通用句（绝不再一律写「原图文件」）。
    pub(crate) fn permanent_delete_copy(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.articles > 0 {
            parts.push(crate::i18n::tf("文章 {} 篇", &[("0", format!("{}", self.articles))]));
        }
        if self.videos > 0 {
            parts.push(crate::i18n::tf("视频 {} 个", &[("0", format!("{}", self.videos))]));
        }
        if self.images > 0 {
            parts.push(crate::i18n::tf("图片 {} 张", &[("0", format!("{}", self.images))]));
        }
        match parts.len() {
            0 => crate::i18n::t("回收站里的文章、视频与图片的本地文件将被永久删除，无法恢复。").to_string(),
            1 => crate::i18n::tf("所选{}的本地文件将被永久删除，无法恢复。", &[("0", format!("{}", parts[0]))]),
            _ => crate::i18n::tf("所选{}的本地文件将被永久删除，无法恢复。", &[("0", format!("{}", parts.join("、")))]),
        }
    }
}

/// 按条目类型累计销毁汇总（未知条目不计入，避免虚报）。
pub(crate) fn purge_summary_of<'a>(
    items: impl IntoIterator<Item = &'a ItemSummary>,
) -> PurgeSummary {
    let mut out = PurgeSummary::default();
    for item in items {
        match item.kind {
            ItemKind::Article => out.articles += 1,
            ItemKind::Video => out.videos += 1,
            _ => out.images += 1,
        }
    }
    out
}

// ---------- 子状态 ----------

pub(crate) enum EditInput {
    Single(Entity<InputState>),
    Multi(Entity<TextareaState>),
}

pub(crate) struct Editing {
    pub field: EditField,
    pub input: EditInput,
    /// 开始编辑时绑定的条目：切卡片 / 切空间 / 换库后提交仍然写回这里，绝不丢字。
    pub target_item_id: ItemId,
    /// 开始编辑时的选中集合（标签编辑按它批量写回）。
    pub target_ids: Vec<ItemId>,
    pub _sub: Subscription,
}

/// 编辑提交计划：把输入值落到「开始编辑时绑定的目标」，与当前界面选中无关。
pub(crate) enum EditCommit {
    Patch { id: ItemId, patch: Patch },
    PatchMany { ids: Vec<ItemId>, patch: Patch },
    Skip,
}

/// 纯函数提交计划（便于单测锁定「切卡片不丢字」的写回目标）。
pub(crate) fn edit_commit_plan(
    field: EditField,
    value: &str,
    target_item_id: &ItemId,
    target_ids: &[ItemId],
) -> EditCommit {
    match field {
        EditField::Tag => {
            let tag = value.trim();
            if tag.is_empty() {
                return EditCommit::Skip;
            }
            let patch = Patch {
                add_tags: vec![tag.to_string()],
                ..Default::default()
            };
            if target_ids.len() > 1 {
                EditCommit::PatchMany {
                    ids: target_ids.to_vec(),
                    patch,
                }
            } else {
                EditCommit::Patch {
                    id: target_ids
                        .first()
                        .cloned()
                        .unwrap_or_else(|| target_item_id.clone()),
                    patch,
                }
            }
        }
        EditField::Title | EditField::Note | EditField::SourceUrl => {
            let patch = match field {
                EditField::Title => Patch {
                    title: Some(value.to_string()),
                    ..Default::default()
                },
                EditField::Note => Patch {
                    note: Some(value.to_string()),
                    ..Default::default()
                },
                EditField::SourceUrl => Patch {
                    source_url: Some(value.to_string()),
                    ..Default::default()
                },
                EditField::Tag => unreachable!(),
            };
            EditCommit::Patch {
                id: target_item_id.clone(),
                patch,
            }
        }
    }
}

#[cfg(test)]
mod editing_tests {
    use super::{delete_needs_confirm, edit_commit_plan, EditCommit, EditField};

    #[test]
    fn delete_confirmation_gate() {
        // 少量普通删除直接进回收站；≥5 项或带文字批注的高亮先确认。
        assert!(!delete_needs_confirm(0, false));
        assert!(!delete_needs_confirm(1, false));
        assert!(!delete_needs_confirm(4, false));
        assert!(delete_needs_confirm(5, false));
        assert!(delete_needs_confirm(12, false));
        assert!(delete_needs_confirm(1, true));
    }

    #[test]
    fn note_commit_targets_bound_item_not_current_card() {
        // 用户开始编辑 A 的备注后切到 B：提交仍必须写回 A。
        let bound = "item-a".to_string();
        match edit_commit_plan(EditField::Note, "一条重要备注", &bound, &[bound.clone()]) {
            EditCommit::Patch { id, patch } => {
                assert_eq!(id, "item-a");
                assert_eq!(patch.note.as_deref(), Some("一条重要备注"));
                assert!(patch.title.is_none());
            }
            _ => panic!("备注编辑应产生单条 Patch"),
        }
    }

    #[test]
    fn title_and_source_url_use_bound_item() {
        let bound = "item-a".to_string();
        match edit_commit_plan(EditField::Title, "新标题", &bound, &[]) {
            EditCommit::Patch { id, patch } => {
                assert_eq!(id, "item-a");
                assert_eq!(patch.title.as_deref(), Some("新标题"));
            }
            _ => panic!("标题编辑应产生单条 Patch"),
        }
        match edit_commit_plan(EditField::SourceUrl, "https://example.com", &bound, &[]) {
            EditCommit::Patch { id, patch } => {
                assert_eq!(id, "item-a");
                assert_eq!(patch.source_url.as_deref(), Some("https://example.com"));
            }
            _ => panic!("链接编辑应产生单条 Patch"),
        }
    }

    #[test]
    fn tag_commit_uses_browse_time_selection() {
        let ids = vec!["a".to_string(), "b".to_string()];
        match edit_commit_plan(EditField::Tag, " 灵感 ", &"a".to_string(), &ids) {
            EditCommit::PatchMany { ids, patch } => {
                assert_eq!(ids, vec!["a".to_string(), "b".to_string()]);
                assert_eq!(patch.add_tags, vec!["灵感".to_string()]);
            }
            _ => panic!("多选加标签应走 PatchMany"),
        }
        assert!(matches!(
            edit_commit_plan(EditField::Tag, "   ", &"a".to_string(), &ids),
            EditCommit::Skip
        ));
    }
}

/// 预览层级：空格快看 / 内嵌详情。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreviewMode {
    QuickLook,
    Detail,
}

/// 预览内容来源：主图库条目，或 Quiet 只读仓库的平铺图片序列。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PreviewSource {
    #[default]
    Gallery,
    Quiet,
}

/// 预览里的图片尺寸来源：主图库有原始像素宽高；Quiet 图片头部解析不到时按 1:1 兜底。
pub(crate) fn quiet_preview_dims(image: &fullfold_core::quiet_gallery::QuietImage) -> (f32, f32) {
    if image.width > 0 && image.height > 0 {
        (image.width as f32, image.height as f32)
    } else {
        (1000.0, 1000.0)
    }
}

/// 预览原图的加载态：真实文件缺失时给兜底卡，示范库直接给色卡，绝不无限等待。
#[derive(Clone, Debug)]
pub(crate) enum PreviewAssetState {
    /// 原图（或动图首帧）就绪。`underlay` 是图库网格的 512 缩略图：原图纹理还在解码时
    /// 先由它占住主图区域（放大显示），解码出第一帧后原图无缝盖上去，
    /// 避免点开大图后先露一段灰底。
    Ready {
        path: PathBuf,
        underlay: Option<PathBuf>,
    },
    Loading,
    Missing(String),
    Placeholder,
}
/// 首帧垫底的缩略图：与主图路径不同才需要垫底（主图本身就是缩略图时跳过）。
pub(crate) fn preview_underlay(path: &std::path::Path, thumb: Option<PathBuf>) -> Option<PathBuf> {
    thumb.filter(|thumb| thumb != path)
}

/// 透明敏感格式（PNG/WebP/动图等）不常驻缩略图底垫，避免原图就绪后透出模糊底；
/// 仅 JPEG/BMP 这类确认不透明的格式保留解码前底垫（P2-1）。
pub(crate) fn underlay_visible(path: &std::path::Path, underlay: Option<PathBuf>) -> Option<PathBuf> {
    let underlay = underlay?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(ext.as_str(), "jpg" | "jpeg" | "bmp" | "jfif").then_some(underlay)
}

/// 预览缺图时的「定位文件」目标：图库条目或 Quiet 绝对路径。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PreviewReveal {
    Item(ItemId),
    Path(PathBuf),
}

/// 检查器数据是否可以跳过重载：仅当单选同一项且 `sel_item` 已是该项时。
/// 快看开/切都会重选当前项，无条件清空 `sel_item` 会让信息栏整块
/// 塌成「加载中…」再重建，表现为预览闪烁、面板跳动。
pub(crate) fn selection_already_loaded(selection: &[ItemId], sel_item_id: Option<&str>, target: &str) -> bool {
    selection.len() == 1 && selection[0] == target && sel_item_id == Some(target)
}

/// 灯箱关闭/切图时是否可以立刻释放图片资源：信息栏正展示同一路径时不能释放，
/// 否则纹理被 drop 后下一帧整图重新解码，预览闪烁；改由图片缓存 LRU 淘汰回收。
pub(crate) fn preview_release_allowed(
    inspector_preview: Option<&std::path::Path>,
    released: &std::path::Path,
) -> bool {
    inspector_preview != Some(released)
}

/// 操作完成后信息栏是否会重新展示这一项：`overlay_mode_after` 是本次操作完成后的
/// 预览层模式（关闭详情/灯箱后为 None），且检查器命中的仍是同一项。
/// 释放判定必须按操作完成后的状态计算，否则详情关闭时会把即将重新展示的纹理 drop 掉。
pub(crate) fn inspector_shows_after_action(
    overlay_mode_after: Option<PreviewMode>,
    action_item: &str,
    sel_item_id: Option<&str>,
) -> bool {
    crate::ui::inspector::show_inspector_preview(overlay_mode_after) && sel_item_id == Some(action_item)
}

/// 灯箱内切图（仅 QuickLook）是否保留检查器旧内容：先保留到新条目回包再替换
/// （stale-while-revalidate），避免每切一张都塌成「加载中…」；其余场景照旧先清空。
pub(crate) fn selection_keeps_stale_content(overlay_mode: Option<PreviewMode>) -> bool {
    matches!(overlay_mode, Some(PreviewMode::QuickLook))
}

pub(crate) struct PreviewState {
    pub mode: PreviewMode,
    /// 内容来源：主图库条目或 Quiet 只读仓库图片。
    pub source: PreviewSource,
    pub index: usize,
    /// 当前预览条目的稳定 ID；列表刷新后按 ID 找回新下标。
    pub item_id: Option<ItemId>,
    /// 统一图片查看器状态（缩放/平移/拖拽/手势与实测视口）。
    pub viewer: crate::ui::image_viewer::ImageViewerState,
    /// 底部胶片条滚轮/触控板累积节流状态。
    pub filmstrip: crate::ui::detail_view::FilmstripScrollState,
    pub anim: Tween, pub closing: bool, pub last_switch_at: Option<web_time::Instant>,
    pub origin_rect: Option<crate::overlay_pos::Rect>, pub origin_item_key: Option<String>,
    pub switch_x: Tween, pub switch_alpha: Tween, pub prev_asset: Option<(PathBuf, Tween)>,
    pub quicklook_glass: crate::quicklook_glass::ImageGlassState,
    /// Eagle 预览最终读取点的实时校验缓存（按索索引/根/相对路径复用，切图即重新校验）。
    pub preview_quiet_guard: Option<PreviewQuietGuard>,
}

/// 一次 Eagle 预览目标的核心原图校验结果（仅在当前预览索引与路径匹配时复用）。
#[derive(Clone)]
pub(crate) struct PreviewQuietGuard {
    pub index: usize, pub root: PathBuf,
    pub rel: String, pub result: std::result::Result<PathBuf, String>,
}

/// 单图灯箱的宿主：阅读器正文图片挂在文章条目与呈现方式上，切文章或切换呈现后立即作废。
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum ImagePreviewAnchor {
    /// 阅读器正文图片（纯净 / 快照共用）。
    Reader {
        item_id: ItemId,
        mode: ui::reader_pane::ReaderViewMode,
    },
    /// 旧版文章阅读叠层（`self.reader`）正文图片。
    ReaderOverlay { item_id: ItemId },
}

/// 单图灯箱状态（点图打开；缩放/拖动/Esc 关闭；不做上一张/下一张）。
pub(crate) struct ImagePreview {
    /// 打开时所在的宿主；宿主失效后灯箱立即关闭。
    pub anchor: ImagePreviewAnchor,
    /// 正文配图在文章内的规范化目标（仅纯净阅读 / 网页快照的正文图片记录）。
    pub adopt_dest: Option<String>,
    /// 本地原始图片（动图原件，或静态图 / 动图首帧回退）。
    pub path: PathBuf,
    pub fallback: Option<PathBuf>,
    /// 打开时读出的原始像素宽高；SVG 等解不出尺寸时按适配框等比展示。
    pub img_size: Option<(f32, f32)>,
    /// 统一图片查看器状态（缩放/平移/拖拽/手势与实测视口）。
    pub viewer: crate::ui::image_viewer::ImageViewerState,
    pub anim: Tween,
    pub closing: bool,
}

/// 灯箱图片的原始像素尺寸；SVG / 解码失败返回 None（由渲染层按适配框兜底）。
pub(crate) fn preview_pixel_size(path: &std::path::Path) -> Option<(f32, f32)> {
    image::image_dimensions(path)
        .ok()
        .map(|(w, h)| (w as f32, h as f32))
        .filter(|(w, h)| *w >= 1.0 && *h >= 1.0)
}

/// 删除预览中的第 `removed` 项后，预览应停在哪一项（返回删除后的下标；`None` = 无可看项）。
///
/// 优先顺延到下一条可预览素材（列表整体前移一位），没有则回退上一条。
/// `previewable` 与 `items` 等长：只有图片参与全屏预览。
pub(crate) fn preview_target_after_removal(removed: usize, previewable: &[bool]) -> Option<usize> {
    if removed >= previewable.len() {
        return None;
    }
    if let Some(next) = (removed + 1..previewable.len()).find(|i| previewable[*i]) {
        return Some(next - 1);
    }
    (0..removed).rev().find(|i| previewable[*i])
}

/// 原图请求闸门：已缓存/正在取/已失败都不再发后台任务。
pub(crate) fn original_needs_request(cached: bool, pending: bool, failed: bool) -> bool {
    !cached && !pending && !failed
}

/// 列表刷新后找回预览项：优先按稳定 ID；原项被移除时按删除顺延规则落到相邻可预览项。
pub(crate) fn preview_index_after_refresh(
    old_index: usize,
    old_id: Option<&str>,
    old_previewable: &[bool],
    new_ids: &[ItemId],
    new_previewable: &[bool],
) -> Option<usize> {
    if let Some(id) = old_id {
        if let Some(ix) = new_ids.iter().position(|new_id| new_id == id) {
            return Some(ix);
        }
    } else if old_index < new_ids.len() && new_previewable.get(old_index).copied().unwrap_or(false) {
        return Some(old_index);
    }
    let target = preview_target_after_removal(old_index, old_previewable)?;
    if target >= new_ids.len() {
        return None;
    }
    if new_previewable.get(target).copied().unwrap_or(false) {
        return Some(target);
    }
    (target..new_ids.len())
        .find(|ix| new_previewable.get(*ix).copied().unwrap_or(false))
        .or_else(|| {
            (0..target)
                .rev()
                .find(|ix| new_previewable.get(*ix).copied().unwrap_or(false))
        })
}

/// 阅读页叠层状态：文章元数据 + 正文加载。
pub(crate) struct ReaderState {
    pub id: ItemId,
    pub title: String,
    pub author: Option<String>,
    pub published_at: Option<String>,
    pub source_url: Option<String>,
    pub reading_min: u32,
    /// 条目目录（正文图片相对此目录解析）。
    pub dir: Option<PathBuf>,
    pub cover: Option<PathBuf>,
    pub markdown: Option<String>,
    pub image_overrides: Option<HashMap<String, PathBuf>>, // 旧叠层正文图片预处理映射（动图静态首帧/大图副本）；None 表示尚未预处理
    pub error: Option<String>,
    pub anim: Tween,
    pub closing: bool,
}
/// 文章卡用的轻量元数据缓存条目。
#[derive(Clone)]
pub(crate) struct ArticleMeta {
    pub author: Option<String>,
    pub published_at: Option<String>,
    pub reading_min: u32,
    pub source_url: Option<String>,
    pub cover: Option<PathBuf>,
    pub dir: Option<PathBuf>,
}

pub(crate) struct ImportAnim {
    pub progress: f32,
    pub target: f32,
    /// 与后台导入共享的取消旗标（每张图之间检查）。
    pub cancel: Arc<std::sync::atomic::AtomicBool>,
    pub started_at: Instant,
    pub done: usize,
    pub total: usize,
    /// 用户已点取消，等待后台确认。
    pub cancelling: bool,
}

/// 批量导入进度浮卡出现时机（纯函数）：文件数 ≥3 或已耗时 >600ms 才打扰。
pub(crate) fn import_card_due(total: usize, started: Instant, now: Instant) -> bool {
    total >= 3 || now.saturating_duration_since(started) > std::time::Duration::from_millis(600)
}

#[cfg(test)]
mod import_tests {
    use super::import_card_due;
    use std::time::Duration;

    #[test]
    fn import_card_waits_for_three_files_or_600ms() {
        let now = web_time::Instant::now();
        assert!(!import_card_due(0, now, now));
        assert!(!import_card_due(2, now, now));
        assert!(import_card_due(3, now, now));
        let later = now + Duration::from_millis(601);
        assert!(import_card_due(1, now, later));
        let before = now + Duration::from_millis(599);
        assert!(!import_card_due(2, now, before));
    }
}

pub(crate) struct Welcome {
    pub anim: Spring,
    pub closing: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub can_cancel: bool,
    /// `true` 显示「新建资料库」视图，`false` 显示「切换资料库」列表视图（与 v9 `.libCore` 对齐）。
    pub mode_new: bool,
    /// 本次打开是否来自「新建/默认位置」路径；用于区分首次建库与打开已有库。
    pub created_new: bool,
    /// 非 `None` 时卡片切换为浏览器扩展安装与连接引导。
    pub ext_guide: Option<crate::ui::onboarding_guide::ExtensionGuideState>,
    /// 「新建资料库」表单名称输入框（首次进入新建态时延迟创建，默认 `Fullfold`）。
    pub name_input: Option<gpui_kit::Entity<gpui_kit::component::input::InputState>>,
    pub name_sub: Option<gpui_kit::Subscription>,
    pub name_text: String,
    pub name_dirty: bool,
    /// 「新建资料库」选中的父目录（`None` 时默认回落 `documents_dir()`）。
    pub parent_dir: Option<std::path::PathBuf>,
    pub place_menu_open: bool,
    pub show_full_path: bool,
}

/// 网页版单帧最多发起的新缩略图加载数：快滚跨过几十张图时，浏览器主线程每帧
/// 只解码少量新图，其余卡片保持骨架并延到后续帧，避免解码洪峰卡死标签页。
pub(crate) const WEB_THUMB_LOADS_PER_FRAME: usize = 3;

#[cfg(target_family = "wasm")]
pub(crate) const THUMB_LOADS_PER_FRAME: usize = WEB_THUMB_LOADS_PER_FRAME;
/// 桌面端不限制：本地解码走后台执行器，原有并发行为保持不变。
#[cfg(not(target_family = "wasm"))]
pub(crate) const THUMB_LOADS_PER_FRAME: usize = usize::MAX;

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
}

const THUMB_CAP_512: usize = 1000;
const THUMB_CAP_1024: usize = 48;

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

// ---------- 应用主状态 ----------

/// 视频下载的界面态：进度只靠后台消息推送，界面不做任何轮询。
pub(crate) struct VideoDlUi {
    /// 与后台下载共享的取消旗标。
    pub cancel: Arc<std::sync::atomic::AtomicBool>,
    pub downloaded: u64,
    pub total: Option<u64>,
    /// 实时下载速度（字节/秒）；刚开始或无法计算时为 `None`。
    pub speed_bps: Option<u64>,
    /// `"resolve"` / `"download"` / `"finalize"` / `"retry"`。
    pub phase: &'static str,
    /// 用户已点取消，等待后台确认。
    pub cancelling: bool,
    /// 下载完成后若用户仍停留在该条目，自动就地开播。
    pub auto_play: bool,
}

impl VideoDlUi {
    /// 0–100 的整数百分比；总量未知时为 `None`。
    pub(crate) fn percent(&self) -> Option<u64> {
        self.total
            .filter(|total| *total > 0)
            .map(|total| (self.downloaded.saturating_mul(100) / total).min(100))
    }
}

/// 设置页「视频下载引擎」单次安装的界面态。
pub(crate) struct VideoEngineInstallUi {
    pub tool: fullfold_core::video::EngineTool,
    /// `download` / `verify` / `extract` / `retry`。
    pub stage: &'static str,
    pub downloaded: u64,
    pub total: Option<u64>,
    /// 与后台安装共享的取消旗标。
    pub cancel: Arc<std::sync::atomic::AtomicBool>,
    /// 用户已点取消，等待后台确认。
    pub cancelling: bool,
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
}

#[cfg(test)]
#[path = "../../tests/unit/thumb_frame_gate_tests.rs"]
mod thumb_frame_gate_tests;
