//! Navigation, selection, and workspace state.

use crate::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PaneDragKind {
    Sidebar,
    ClipFeed,
    Inspector,
}

#[derive(Clone, Copy)]
pub(crate) struct PaneDrag {
    pub kind: PaneDragKind,
    pub start_x: f32,
    pub start_w: f32,
}

/// 图库空白区按下后拖出的框选状态（坐标均为窗口坐标）。
#[derive(Clone)]
pub(crate) struct MarqueeState {
    /// 鼠标按下的起点。
    pub start: Point<Pixels>,
    /// 当前鼠标位置。
    pub current: Point<Pixels>,
    /// 网格视口（承接按下的容器）的窗口矩形。
    pub bounds: Bounds<Pixels>,
    /// 已越过拖拽阈值、选框正在生效。
    pub active: bool,
}

/// 框选拖拽载荷：只作类型标记，真实坐标在 `AppView::marquee` 里维护。
#[derive(Clone, Copy)]
pub(crate) struct MarqueeDrag;

// ---------- 基础枚举 ----------

/// 顶层工作空间：彻底分离「网页剪藏（三栏阅读）」与「图库（瀑布流素材库）」。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AppSpace {
    Clips,
    Gallery,
}

impl AppSpace {
    pub fn as_str(self) -> &'static str {
        match self {
            AppSpace::Clips => "clips",
            AppSpace::Gallery => "gallery",
        }
    }
    pub fn from_str(s: &str) -> Self {
        match s {
            "gallery" => AppSpace::Gallery,
            _ => AppSpace::Clips,
        }
    }
    pub fn scope(self) -> ScopeFilter {
        match self {
            AppSpace::Clips => ScopeFilter::Clips,
            AppSpace::Gallery => ScopeFilter::Gallery,
        }
    }
    pub fn from_scope(scope: ScopeFilter) -> Self {
        match scope {
            ScopeFilter::Clips => AppSpace::Clips,
            ScopeFilter::Gallery => AppSpace::Gallery,
        }
    }
}

/// 落盘失败后的补偿任务：改色/改图标是仅有的先改 UI 再写盘的操作，失败时必须重拉校正乐观值。
pub(crate) fn folder_resync_job_after_failure(what: &str, scope: ScopeFilter) -> Option<Job> {
    match what {
        "set_folder_color" | "set_folder_style" => Some(Job::Folders(Some(scope))),
        "set_tag_style" => Some(Job::Tags(Some(scope))),
        _ => None,
    }
}

/// 文件夹图标色：优先自定义色，找不到文件夹时按 id 哈希回退。
pub(crate) fn folder_tint_for(folders: &[Folder], id: &str) -> Hsla {
    folders
        .iter()
        .find(|f| f.id == id)
        .map(|f| crate::palette::folder_tint(f.color.as_deref(), id))
        .unwrap_or_else(|| crate::palette::folder_tint(None, id))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ViewMode {
    Waterfall,
    Rows,
    List,
}

impl ViewMode {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ViewMode::Waterfall => "waterfall",
            ViewMode::Rows => "rows",
            ViewMode::List => "list",
        }
    }
    pub(crate) fn from_str(s: &str) -> Self {
        match s {
            "rows" => ViewMode::Rows,
            "list" => ViewMode::List,
            _ => ViewMode::Waterfall,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NavSel {
    All,
    Unread,
    Inbox,
    Archived,
    Highlighted,
    Uncategorized,
    Untagged,
    Tag(String),
    Folder(String),
    Trash,
    /// 图像空间里的某个已导入 Quiet 仓库（只读浏览，不属于图库条目）。
    QuietRepo(String),
}

impl NavSel {
    /// 解析旧版配置可能保存的导航名（大小写不敏感）。
    ///
    /// 「未分类 / 未标签」已从独立导航并入「全部」的筛选，旧值统一回退到
    /// `All`，并告诉调用方要自动勾选哪个筛选位，绝不因旧配置崩溃或丢数据。
    pub(crate) fn from_saved_label(raw: &str) -> Option<(NavSel, bool, bool)> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "all" | "全部" => Some((NavSel::All, false, false)),
            "unread" | "未读" => Some((NavSel::Unread, false, false)),
            "inbox" | "收件箱" => Some((NavSel::Inbox, false, false)),
            "archived" | "archive" | "归档" => Some((NavSel::Archived, false, false)),
            // 「收藏 / 星标」导航已从界面移除，旧配置安全回退到「全部」。
            "favorites" | "starred" | "星标" => Some((NavSel::All, false, false)),
            "highlighted" | "标注" => Some((NavSel::Highlighted, false, false)),
            "unfiled" | "uncategorized" | "未分类" => Some((NavSel::All, true, false)),
            "untagged" | "未标签" | "未打标签" => Some((NavSel::All, false, true)),
            "trash" | "回收站" => Some((NavSel::Trash, false, false)),
            _ => None,
        }
    }

    /// 旧版侧栏把「未分类 / 未标签」当独立导航；升级后它们已并入「全部」筛选。
    /// 任何来源（旧配置、旧历史快照）读到旧导航都在这里安全回退。
    pub(crate) fn normalize_legacy(self) -> (NavSel, bool, bool) {
        match self {
            NavSel::Uncategorized => {
                NavSel::from_saved_label("unfiled").unwrap_or((NavSel::All, true, false))
            }
            NavSel::Untagged => {
                NavSel::from_saved_label("untagged").unwrap_or((NavSel::All, false, true))
            }
            other => (other, false, false),
        }
    }
}

/// 滚动位置记忆的稳定导航键（与 `(空间, 导航)` 组合成唯一缓存键）。
pub(crate) fn nav_scroll_key(nav: &NavSel) -> String {
    match nav {
        NavSel::All => "all".into(),
        NavSel::Unread => "unread".into(),
        NavSel::Inbox => "inbox".into(),
        NavSel::Archived => "archived".into(),
        NavSel::Highlighted => "highlighted".into(),
        NavSel::Uncategorized => "uncategorized".into(),
        NavSel::Untagged => "untagged".into(),
        NavSel::Tag(tag) => format!("tag:{tag}"),
        NavSel::Folder(id) => format!("folder:{id}"),
        NavSel::Trash => "trash".into(),
        NavSel::QuietRepo(id) => format!("quiet:{id}"),
    }
}

#[cfg(test)]
mod scroll_key_tests {
    use super::{
        Conditions, NavSel, NavSnap, Sort, nav_scroll_key, replace_deleted_folder_in_history,
        resolve_history_nav, resolve_nav_target,
    };
    use crate::api::Folder;

    fn folder(id: &str) -> Folder {
        Folder {
            id: id.into(),
            name: id.into(),
            parent: None,
            color: None,
            icon: None,
            item_count: 0,
        }
    }

    fn snap(nav: NavSel, folders: Vec<&str>) -> NavSnap {
        NavSnap {
            nav,
            text: String::new(),
            sort: Sort::AddedDesc,
            conds: Conditions {
                folders: folders.into_iter().map(str::to_string).collect(),
                ..Default::default()
            },
        }
    }

    #[test]
    fn deleting_folder_cleans_folder_nav_from_history_stack() {
        let mut hist = vec![
            snap(NavSel::All, vec![]),
            snap(NavSel::Folder("fld_del".into()), vec!["fld_del"]),
            snap(NavSel::Folder("fld_keep".into()), vec![]),
        ];
        replace_deleted_folder_in_history(&mut hist, "fld_del");
        assert_eq!(hist.len(), 3, "历史条目只改写不丢失");
        assert!(
            hist.iter()
                .all(|s| !matches!(&s.nav, NavSel::Folder(id) if id == "fld_del")),
            "历史栈不得再指向已删文件夹"
        );
        assert!(hist[1].nav == NavSel::All);
        assert!(hist[1].conds.folders.is_empty());
        assert!(hist[2].nav == NavSel::Folder("fld_keep".into()));

        // 模拟删除后前进/后退逐项恢复：永远落入有效视图，不复活已删文件夹。
        let active = vec![folder("fld_keep")];
        let restored: Vec<NavSel> = hist
            .iter()
            .map(|s| {
                let mut conds = s.conds.clone();
                resolve_history_nav(s.nav.clone(), &mut conds, &active)
            })
            .collect();
        assert!(
            restored
                .iter()
                .all(|n| !matches!(n, NavSel::Folder(id) if id == "fld_del")),
            "前进/后退不得落入失效 Folder"
        );
        assert!(restored[2] == NavSel::Folder("fld_keep".into()));
    }

    #[test]
    fn history_snapshot_with_missing_or_other_space_folder_falls_back_to_all() {
        // 当前激活空间（剪藏）的文件夹集合只有 fld_clips。
        let active_folders = vec![folder("fld_clips")];

        // 已删除/不存在的 folder id：hist_apply 恢复时必须回退全部。
        let mut conds = Conditions::default();
        let nav = resolve_history_nav(
            NavSel::Folder("fld_deleted".into()),
            &mut conds,
            &active_folders,
        );
        assert!(
            nav == NavSel::All,
            "不存在的 folder id 必须回退 NavSel::All"
        );
        assert!(conds.folders.is_empty());

        // 另一空间（图像）的 folder id 不在当前集合中：跨空间快照同样回退全部。
        let mut conds = Conditions::default();
        let nav = resolve_history_nav(
            NavSel::Folder("fld_gallery".into()),
            &mut conds,
            &active_folders,
        );
        assert!(nav == NavSel::All, "跨空间 folder id 必须回退 NavSel::All");

        // 当前空间内确实存在的文件夹视图照常恢复。
        let mut conds = Conditions::default();
        let nav = resolve_history_nav(
            NavSel::Folder("fld_clips".into()),
            &mut conds,
            &active_folders,
        );
        assert!(nav == NavSel::Folder("fld_clips".into()));
    }

    #[test]
    fn sidebar_folder_click_switches_view_without_filter_bar_and_stays_single() {
        let mut conds = Conditions::default();
        // 顺序点击文件夹 A → B → C：每次都是单一文件夹视图，绝不叠加、不触发筛选条。
        for id in ["f_a", "f_b", "f_c"] {
            let nav = resolve_nav_target(NavSel::Folder(id.into()), &mut conds);
            assert!(nav == NavSel::Folder(id.into()), "当前视图必须是目标文件夹");
            assert!(
                conds.folders.is_empty(),
                "文件夹切换不得写入筛选条件，避免渲染文件夹筛选条"
            );
            assert!(conds.is_empty(), "无主动叠加筛选时条件条必须为空");
        }
        // 切回系统导航直接离开文件夹视图，且不残留任何筛选条件。
        for target in [NavSel::All, NavSel::Inbox, NavSel::Archived] {
            let nav = resolve_nav_target(target.clone(), &mut conds);
            assert!(nav == target);
            assert!(conds.is_empty());
        }
        // 用户主动叠加的标签筛选仍保留，但切文件夹不会额外产生文件夹芯片。
        conds.toggle_tag("灵感");
        let nav = resolve_nav_target(NavSel::Folder("f_d".into()), &mut conds);
        assert!(nav == NavSel::Folder("f_d".into()));
        assert!(conds.folders.is_empty());
        assert_eq!(conds.tags, vec!["灵感".to_string()]);
    }

    #[test]
    fn nav_scroll_keys_are_distinct_per_view() {
        let keys = [
            nav_scroll_key(&NavSel::All),
            nav_scroll_key(&NavSel::Inbox),
            nav_scroll_key(&NavSel::Tag("灵感".into())),
            nav_scroll_key(&NavSel::Folder("f1".into())),
            nav_scroll_key(&NavSel::Trash),
            nav_scroll_key(&NavSel::QuietRepo("q1".into())),
        ];
        let unique: std::collections::HashSet<_> = keys.iter().collect();
        assert_eq!(unique.len(), keys.len(), "不同导航必须得到不同滚动键");
        assert_eq!(nav_scroll_key(&NavSel::Tag("a".into())), "tag:a");
        assert_eq!(nav_scroll_key(&NavSel::Folder("b".into())), "folder:b");
    }
}

/// 瀑布流卡片位置：逐张放最矮列。
#[derive(Clone, Copy)]
pub struct CardPos {
    pub ix: usize,
    pub x: f32,
    pub y: f32,
    pub h: f32,
}

/// 历史快照：导航 + 搜索 + 筛选 + 排序，供 ←→ 回退/前进（≤50 步）。
#[derive(Clone)]
pub struct NavSnap {
    pub(crate) nav: NavSel,
    pub(crate) text: String,
    pub(crate) sort: Sort,
    pub(crate) conds: Conditions,
}

/// 就地筛选的唯一条件状态：所有入口（筛选弹层 / 侧栏标签与文件夹 /
/// 信息栏色带 / 格式筛选）都写这一份，条件条按它渲染、清除也只有一处。
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Conditions {
    pub tags: Vec<String>,
    pub folders: Vec<FolderId>,
    pub kinds: Vec<ItemKind>,
    pub colors: Vec<String>,
    pub exts: Vec<String>,
    /// 图片方向过滤（横图 / 竖图）；`None` 表示全部。
    pub orientation: Option<OrientationFilter>,
    /// 来源过滤（内部图库 / 本机文件夹 / Quiet / Obsidian）；空表示不限制来源。
    /// 点图库标签、搜索或显式勾选来源过滤时启用外部来源展示；默认「全部图片」仍只显示内部条目。
    pub sources: Vec<ItemSourceKind>,
    pub uncategorized: bool,
    pub untagged: bool,
    /// 图库星级筛选；None 表示不限制。
    pub rating: Option<RatingFilter>,
}

impl Conditions {
    pub fn is_empty(&self) -> bool {
        self.tags.is_empty()
            && self.folders.is_empty()
            && self.kinds.is_empty()
            && self.colors.is_empty()
            && self.exts.is_empty()
            && self.orientation.is_none()
            && self.sources.is_empty()
            && !self.uncategorized
            && !self.untagged
            && self.rating.is_none()
    }

    /// 芯片数量（不含搜索词），空态与入口角标用它。
    pub fn count(&self) -> usize {
        self.tags.len()
            + self.folders.len()
            + self.kinds.len()
            + self.colors.len()
            + self.exts.len()
            + usize::from(self.orientation.is_some())
            + self.sources.len()
            + usize::from(self.uncategorized)
            + usize::from(self.untagged)
            + usize::from(self.rating.is_some())
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// 切换评分筛选：再次点同一档取消。
    pub fn toggle_rating(&mut self, filter: RatingFilter) {
        self.rating = if self.rating == Some(filter) {
            None
        } else {
            Some(filter)
        };
    }

    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }

    pub fn has_folder(&self, id: &str) -> bool {
        self.folders.iter().any(|f| f == id)
    }

    /// 去重开关：返回 true 表示加入，false 表示移除。
    pub fn toggle_tag(&mut self, tag: &str) -> bool {
        toggle_in(&mut self.tags, tag)
    }

    pub fn toggle_folder(&mut self, id: &str) -> bool {
        toggle_in(&mut self.folders, id)
    }

    pub fn toggle_kind(&mut self, kind: ItemKind) -> bool {
        if let Some(pos) = self.kinds.iter().position(|k| *k == kind) {
            self.kinds.remove(pos);
            false
        } else {
            self.kinds.push(kind);
            true
        }
    }

    pub fn toggle_color(&mut self, hex: &str) -> bool {
        // 色号大小写不敏感、`#` 可省略：芯片条 / 色带 / HEX 输入可能给出不同写法。
        let normalized = normalize_color_hex(hex);
        if let Some(pos) = self
            .colors
            .iter()
            .position(|c| c.eq_ignore_ascii_case(&normalized))
        {
            self.colors.remove(pos);
            false
        } else {
            self.colors.push(normalized);
            true
        }
    }

    pub fn toggle_ext(&mut self, ext: &str) -> bool {
        toggle_in(&mut self.exts, ext)
    }

    /// 当前是否选中某来源过滤芯片。
    pub fn has_source(&self, source: ItemSourceKind) -> bool {
        self.sources.contains(&source)
    }

    /// 去重开关来源过滤：返回 true 表示加入，false 表示移除。
    pub fn toggle_source(&mut self, source: ItemSourceKind) -> bool {
        if let Some(pos) = self.sources.iter().position(|s| *s == source) {
            self.sources.remove(pos);
            false
        } else {
            self.sources.push(source);
            true
        }
    }
}

/// 侧栏导航目标落盘为「最终视图 + 条件状态」（纯逻辑可单测）：
/// - 文件夹是真正的视图切换：`nav = Folder(id)`，绝不写入 `conds.folders` / 不产生筛选条；
/// - 标签仍折成条件芯片并回到「全部」；
/// - 旧版「未分类 / 未标签」导航安全回退为对应条件；
/// - 其余系统导航（全部 / 收件箱 / 归档等）直接切换并取消旧文件夹视图。
pub(crate) fn resolve_nav_target(target: NavSel, conds: &mut Conditions) -> NavSel {
    let (mut nav, legacy_uncategorized, legacy_untagged) = target.normalize_legacy();
    if legacy_uncategorized {
        conds.uncategorized = true;
    }
    if legacy_untagged {
        conds.untagged = true;
    }
    if let NavSel::Tag(tag) = &nav {
        conds.toggle_tag(tag);
        nav = NavSel::All;
    }
    if matches!(nav, NavSel::Folder(_)) {
        // 切文件夹视图时清掉历史遗留的文件夹筛选条件，避免重复约束或误出筛选条。
        conds.folders.clear();
    }
    nav
}

/// 历史快照导航恢复（纯逻辑，`hist_apply` 直接调用）：
/// - 旧版「未分类 / 未标签」导航回退为对应条件，标签折成条件芯片；
/// - 文件夹视图仅在当前激活空间的文件夹集合中存在时保留，否则（已删除或跨剪藏/图像空间）
///   自动回退 `NavSel::All`，绝不落入失效 Folder 视图。
pub(crate) fn resolve_history_nav(
    nav: NavSel,
    conds: &mut Conditions,
    folders: &[Folder],
) -> NavSel {
    let (mut nav, legacy_uncategorized, legacy_untagged) = nav.normalize_legacy();
    conds.uncategorized |= legacy_uncategorized;
    conds.untagged |= legacy_untagged;
    if let NavSel::Tag(tag) = &nav {
        if !conds.tags.contains(tag) {
            conds.tags.push(tag.clone());
        }
        nav = NavSel::All;
    }
    if let NavSel::Folder(id) = &nav {
        conds.folders.clear();
        if !folders.iter().any(|folder| &folder.id == id) {
            nav = NavSel::All;
        }
    }
    nav
}

/// 删除文件夹后将历史栈中指向该文件夹的视图快照替换为 `NavSel::All`，
/// 并清理条件里的同 id 文件夹，避免删后再前进/后退复活已删文件夹。
pub(crate) fn replace_deleted_folder_in_history(hist: &mut [NavSnap], deleted_folder_id: &str) {
    for snap in hist.iter_mut() {
        if matches!(&snap.nav, NavSel::Folder(id) if id == deleted_folder_id) {
            snap.nav = NavSel::All;
        }
        snap.conds.folders.retain(|f| f != deleted_folder_id);
    }
}

/// 字符串向量的去重开关；抽出来让标签/文件夹/颜色/格式共用同一语义并可单测。
pub(crate) fn toggle_in(list: &mut Vec<String>, item: &str) -> bool {
    if let Some(pos) = list.iter().position(|x| x == item) {
        list.remove(pos);
        false
    } else {
        list.push(item.to_string());
        true
    }
}

/// 颜色条件统一成大写 `#RRGGBB`；非法值原样保留（底层查询会安全忽略）。
pub(crate) fn normalize_color_hex(hex: &str) -> String {
    let trimmed = hex.trim();
    let body = trimmed.trim_start_matches('#');
    if body.len() == 6 && body.chars().all(|c| c.is_ascii_hexdigit()) {
        format!("#{}", body.to_ascii_uppercase())
    } else {
        trimmed.to_string()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ThemePref {
    Light,
    Dark,
    System,
}

impl ThemePref {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ThemePref::Light => "light",
            ThemePref::Dark => "dark",
            ThemePref::System => "system",
        }
    }

    /// 侧栏主题钮的下一个目标档位：跳过与当前实际外观相同的档位。
    ///
    /// 深色系统下当前为「深色」时，下一档「跟随系统」仍是深色，旧循环会让
    /// 第一次点击毫无视觉变化（Mac 用户实测「点两次才切换」）。这里保证每次
    /// 点击都落到视觉上不同的档位；「跟随系统」仍可在设置里显式选择。
    pub(crate) fn next_visible(self, dark_now: bool, system_dark: bool) -> ThemePref {
        let order = [ThemePref::Light, ThemePref::Dark, ThemePref::System];
        let start = order.iter().position(|pref| *pref == self).unwrap_or(0);
        for step in 1..=order.len() {
            let candidate = order[(start + step) % order.len()];
            let candidate_dark = match candidate {
                ThemePref::Light => false,
                ThemePref::Dark => true,
                ThemePref::System => system_dark,
            };
            if candidate_dark != dark_now {
                return candidate;
            }
        }
        order[(start + 1) % order.len()]
    }

    pub(crate) fn from_str(s: &str) -> Self {
        match s {
            "dark" => ThemePref::Dark,
            "system" => ThemePref::System,
            _ => ThemePref::Light,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PopupKind {
    Filter,
    ImportMenu,
    /// 侧栏「外部仓库 +」：Quiet / Obsidian / 本机文件夹三选一。
    ExternalRepoAdd,
    /// 阅读区顶栏「··· 更多」：离线快照、复制 Markdown/HTML、Quiet 导出。
    /// 信息面板开关只在阅读顶栏。
    ReaderMore,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditField {
    Title,
    Note,
    Tag,
    SourceUrl,
}
