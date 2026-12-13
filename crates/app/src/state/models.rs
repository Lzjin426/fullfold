//! Window selection, preview, and cache state.

use crate::*;

// ---------- 右键上下文菜单 & 弹窗 ----------

#[derive(Clone)]
pub(crate) enum ContextMenuKind {
    Item(ItemId),
    Folder { id: FolderId, name: String },
    Tag(String),
    TrashNav,
    /// 侧栏「文件夹 +」菜单：新建文件夹 / 导入 Quiet 仓库…。
    FolderAdd,
    /// Quiet 仓库条目右键：只提供「移除此仓库」（仅移除引用，不删 Quiet 文件）。
    QuietRepo { id: String, name: String, path: String },
    /// Quiet 图库图片：菜单只提供「导入到图库」的目标文件夹选择。
    QuietImage { abs: PathBuf, name: String },
    /// Quiet 图库多选：批量导入所选图片到目标文件夹。
    QuietBatch { rels: Vec<String> },
}

#[derive(Clone)]
pub(crate) struct ContextMenu {
    pub kind: ContextMenuKind,
    pub pos: Point<Pixels>,
}

#[derive(Clone)]
pub(crate) enum DialogKind {
    NewFolder {
        parent: Option<FolderId>,
        parent_name: Option<String>,
    },
    NewTag,
    ConfirmDeleteTag {
        name: String,
    },
    RenameFolder {
        id: FolderId,
        old_name: String,
    },
    ConfirmDeleteFolder {
        id: FolderId,
        name: String,
    },
    ConfirmEmptyTrash,
    ConfirmPurge(Vec<ItemId>),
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
}

pub(crate) struct UndoTrash {
    pub ids: Vec<ItemId>,
}

/// 可撤销的批量状态变更：记录每项改动前的状态，撤销时逐组回滚。
pub(crate) struct UndoStatus {
    pub entries: Vec<(ItemId, ItemStatus)>,
}

// ---------- 子状态 ----------

pub(crate) enum EditInput {
    Single(Entity<InputState>),
    Multi(Entity<TextareaState>),
}

pub(crate) struct Editing {
    pub field: EditField,
    pub input: EditInput,
    pub _sub: Subscription,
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
    pub zoom: f32,
    pub pan: Point<Pixels>,
    pub drag: Option<Point<Pixels>>,
    pub dragged: bool,
    /// Ctrl/Cmd+0 的「实际大小」状态；false = 适应窗口。
    pub actual: bool,
    pub anim: Tween,
    pub closing: bool,
}

/// 单图灯箱的宿主：阅读器正文图片挂在文章条目与呈现方式上，切文章或切换呈现后立即作废。
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum ImagePreviewAnchor {
    /// 阅读器正文图片（纯净 / 快照共用）。
    Reader {
        item_id: ItemId,
        mode: ui::reader_pane::ReaderViewMode,
    },
}

/// 单图灯箱状态（点图打开；缩放/拖动/Esc 关闭；不做上一张/下一张）。
pub(crate) struct ImagePreview {
    /// 打开时所在的宿主；宿主失效后灯箱立即关闭。
    pub anchor: ImagePreviewAnchor,
    /// 本地原始图片（或动图的静态首帧缩略图）。
    pub path: PathBuf,
    /// 打开时读出的原始像素宽高；SVG 等解不出尺寸时按适配框等比展示。
    pub img_size: Option<(f32, f32)>,
    pub zoom: f32,
    pub pan: Point<Pixels>,
    pub drag: Option<Point<Pixels>>,
    pub dragged: bool,
    /// Ctrl/Cmd+0 的「实际大小」状态；false = 适应窗口。
    pub actual: bool,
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
}

pub(crate) struct Welcome {
    pub anim: Spring,
    pub closing: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub can_cancel: bool,
}

#[derive(Default)]
pub(crate) struct ThumbCache {
    entries: HashMap<(ItemId, u32), PathBuf>,
    order: HashMap<u32, VecDeque<ItemId>>,
    pub(crate) pending: HashSet<(ItemId, u32)>,
    pub(crate) failed: HashSet<(ItemId, u32)>,
}

const THUMB_CAP_512: usize = 1000;
const THUMB_CAP_1024: usize = 48;

/// 动图格式：GPUI 会把全部帧一次性解码，列表与灯箱一律改用静态首帧缩略图。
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
}

// ---------- 应用主状态 ----------

/// 视频下载的界面态：进度只靠后台消息推送，界面不做任何轮询。
pub(crate) struct VideoDlUi {
    /// 与后台下载共享的取消旗标。
    pub cancel: Arc<std::sync::atomic::AtomicBool>,
    pub downloaded: u64,
    pub total: Option<u64>,
    /// `download` / `remux`。
    pub phase: &'static str,
    /// 用户已点取消，等待后台确认。
    pub cancelling: bool,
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
}
