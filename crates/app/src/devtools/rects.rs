//! 矩形探针槽与 canvas 探针原语：把界面真实逻辑像素 bounds 回填给 devtools 状态文件。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::*;

/// 逻辑像素矩形探针槽：`[x, y, w, h]`，未测量为 `None`。
pub(crate) type RectSlot = Rc<Cell<Option<[f32; 4]>>>;

/// 当前 E2E 需要量化的界面矩形；由各处 canvas prepaint 探针实时回填。
#[derive(Clone, Default)]
pub(crate) struct RectSlots {
    pub inspector_toggle: RectSlot,
    pub inspector_panel: RectSlot,
    pub sidebar_inbox_row: RectSlot,
    /// 侧栏第一个文件夹 / 标签行；搜索 P1 真机点击证据用。
    pub sidebar_folder_first: RectSlot,
    pub sidebar_tag_first: RectSlot,
    /// 条件条上唯一的「清除筛选」。
    pub chip_clear_all: RectSlot,
    /// 顶栏全局搜索入口；悬停气泡层级截图与真机悬停证据用。
    pub toolbar_search: RectSlot,
    /// 外部仓库扫描中的顶栏进度胶囊；核验它与左侧 `< >` 胶囊零重叠。
    pub toolbar_scan_status: RectSlot,
    /// 设置页「界面语言」触发框；核验展开下拉前后下方设置项 y 坐标不变。
    pub settings_lang_select: RectSlot,
    /// 设置页「侧栏透明玻璃」整行；语言下拉展开时该行 y 坐标必须完全不动。
    pub settings_glass_row: RectSlot,
    /// 侧栏左上角图库名称文字节点；长库名应在此节点内省略截断。
    pub sidebar_title: RectSlot,
    /// 侧栏左上角「收起侧栏」按钮；与标题之间必须保持间距、绝不重叠。
    pub sidebar_collapse_btn: RectSlot,
    /// 侧栏「外部仓库」右侧 `+` 按钮（贴按钮下方弹三选一菜单）。
    pub sidebar_external_add: RectSlot,
    pub reader_header: RectSlot,
    pub reader_pane: RectSlot,
    /// 阅读器「纯净 / 快照」分段槽（含内边距）；共享滑块逐帧取证用。
    pub reader_seg: RectSlot,
    /// 设置弹窗四处分段槽（主题/默认空间/行距/版心宽度）；共享滑块取证用。
    pub settings_theme_seg: RectSlot,
    pub settings_space_seg: RectSlot,
    pub settings_lh_seg: RectSlot,
    pub settings_rw_seg: RectSlot,
    /// 信息栏内的封面预览块；文章无封面时不渲染，槽位保持 None。
    pub inspector_preview: RectSlot,
    /// 图库专属色板区块；剪藏文章不渲染，槽位保持 None。
    pub inspector_palette: RectSlot,

    /// 阅读区浮动目录面板整体。
    pub toc_panel: RectSlot,
    /// 左缘刻度条（收起态）。
    pub toc_rail: RectSlot,
    /// 阅读区正文列的内容盒宽度（标题区同宽，用于核验可读下限）。
    pub reader_article_col: RectSlot,
    /// 右侧划词标注抽屉整体（开合、宽度恒定与并排/浮层取证）。
    pub reader_anno_drawer: RectSlot,
    /// 宽屏随文边注面板整体（顶栏底线以下展开与左侧分隔线取证）。
    pub reader_anno_panel: RectSlot,
    /// 浮动目录第一条标题行（用于真实点击跳转）。
    pub toc_first_item: RectSlot,
    /// 图库第一张卡片（用于真实拖拽框选）。
    pub gallery_tile_first: RectSlot,
    /// Quiet 图库第一张图片卡片；E2E 点开灯箱用。
    pub quiet_card_first: RectSlot,
    /// Quiet 图库右键菜单「收件箱」行与第一个文件夹行；E2E 真点导入用。
    pub quiet_import_inbox_row: RectSlot,
    pub quiet_import_folder_first: RectSlot,
    /// 侧栏「文件夹 +」按钮：E2E 真点验证直接新建文件夹（两空间一致）。
    pub sidebar_folder_add: RectSlot,
    /// Quiet 仓库选择器外壳与第一个库行；E2E 真点选库导入。
    pub quiet_repo_picker: RectSlot,
    pub quiet_repo_picker_first: RectSlot,
    /// Obsidian 自动发现弹窗首行（真实点击挂载证据用）。
    pub obsidian_picker_first: RectSlot,
    /// 侧栏第一个 Quiet 仓库条目；E2E 右键「移除此仓库」用。
    pub sidebar_quiet_repo_first: RectSlot,
    /// Quiet 仓库右键菜单「移除此仓库」行。
    pub quiet_repo_remove_item: RectSlot,

    /// Quiet 视图底部浮岛：三种视图模式与密度缩放按钮；E2E 真点验证布局生效。
    pub dock_view_waterfall: RectSlot,
    pub dock_view_rows: RectSlot,
    pub dock_view_list: RectSlot,
    pub dock_zoom_out: RectSlot,
    pub dock_zoom_in: RectSlot,
    /// Quiet 灯箱上一张/下一张与信息栏开关按钮。
    pub quiet_prev: RectSlot,
    pub quiet_next: RectSlot,
    pub quiet_info: RectSlot,

    /// 剪藏列表第一张卡片（用于真实拖拽幽灵取证）。
    pub clip_card_first: RectSlot,

    /// 「导出到 Quiet」弹窗外壳与关键控件：供真实点击 E2E 使用。
    pub quiet_dialog: RectSlot,
    pub quiet_lib_select: RectSlot,
    pub quiet_search: RectSlot,
    pub quiet_new_folder: RectSlot,
    pub quiet_folder_list: RectSlot,
    pub quiet_opt_hl: RectSlot,
    pub quiet_opt_open: RectSlot,
    pub quiet_submit: RectSlot,
    pub quiet_cancel: RectSlot,
    pub quiet_xml: RectSlot,
    pub quiet_close: RectSlot,

    /// 通知卡的「动作」与关闭按钮（真实点击 E2E）。探针跟随当前最上面一张
    /// 卡片、与 key 无关；卡片全部关闭后槽位清空，状态文件读回 `null`。
    pub notice_action: RectSlot,
    pub notice_close: RectSlot,

    /// 搜索面板外壳、右上浮层与顶栏触发器；真窗口坐标点击与浮层可见性取证。
    pub search_panel: RectSlot,
    pub search_popup: RectSlot,
    pub search_filter_btn: RectSlot,
    pub search_source_trigger: RectSlot,

    /// 云同步：设置页内容区与阅读器冲突卡/撤销条/版本历史弹窗关键控件。
    pub cloud_page: RectSlot,
    pub conflict_card: RectSlot,
    pub conflict_toggle_diff: RectSlot,
    pub conflict_choose_local: RectSlot,
    pub conflict_choose_theirs: RectSlot,
    pub conflict_choose_both: RectSlot,
    pub conflict_undo: RectSlot,
    pub history_modal: RectSlot,
    pub history_restore_btn: RectSlot,
    pub history_close_btn: RectSlot,
}

/// 不可见矩形探针：铺满父元素，在 prepaint 时把逻辑像素 bounds 写入共享槽。
///
/// 只接收坐标，不绘制、不拦截输入；父元素需要 `.relative()` 才能让绝对定位
/// 落在自身内容盒上（仓库内快照宿主也是同一套 canvas 探针模式）。
pub(crate) fn rect_probe(slot: RectSlot) -> impl IntoElement {
    canvas(
        move |bounds, _window, _cx| {
            let next = [
                bounds.origin.x.as_f32(),
                bounds.origin.y.as_f32(),
                bounds.size.width.as_f32(),
                bounds.size.height.as_f32(),
            ];
            if slot.get() != Some(next) {
                slot.set(Some(next));
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

pub(crate) fn rect_json(slot: &RectSlot) -> serde_json::Value {
    match slot.get() {
        Some([x, y, w, h]) => serde_json::json!([x, y, w, h]),
        None => serde_json::Value::Null,
    }
}

/// 读取可见缩略图/按钮探针槽位并序列化为 `[x, y, w, h]`；未测量返回 `null`。
pub(crate) fn tile_rect_json(
    registry: &crate::ui::shared::tile_rects::TileRectRegistry,
    key: &str,
    viewport_w: f32,
    viewport_h: f32,
) -> serde_json::Value {
    registry
        .get_visible(key, viewport_w, viewport_h)
        .map(|r| serde_json::json!([r.x, r.y, r.w, r.h]))
        .unwrap_or(serde_json::Value::Null)
}

/// 内容盒宽度探针：作为普通流内 0 高子元素，量到的是父元素去掉内边距后的宽度
/// （rect_probe 走绝对定位、量到的是含内边距的整盒，不能用于正文列宽）。
pub(crate) fn content_width_probe(slot: RectSlot) -> impl IntoElement {
    canvas(
        move |bounds, _window, _cx| {
            let next = [
                bounds.origin.x.as_f32(),
                bounds.origin.y.as_f32(),
                bounds.size.width.as_f32(),
                bounds.size.height.as_f32(),
            ];
            if slot.get() != Some(next) {
                slot.set(Some(next));
            }
        },
        |_, _, _, _| {},
    )
    .w_full()
    .h(px(0.))
}

thread_local! {
    /// 拖拽预览是独立于根元素树的浮层，无法从 AppView 树内探针取到；
    /// 由幽灵视图自身 prepaint 回填窗口坐标，供 E2E 核验「幽灵跟手」。
    static DRAG_GHOST: RectSlot = Rc::new(Cell::new(None));
}

pub(crate) fn drag_ghost_slot() -> RectSlot {
    DRAG_GHOST.with(Rc::clone)
}

pub(crate) fn drag_ghost_probe() -> impl IntoElement {
    rect_probe(drag_ghost_slot())
}

thread_local! {
    /// 按 (窗口 id, 元素 id) 登记的命名探针：供自动化按真实控件矩形点击
    /// （不改变产品布局）；按窗口隔离，多窗并开时互不覆盖。
    static NAMED_RECTS: RefCell<HashMap<(u64, String), RectSlot>> = RefCell::new(HashMap::new());
}

pub(crate) fn named_rect_probe(name: &str) -> impl IntoElement {
    let name = name.to_string();
    canvas(
        move |bounds, window, _cx| {
            let window_id = window.window_handle().window_id().as_u64();
            let slot = NAMED_RECTS.with(|m| {
                m.borrow_mut()
                    .entry((window_id, name.clone()))
                    .or_insert_with(|| Rc::new(Cell::new(None)))
                    .clone()
            });
            let next = [
                bounds.origin.x.as_f32(),
                bounds.origin.y.as_f32(),
                bounds.size.width.as_f32(),
                bounds.size.height.as_f32(),
            ];
            if slot.get() != Some(next) {
                slot.set(Some(next));
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

pub(crate) fn named_rects_json(window_id: u64) -> serde_json::Value {
    NAMED_RECTS.with(|m| {
        let mut obj = serde_json::Map::new();
        for ((wid, key), slot) in m.borrow().iter() {
            if *wid == window_id {
                obj.insert(key.clone(), rect_json(slot));
            }
        }
        serde_json::Value::Object(obj)
    })
}

/// 弹窗关闭后移除该前缀的残留命名矩形（下一帧重新测量前不再给出过期坐标）。
pub(crate) fn forget_named_rects_prefix(prefix: &str) {
    NAMED_RECTS.with(|m| m.borrow_mut().retain(|(_, key), _| !key.starts_with(prefix)));
}
