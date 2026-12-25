//! 应用持久化设置模型与标准 `serde` JSON 读写。
//!
//! 保持与既有 `settings.json` 100% 字段名、默认值与旧字段迁移兼容
//! （包括旧版 `quiet_gallery_path` → `quiet_repos` 与正式版 `tuxia` 目录一次性迁移）。

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::typography::{
    CLIP_FEED_WIDTH_DEFAULT, INSPECTOR_WIDTH_DEFAULT, INSPECTOR_WIDTH_MAX, INSPECTOR_WIDTH_MIN,
    READER_FONT_DEFAULT, READER_FONT_SIZE_DEFAULT, READER_LINE_HEIGHT_DEFAULT,
    READER_WIDTH_DEFAULT, SIDEBAR_WIDTH_DEFAULT, TILE_SCALE_DEFAULT, clamp_clip_feed_width,
    clamp_reader_font_size, clamp_reader_line_height, clamp_sidebar_width, clamp_tile_scale,
    is_valid_reader_font, is_valid_reader_width,
};
use crate::api::Sort;
use crate::translate::TranslationSettings;

/// 外部只读图库来源的类型。
///
/// 旧版本设置没有 `kind` 字段：缺省一律按 `Quiet` 反序列化，绝不丢已有挂载记录。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExternalRepoKind {
    /// Quiet 笔记库：扫描 `.assets/` 并映射文档引用。
    #[default]
    Quiet,
    /// Obsidian 库：优先扫描默认素材/附件目录，解析不到时回退整个库。
    Obsidian,
    /// 本机任意文件夹：递归只读浏览图片与视频。
    Folder,
    /// macOS Apple / iCloud 照片库（PhotoKit 只读：全部照片 / 个人收藏）。
    ApplePhotos,
    /// Eagle 图库（`.library` 目录，离线只读：原素材、文件夹层次与来源标签）。
    Eagle,
    /// Logseq 文件库附件目录（仅 `assets/`，不扫 pages / journals / db）。
    Logseq,
    /// 思源笔记附件目录（仅 `data/assets/`，不扫 data/storage/ 等内部数据）。
    SiYuan,
    /// 用户主动选择的本地截图文件夹。
    Screenshots,
    /// Telegram 已另存到本地的图片/视频目录（不接客户端数据/聊天库/缓存）。
    Telegram,
}

/// Apple / iCloud 照片只读源的固定占位路径：它不指向磁盘目录，所有访问都走系统
/// PhotoKit 只读通道；持久化与去重共用这一个稳定标识。
pub const APPLE_PHOTOS_REPO_PATH: &str = "apple-photos://library";

impl ExternalRepoKind {
    /// 持久化与协议里的稳定短名。
    pub const fn as_str(self) -> &'static str {
        match self {
            ExternalRepoKind::Quiet => "quiet",
            ExternalRepoKind::Obsidian => "obsidian",
            ExternalRepoKind::Folder => "folder",
            ExternalRepoKind::ApplePhotos => "apple-photos",
            ExternalRepoKind::Eagle => "eagle",
            ExternalRepoKind::Logseq => "logseq",
            ExternalRepoKind::SiYuan => "siyuan",
            ExternalRepoKind::Screenshots => "screenshots",
            ExternalRepoKind::Telegram => "telegram",
        }
    }

    /// 宽容解析：未知/缺失一律回退 `Quiet`（旧配置兼容）。
    pub fn from_wire(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "obsidian" | "ob" | "vault" => ExternalRepoKind::Obsidian,
            "folder" | "local" | "local-folder" | "local_folder" | "directory" => {
                ExternalRepoKind::Folder
            }
            "apple-photos" | "apple_photos" | "applephotos" | "apple" | "photos"
            | "icloud-photos" | "icloud_photos" => ExternalRepoKind::ApplePhotos,
            "eagle" | "eagle-library" | "eagle_library" | "eaglelibrary" | "eagle.library" => {
                ExternalRepoKind::Eagle
            }
            "logseq" | "logseq-assets" | "logseq_assets" => ExternalRepoKind::Logseq,
            "siyuan" | "siyuan-assets" | "siyuan_assets" => ExternalRepoKind::SiYuan,
            "screenshots" | "screenshot" | "shots" => ExternalRepoKind::Screenshots,
            "telegram" | "telegram-saved" | "telegram_saved" => ExternalRepoKind::Telegram,
            _ => ExternalRepoKind::Quiet,
        }
    }
}

impl ExternalRepoKind {
    /// 是否属于本次新增的四类本地图片/视频目录预设。
    pub const fn is_local_preset(self) -> bool {
        matches!(
            self,
            ExternalRepoKind::Logseq
                | ExternalRepoKind::SiYuan
                | ExternalRepoKind::Screenshots
                | ExternalRepoKind::Telegram
        )
    }
}

impl Serialize for ExternalRepoKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ExternalRepoKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Option::<String>::deserialize(deserializer)?;
        Ok(Self::from_wire(raw.as_deref().unwrap_or("")))
    }
}

/// 已导入的外部仓库（只读图库来源）：名称 + 根路径，顺序即侧栏顺序。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuietRepoSettings {
    /// 仓库名称（Quiet 库名 / Obsidian 库名 / 文件夹名）。
    pub name: String,
    /// 仓库根绝对路径（Obsidian 为库根，不写死具体附件目录）。
    pub path: String,
    /// 用户选择的图标颜色，缺省沿用默认颜色。
    #[serde(default)]
    pub color: Option<String>,
    /// 外部仓库类型；缺失时按 Quiet 兼容旧配置。
    #[serde(default)]
    pub kind: ExternalRepoKind,
    /// 上次扫描得到的图片数量缓存（侧栏启动即显，后台静默核对后更新）；旧配置缺省为 `None`。
    #[serde(default)]
    pub cached_item_count: Option<usize>,
}

/// Fullfold 应用全局持久化设置（桌面端与 CLI 共用）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    /// 最近打开过的图库路径列表（最多保留 8 条）。
    pub recent: Vec<String>,
    /// 上次打开的图库路径。
    pub last: Option<String>,
    /// 界面主题：`light` / `dark` / `system`。
    pub theme: String,
    /// 界面语言：`auto`（跟随系统）/ `zh-CN` / `en`。
    pub language: String,
    /// 当前顶层空间：`clips` / `gallery`。
    pub space: String,
    /// 图库视图模式：`waterfall` / `rows` / `list`。
    pub view_mode: String,
    /// 图库缩略图密度（140..=360）。
    pub tile_scale: u32,
    /// 阅读区正文字号（13..=22）。
    pub reader_font_size: u32,
    /// 阅读区行距百分比（145..=215）。
    pub reader_line_height: u32,
    /// 阅读区版宽：`narrow` / `medium` / `wide`。
    pub reader_width: String,
    /// 纯净阅读字体预设：`system` / `serif` / `kai` / `round`。
    pub reader_font: String,
    /// 下次划词默认颜色键（8 色表之一，默认暖黄）。
    pub reader_hl_color: String,
    /// 下次划词默认样式：`highlight` / `underline` / `wavy`。
    pub reader_hl_style: String,
    /// 正文首行缩进两字（默认关闭）。
    pub reader_indent: bool,
    /// 阅读区默认打开模式：`clean`（纯净阅读）/ `snapshot`（网页快照）；旧配置缺省 `clean`。
    #[serde(default = "reader_default_mode_default")]
    pub reader_default_mode: String,
    /// 阅读器是否显示标注（默认开启）。
    #[serde(default = "legacy_true")]
    pub reader_show_annotations: bool,
    /// 阅读器是否显示插图说明（默认开启）。
    #[serde(default = "legacy_true")]
    pub reader_show_captions: bool,
    /// 独立阅读窗最近一次尺寸（逻辑像素，宽）；缺省回退 760×820。
    #[serde(default)]
    pub reader_popout_w: Option<u32>,
    /// 独立阅读窗最近一次尺寸（逻辑像素，高）。
    #[serde(default)]
    pub reader_popout_h: Option<u32>,
    /// 左侧栏宽度（180..=360）。
    pub sidebar_width: u32,
    /// 剪藏中栏宽度（240..=520）。
    pub clip_feed_width: u32,
    /// 右侧信息栏的用户偏好，收起或临时挤窄不改变该值。
    pub inspector_width: u32,
    /// 默认导出目标 Quiet 库名。
    pub quiet_library: Option<String>,
    /// 默认导出目标 Quiet 文件夹路径。
    pub quiet_folder: Option<String>,
    /// 导出到 Quiet 时是否包含高亮与批注。
    pub quiet_include_highlights: bool,
    /// 上次使用的 Obsidian 导出目标库根路径。
    pub obsidian_vault: Option<String>,
    /// 上次使用的 Obsidian 导出存放目录（库内相对路径）。
    pub obsidian_folder: Option<String>,
    /// 上次使用的导出目标：`quiet` / `obsidian`。
    pub export_target: Option<String>,
    /// Quiet 只读图库列表。
    pub quiet_repos: Vec<QuietRepoSettings>,
    /// 透明玻璃效果开关（默认开启）。
    pub translucent_glass: bool,
    /// 界面动效开关（默认开启；关闭后自定义过渡直接落位，与系统减少动态效果取并集）。
    #[serde(default = "legacy_true")]
    pub ui_motion: bool,
    /// 侧栏是否显示标签分组（默认开启；关闭仅收起入口，不删除标签数据）。
    #[serde(default = "legacy_true")]
    pub sidebar_show_tags: bool,
    /// 切回 Fullfold 前台时识别剪贴板图片并询问是否加入收件箱（默认开启）。
    #[serde(default = "legacy_true")]
    pub clipboard_image_prompt: bool,
    /// 命令行总开关（与 `fullfold-cli` 共用，默认关闭）。
    pub cli_enabled: bool,
    /// 允许 Agent 写入资料库（默认关闭：仅只读检索 / 看图 / 读正文与批注）。
    /// 即使开启也永不开放清空回收站或删除图库，外部只读库始终只读。
    pub cli_write_enabled: bool,
    /// 兼容旧版 `settings.json` 的历史字段（设置页已不暴露开关）；
    /// 启动时仍静默检查一次新版本，仅在软件内温和提醒。
    pub auto_check_updates: bool,
    /// 匿名每日使用统计开关（默认开启；开发版/测试隔离环境永远不上报，
    /// 关闭会立即删除本地 `telemetry.json` 与未发计数）。
    pub telemetry_enabled: bool,
    /// 相册省流量：开启后停止浏览时自动加载当前屏的 iCloud 缩略图；点云朵、主动打开
    /// 大图或重试仍按需加载当前一张（不改变单张路径）；旧配置缺省关闭（即默认自动补当前屏）。
    pub apple_photos_data_saver: bool,
    /// 全局捕获热键（Ctrl+Alt+V / ⌥⌘V）开关：全新安装默认关闭；旧配置显式开/关照读，
    /// 合法旧配置缺字段沿用历史默认开启。运行中开关即时重注册，重启按落盘值回读。
    #[serde(default = "legacy_global_capture_hotkey_default")]
    pub global_capture_hotkey: bool,
    /// 图库空间默认展开右侧检查器（默认开启）。
    pub gallery_inspector_open: bool,
    /// 剪藏空间展开右侧信息栏（默认关闭）。
    pub clips_inspector_open: bool,
    /// 列表排序方式（`Sort::as_str` 稳定名称，默认 `added-desc`）。
    pub sort: String,
    /// 左侧栏是否收起（默认关闭）。
    pub sidebar_collapsed: bool,
    /// 上次窗口左上角 X（逻辑像素）。
    pub window_x: Option<i32>,
    /// 上次窗口左上角 Y（逻辑像素）。
    pub window_y: Option<i32>,
    /// 上次窗口宽（逻辑像素）。
    pub window_w: Option<u32>,
    /// 上次窗口高（逻辑像素）。
    pub window_h: Option<u32>,
    /// 上次检查更新的 Unix 时间戳（秒）。
    pub update_checked_at: Option<u64>,
    /// 上次已读过「新版本亮点」的版本号。
    pub last_seen_version: Option<String>,
    /// 已提示过的旧插件批次签名。
    pub extension_prompted: Option<String>,
    /// 网络代理模式：`system`（默认跟随系统）/ `manual` / `direct`。
    pub proxy_mode: String,
    /// 手动代理地址（如 `http://127.0.0.1:7890`）；`manual` 模式使用。
    pub proxy_url: String,
    /// 视频播放器记忆音量（0..=100，默认 75）。
    pub video_volume: u8,
    /// 视频播放器记忆静音状态（默认关闭）。
    pub video_muted: bool,
    /// 视频播放器记忆倍速（百分比整数：75 / 100 / 125 / 150 / 200，默认 100）。
    pub video_playback_rate_x100: u16,
    /// 剪藏视频时自动离线下载并落盘；默认关闭（只轻存封面、标题、正文与原链接）。
    #[serde(default)]
    pub video_auto_download_on_clip: bool,
    /// 用户自定义快捷键覆盖：命令稳定 ID → 平台无关和弦（如 `mod+shift+k`）；缺省为空。
    #[serde(default)]
    pub shortcut_overrides: BTreeMap<String, String>,
    /// 翻译与 AI 偏好（引擎、目标语言、导出附带双语等；密钥独立文件保存）。
    #[serde(default)]
    pub translation: TranslationSettings,
}

/// 旧版配置文件没有该字段时的历史默认：保持启用，避免升级后悄悄改变老用户行为。
fn legacy_global_capture_hotkey_default() -> bool {
    true
}

/// 旧配置缺省的新开关默认开启（升级后保持原有行为）。
fn legacy_true() -> bool {
    true
}

fn reader_default_mode_default() -> String {
    "clean".to_string()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            recent: Vec::new(),
            last: None,
            theme: "light".to_string(),
            language: "auto".to_string(),
            space: "clips".to_string(),
            view_mode: "waterfall".to_string(),
            tile_scale: TILE_SCALE_DEFAULT,
            reader_font_size: READER_FONT_SIZE_DEFAULT,
            reader_line_height: READER_LINE_HEIGHT_DEFAULT,
            reader_width: READER_WIDTH_DEFAULT.to_string(),
            reader_font: READER_FONT_DEFAULT.to_string(),
            reader_hl_color: "yellow".to_string(),
            reader_hl_style: "highlight".to_string(),
            reader_indent: false,
            reader_default_mode: reader_default_mode_default(),
            reader_show_annotations: true,
            reader_show_captions: true,
            reader_popout_w: None,
            reader_popout_h: None,
            sidebar_width: SIDEBAR_WIDTH_DEFAULT,
            clip_feed_width: CLIP_FEED_WIDTH_DEFAULT,
            inspector_width: INSPECTOR_WIDTH_DEFAULT,
            quiet_library: None,
            quiet_folder: None,
            quiet_include_highlights: true,
            obsidian_vault: None,
            obsidian_folder: None,
            export_target: None,
            quiet_repos: Vec::new(),
            translucent_glass: true,
            ui_motion: true,
            sidebar_show_tags: true,
            clipboard_image_prompt: true,
            cli_enabled: false,
            cli_write_enabled: false,
            auto_check_updates: true,
            telemetry_enabled: true,
            apple_photos_data_saver: false,
            global_capture_hotkey: false,
            gallery_inspector_open: true,
            clips_inspector_open: false,
            sort: Sort::AddedDesc.as_str().to_string(),
            sidebar_collapsed: false,
            window_x: None,
            window_y: None,
            window_w: None,
            window_h: None,
            update_checked_at: None,
            last_seen_version: None,
            extension_prompted: None,
            proxy_mode: "system".to_string(),
            proxy_url: String::new(),
            video_volume: 75,
            video_muted: false,
            video_playback_rate_x100: 100,
            video_auto_download_on_clip: false,
            shortcut_overrides: BTreeMap::new(),
            translation: TranslationSettings::default(),
        }
    }
}

/// 独立阅读窗保存设置的三方合并：以磁盘最新设置为底，仅覆盖「本地相对打开快照真正改过」
/// 的字段，绝不拿独立窗的旧快照整份覆盖主窗期间对尺寸/颜色/排版/主题的并发修改。
pub fn merge_three_way_settings(
    on_disk: &AppSettings,
    base: &AppSettings,
    local: &AppSettings,
) -> AppSettings {
    let (Ok(mut disk_v), Ok(base_v), Ok(local_v)) = (
        serde_json::to_value(on_disk),
        serde_json::to_value(base),
        serde_json::to_value(local),
    ) else {
        return on_disk.clone();
    };
    if let (Some(disk_obj), Some(base_obj), Some(local_obj)) = (
        disk_v.as_object_mut(),
        base_v.as_object(),
        local_v.as_object(),
    ) {
        for (key, local_val) in local_obj {
            if base_obj.get(key) != Some(local_val) {
                disk_obj.insert(key.clone(), local_val.clone());
            }
        }
    }
    serde_json::from_value(disk_v).unwrap_or_else(|_| on_disk.clone())
}

impl AppSettings {
    /// 记住最近打开的图库（去重、置顶、最多 8 条）并设为 `last`。
    pub fn remember(&mut self, root: &str) {
        self.recent.retain(|r| r != root);
        self.recent.insert(0, root.to_string());
        self.recent.truncate(8);
        self.last = Some(root.to_string());
    }

    /// 持久化的排序方式；未知/损坏值回退「最近添加」。
    pub fn sort_value(&self) -> Sort {
        Sort::from_str(&self.sort).unwrap_or(Sort::AddedDesc)
    }

    /// 写入排序方式。
    pub fn set_sort(&mut self, sort: Sort) {
        self.sort = sort.as_str().to_string();
    }

    /// 规范化所有字段：钳制数值边界、过滤非法枚举与空白字符串。
    pub fn normalize(&mut self) {
        self.last = self.last.take().filter(|v| !v.trim().is_empty());
        if !matches!(self.theme.as_str(), "light" | "dark" | "system") {
            self.theme = "light".to_string();
        }
        self.language = crate::config::language::normalize_pref(&self.language);
        if !matches!(self.space.as_str(), "clips" | "gallery") {
            self.space = "clips".to_string();
        }
        if !matches!(self.view_mode.as_str(), "waterfall" | "rows" | "list") {
            self.view_mode = "waterfall".to_string();
        }
        self.tile_scale = clamp_tile_scale(self.tile_scale);
        self.reader_font_size = clamp_reader_font_size(self.reader_font_size);
        self.reader_line_height = clamp_reader_line_height(self.reader_line_height);
        if !is_valid_reader_width(&self.reader_width) {
            self.reader_width = READER_WIDTH_DEFAULT.to_string();
        }
        if !is_valid_reader_font(&self.reader_font) {
            self.reader_font = READER_FONT_DEFAULT.to_string();
        }
        self.reader_hl_color =
            crate::highlight::normalize_color_key(&self.reader_hl_color).to_string();
        self.reader_hl_style =
            crate::highlight::HighlightStyle::from_wire(Some(&self.reader_hl_style))
                .as_str()
                .to_string();
        if !matches!(self.reader_default_mode.as_str(), "clean" | "snapshot") {
            self.reader_default_mode = reader_default_mode_default();
        }
        self.sidebar_width = clamp_sidebar_width(self.sidebar_width);
        self.clip_feed_width = clamp_clip_feed_width(self.clip_feed_width);
        self.inspector_width = self
            .inspector_width
            .clamp(INSPECTOR_WIDTH_MIN, INSPECTOR_WIDTH_MAX);
        self.quiet_library = self.quiet_library.take().filter(|v| !v.trim().is_empty());
        self.quiet_folder = self.quiet_folder.take().filter(|v| !v.trim().is_empty());
        self.obsidian_vault = self.obsidian_vault.take().filter(|v| !v.trim().is_empty());
        self.obsidian_folder = self.obsidian_folder.take().filter(|v| !v.trim().is_empty());
        if let Some(target) = self.export_target.take() {
            let lower = target.trim().to_ascii_lowercase();
            if matches!(lower.as_str(), "quiet" | "obsidian") {
                self.export_target = Some(lower);
            }
        }
        self.quiet_repos.retain_mut(|repo| {
            repo.name = repo.name.trim().to_string();
            repo.path = repo.path.trim().to_string();
            repo.color = crate::api::normalize_folder_color(repo.color.as_deref()).unwrap_or(None);
            if repo.kind == ExternalRepoKind::ApplePhotos {
                // Apple 照片只读源不绑定磁盘目录：统一落固定占位路径，避免换机/手工
                // 改写路径导致同一个系统相册被重复挂载。
                repo.path = APPLE_PHOTOS_REPO_PATH.to_string();
            }
            !repo.name.is_empty() && !repo.path.is_empty()
        });
        if Sort::from_str(&self.sort).is_none() {
            self.sort = Sort::AddedDesc.as_str().to_string();
        }
        self.last_seen_version = self
            .last_seen_version
            .take()
            .filter(|v| !v.trim().is_empty());
        self.extension_prompted = self
            .extension_prompted
            .take()
            .filter(|v| !v.trim().is_empty());
        if !matches!(self.proxy_mode.as_str(), "system" | "manual" | "direct") {
            self.proxy_mode = "system".to_string();
        }
        self.proxy_url = self.proxy_url.trim().to_string();
        if self.proxy_mode != "manual" {
            self.proxy_url = String::new();
        }
        self.video_volume = self.video_volume.min(100);
        self.video_playback_rate_x100 =
            normalize_video_playback_rate(self.video_playback_rate_x100);
        let overrides = std::mem::take(&mut self.shortcut_overrides);
        self.shortcut_overrides = overrides
            .into_iter()
            .filter_map(|(id, chord)| {
                let id = id.trim().to_string();
                let chord = chord.trim().to_string();
                (!id.is_empty() && !chord.is_empty()).then_some((id, chord))
            })
            .collect();
        self.translation.normalize();
    }

    /// 当前设置对应的网络代理配置（进程启动与保存设置后注入 `net`）。
    pub fn proxy_config(&self) -> crate::net::ProxyConfig {
        crate::net::ProxyConfig::from_settings(&self.proxy_mode, &self.proxy_url)
    }

    /// 诊断导出/日志用的脱敏 JSON：设置本身不含密钥，仍对全部密钥值二次脱敏。
    pub fn diagnostic_json(&self, secrets: &crate::translate::TranslationSecrets) -> String {
        let base = serde_json::to_string(self).unwrap_or_default();
        let redacted = crate::translate::redact_text(&base, &secrets.all_values());
        format!(
            "{{\"settings\":{redacted},\"translation_secrets\":{}}}",
            secrets.diagnostic_json()
        )
    }
}

/// 支持的视频播放倍速挡位（×100 整数：原生菜单 0.5x / 1.0x / 1.25x / 1.5x / 2.0x，保留旧 0.75x 兼容）。
pub const VIDEO_PLAYBACK_RATES_X100: [u16; 6] = [50, 75, 100, 125, 150, 200];

/// 将任意倍速值归一化到最近的合法挡位（0 或非法值回退 100 = 1.0x）。
pub fn normalize_video_playback_rate(rate_x100: u16) -> u16 {
    if rate_x100 == 0 {
        return 100;
    }
    if VIDEO_PLAYBACK_RATES_X100.contains(&rate_x100) {
        return rate_x100;
    }
    VIDEO_PLAYBACK_RATES_X100
        .into_iter()
        .min_by_key(|cand| cand.abs_diff(rate_x100))
        .unwrap_or(100)
}

#[cfg(not(target_family = "wasm"))]
mod io_impl {
    use std::collections::BTreeMap;
    use std::fs;
    use std::io::Write;
    use std::path::Path;

    use serde::Deserialize;
    use serde_json::Value;

    use super::{AppSettings, ExternalRepoKind, QuietRepoSettings};
    use crate::translate::TranslationSettings;
    use crate::config::edition::Edition;
    use crate::config::paths::{legacy_settings_path, settings_path_for};

    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct RawQuietRepo {
        name: Option<String>,
        path: Option<String>,
        color: Option<String>,
        kind: Option<String>,
        cached_item_count: Option<usize>,
    }

    #[derive(Deserialize)]
    #[serde(default)]
    struct RawAppSettings {
        recent: Vec<String>,
        last: Option<String>,
        theme: String,
        language: String,
        space: String,
        view_mode: String,
        tile_scale: u32,
        reader_font_size: u32,
        reader_line_height: u32,
        reader_width: String,
        reader_font: String,
        reader_hl_color: String,
        reader_hl_style: String,
        reader_indent: bool,
        reader_default_mode: String,
        reader_show_annotations: bool,
        reader_show_captions: bool,
        reader_popout_w: Option<u32>,
        reader_popout_h: Option<u32>,
        sidebar_width: u32,
        clip_feed_width: u32,
        inspector_width: u32,
        quiet_library: Option<String>,
        quiet_folder: Option<String>,
        quiet_include_highlights: bool,
        obsidian_vault: Option<String>,
        obsidian_folder: Option<String>,
        export_target: Option<String>,
        quiet_repos: Vec<RawQuietRepo>,
        /// 旧版单路径配置：仅用于一次性向 `quiet_repos` 迁移，写回时不再序列化。
        quiet_gallery_path: Option<String>,
        translucent_glass: bool,
        ui_motion: bool,
        sidebar_show_tags: bool,
        clipboard_image_prompt: bool,
        cli_enabled: bool,
        cli_write_enabled: bool,
        auto_check_updates: bool,
        telemetry_enabled: bool,
        apple_photos_data_saver: bool,
        global_capture_hotkey: bool,
        gallery_inspector_open: bool,
        clips_inspector_open: bool,
        sort: String,
        sidebar_collapsed: bool,
        window_x: Option<i32>,
        window_y: Option<i32>,
        window_w: Option<u32>,
        window_h: Option<u32>,
        update_checked_at: Option<u64>,
        last_seen_version: Option<String>,
        extension_prompted: Option<String>,
        proxy_mode: String,
        proxy_url: String,
        video_volume: u8,
        video_muted: bool,
        video_playback_rate_x100: u16,
        video_auto_download_on_clip: bool,
        shortcut_overrides: BTreeMap<String, String>,
        translation: TranslationSettings,
    }

    impl Default for RawAppSettings {
        fn default() -> Self {
            let d = AppSettings::default();
            Self {
                recent: d.recent,
                last: d.last,
                theme: d.theme,
                language: d.language,
                space: d.space,
                view_mode: d.view_mode,
                tile_scale: d.tile_scale,
                reader_font_size: d.reader_font_size,
                reader_line_height: d.reader_line_height,
                reader_width: d.reader_width,
                reader_font: d.reader_font,
                reader_hl_color: d.reader_hl_color,
                reader_hl_style: d.reader_hl_style,
                reader_indent: d.reader_indent,
                reader_default_mode: d.reader_default_mode,
                reader_show_annotations: d.reader_show_annotations,
                reader_show_captions: d.reader_show_captions,
                reader_popout_w: d.reader_popout_w,
                reader_popout_h: d.reader_popout_h,
                sidebar_width: d.sidebar_width,
                clip_feed_width: d.clip_feed_width,
                inspector_width: d.inspector_width,
                quiet_library: d.quiet_library,
                quiet_folder: d.quiet_folder,
                quiet_include_highlights: d.quiet_include_highlights,
                obsidian_vault: d.obsidian_vault,
                obsidian_folder: d.obsidian_folder,
                export_target: d.export_target,
                quiet_repos: Vec::new(),
                quiet_gallery_path: None,
                translucent_glass: d.translucent_glass,
                ui_motion: d.ui_motion,
                sidebar_show_tags: d.sidebar_show_tags,
                clipboard_image_prompt: d.clipboard_image_prompt,
                cli_enabled: d.cli_enabled,
                cli_write_enabled: d.cli_write_enabled,
                auto_check_updates: d.auto_check_updates,
                telemetry_enabled: d.telemetry_enabled,
                apple_photos_data_saver: d.apple_photos_data_saver,
                global_capture_hotkey: super::legacy_global_capture_hotkey_default(),
                gallery_inspector_open: d.gallery_inspector_open,
                clips_inspector_open: d.clips_inspector_open,
                sort: d.sort,
                sidebar_collapsed: d.sidebar_collapsed,
                window_x: d.window_x,
                window_y: d.window_y,
                window_w: d.window_w,
                window_h: d.window_h,
                update_checked_at: d.update_checked_at,
                last_seen_version: d.last_seen_version,
                extension_prompted: d.extension_prompted,
                proxy_mode: d.proxy_mode,
                proxy_url: d.proxy_url,
                video_volume: d.video_volume,
                video_muted: d.video_muted,
                video_playback_rate_x100: d.video_playback_rate_x100,
                video_auto_download_on_clip: d.video_auto_download_on_clip,
                shortcut_overrides: d.shortcut_overrides,
                translation: d.translation,
            }
        }
    }

    fn migrate_legacy_quiet_path(repos: &mut Vec<QuietRepoSettings>, legacy_path: Option<String>) {
        if !repos.is_empty() {
            return;
        }
        if let Some(path) = legacy_path
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
        {
            let name = Path::new(&path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "Quiet".to_string());
            repos.push(QuietRepoSettings {
                name,
                path,
                color: None,
                kind: ExternalRepoKind::Quiet,
                cached_item_count: None,
            });
        }
    }

    /// 宽容字段级解析：当单个字段类型损坏时仍保留其余合法字段，不整份丢弃配置。
    fn parse_lenient_value(v: &Value) -> AppSettings {
        let mut s = AppSettings::default();
        let Some(obj) = v.as_object() else {
            return s;
        };
        // 能解析成 JSON 对象说明是已有配置文件：缺字段/字段损坏时沿用旧默认开启，
        // 只有全新安装（无文件）或整份损坏回退才走默认关闭。
        s.global_capture_hotkey = super::legacy_global_capture_hotkey_default();
        if let Some(arr) = obj.get("recent").and_then(Value::as_array) {
            s.recent = arr
                .iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect();
        }
        let get_str = |k: &str| obj.get(k).and_then(Value::as_str).map(ToOwned::to_owned);
        let get_u32 = |k: &str| {
            obj.get(k)
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
        };
        let get_i32 = |k: &str| {
            obj.get(k)
                .and_then(Value::as_i64)
                .and_then(|n| i32::try_from(n).ok())
        };
        let get_bool = |k: &str| obj.get(k).and_then(Value::as_bool);

        s.last = get_str("last");
        if let Some(v) = get_str("theme") {
            s.theme = v;
        }
        if let Some(v) = get_str("language") {
            s.language = v;
        }
        if let Some(v) = get_str("space") {
            s.space = v;
        }
        if let Some(v) = get_str("view_mode") {
            s.view_mode = v;
        }
        if let Some(v) = get_u32("tile_scale") {
            s.tile_scale = v;
        }
        if let Some(v) = get_u32("reader_font_size") {
            s.reader_font_size = v;
        }
        if let Some(v) = get_u32("reader_line_height") {
            s.reader_line_height = v;
        }
        if let Some(v) = get_str("reader_width") {
            s.reader_width = v;
        }
        if let Some(v) = get_str("reader_font") {
            s.reader_font = v;
        }
        if let Some(v) = get_str("reader_hl_color") {
            s.reader_hl_color = v;
        }
        if let Some(v) = get_str("reader_hl_style") {
            s.reader_hl_style = v;
        }
        if let Some(v) = get_bool("reader_indent") {
            s.reader_indent = v;
        }
        if let Some(v) = get_str("reader_default_mode") {
            s.reader_default_mode = v;
        }
        if let Some(v) = get_bool("reader_show_annotations") {
            s.reader_show_annotations = v;
        }
        if let Some(v) = get_bool("reader_show_captions") {
            s.reader_show_captions = v;
        }
        if let Some(v) = get_u32("sidebar_width") {
            s.sidebar_width = v;
        }
        if let Some(v) = get_u32("clip_feed_width") {
            s.clip_feed_width = v;
        }
        if let Some(v) = get_u32("inspector_width") {
            s.inspector_width = v;
        }
        s.quiet_library = get_str("quiet_library");
        s.quiet_folder = get_str("quiet_folder");
        s.obsidian_vault = get_str("obsidian_vault");
        s.obsidian_folder = get_str("obsidian_folder");
        s.export_target = get_str("export_target");
        if let Some(items) = obj.get("quiet_repos").and_then(Value::as_array) {
            for item in items {
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let path = item
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if !name.is_empty() && !path.is_empty() {
                    s.quiet_repos.push(QuietRepoSettings {
                        name: name.to_string(),
                        path: path.to_string(),
                        color: item
                            .get("color")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        kind: ExternalRepoKind::from_wire(
                            item.get("kind").and_then(Value::as_str).unwrap_or(""),
                        ),
                        cached_item_count: item
                            .get("cached_item_count")
                            .and_then(Value::as_u64)
                            .and_then(|n| usize::try_from(n).ok()),
                    });
                }
            }
        }
        migrate_legacy_quiet_path(&mut s.quiet_repos, get_str("quiet_gallery_path"));
        if let Some(v) = get_bool("quiet_include_highlights") {
            s.quiet_include_highlights = v;
        }
        if let Some(v) = get_bool("translucent_glass") {
            s.translucent_glass = v;
        }
        if let Some(v) = get_bool("ui_motion") {
            s.ui_motion = v;
        }
        if let Some(v) = get_bool("sidebar_show_tags") {
            s.sidebar_show_tags = v;
        }
        if let Some(v) = get_bool("clipboard_image_prompt") {
            s.clipboard_image_prompt = v;
        }
        if let Some(v) = get_bool("cli_enabled") {
            s.cli_enabled = v;
        }
        if let Some(v) = get_bool("cli_write_enabled") {
            s.cli_write_enabled = v;
        }
        if let Some(v) = get_bool("auto_check_updates") {
            s.auto_check_updates = v;
        }
        if let Some(v) = get_bool("telemetry_enabled") {
            s.telemetry_enabled = v;
        }
        if let Some(v) = get_bool("apple_photos_data_saver") {
            s.apple_photos_data_saver = v;
        }
        if let Some(v) = get_bool("global_capture_hotkey") {
            s.global_capture_hotkey = v;
        }
        if let Some(v) = get_bool("gallery_inspector_open") {
            s.gallery_inspector_open = v;
        }
        if let Some(v) = get_bool("clips_inspector_open") {
            s.clips_inspector_open = v;
        }
        if let Some(v) = get_str("sort") {
            s.sort = v;
        }
        if let Some(v) = get_bool("sidebar_collapsed") {
            s.sidebar_collapsed = v;
        }
        s.window_x = get_i32("window_x");
        s.window_y = get_i32("window_y");
        s.window_w = get_u32("window_w");
        s.window_h = get_u32("window_h");
        s.update_checked_at = obj.get("update_checked_at").and_then(Value::as_u64);
        s.last_seen_version = get_str("last_seen_version");
        s.extension_prompted = get_str("extension_prompted");
        if let Some(v) = get_str("proxy_mode") {
            s.proxy_mode = v;
        }
        if let Some(v) = get_str("proxy_url") {
            s.proxy_url = v;
        }
        if let Some(v) = get_u32("video_volume") {
            s.video_volume = v.min(100) as u8;
        }
        if let Some(v) = get_bool("video_muted") {
            s.video_muted = v;
        }
        if let Some(v) = get_u32("video_playback_rate_x100") {
            s.video_playback_rate_x100 = v.min(u16::MAX as u32) as u16;
        }
        if let Some(v) = get_bool("video_auto_download_on_clip") {
            s.video_auto_download_on_clip = v;
        }
        if let Some(map) = obj.get("shortcut_overrides").and_then(Value::as_object) {
            for (id, chord) in map {
                if let Some(chord) = chord.as_str() {
                    s.shortcut_overrides.insert(id.clone(), chord.to_string());
                }
            }
        }
        if let Some(value) = obj.get("translation") {
            if let Ok(translation) = serde_json::from_value::<TranslationSettings>(value.clone()) {
                s.translation = translation;
            }
        }
        s.normalize();
        s
    }

    /// 用标准 `serde_json` 解析设置文本，自动迁移旧字段并规范化边界。
    pub fn parse_settings_json(text: &str) -> AppSettings {
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return AppSettings::default();
        };
        // 设置文件必须是 JSON 对象；数组标量等损坏内容按全新默认处理，
        // 不能让 serde 把空数组误当作「缺字段的旧配置」。
        if !value.is_object() {
            return AppSettings::default();
        }
        if let Ok(raw) = serde_json::from_value::<RawAppSettings>(value.clone()) {
            let mut repos: Vec<QuietRepoSettings> = raw
                .quiet_repos
                .into_iter()
                .filter_map(|r| {
                    let name = r.name?.trim().to_string();
                    let path = r.path?.trim().to_string();
                    (!name.is_empty() && !path.is_empty()).then_some(QuietRepoSettings {
                        name,
                        path,
                        color: r.color,
                        kind: ExternalRepoKind::from_wire(r.kind.as_deref().unwrap_or("")),
                        cached_item_count: r.cached_item_count,
                    })
                })
                .collect();
            migrate_legacy_quiet_path(&mut repos, raw.quiet_gallery_path);
            let mut s = AppSettings {
                recent: raw.recent,
                last: raw.last,
                theme: raw.theme,
                language: raw.language,
                space: raw.space,
                view_mode: raw.view_mode,
                tile_scale: raw.tile_scale,
                reader_font_size: raw.reader_font_size,
                reader_line_height: raw.reader_line_height,
                reader_width: raw.reader_width,
                reader_font: raw.reader_font,
                reader_hl_color: raw.reader_hl_color,
                reader_hl_style: raw.reader_hl_style,
                reader_indent: raw.reader_indent,
                reader_default_mode: raw.reader_default_mode,
                reader_show_annotations: raw.reader_show_annotations,
                reader_show_captions: raw.reader_show_captions,
                reader_popout_w: raw.reader_popout_w,
                reader_popout_h: raw.reader_popout_h,
                sidebar_width: raw.sidebar_width,
                clip_feed_width: raw.clip_feed_width,
                inspector_width: raw.inspector_width,
                quiet_library: raw.quiet_library,
                quiet_folder: raw.quiet_folder,
                quiet_include_highlights: raw.quiet_include_highlights,
                obsidian_vault: raw.obsidian_vault,
                obsidian_folder: raw.obsidian_folder,
                export_target: raw.export_target,
                quiet_repos: repos,
                translucent_glass: raw.translucent_glass,
                ui_motion: raw.ui_motion,
                sidebar_show_tags: raw.sidebar_show_tags,
                clipboard_image_prompt: raw.clipboard_image_prompt,
                cli_enabled: raw.cli_enabled,
                cli_write_enabled: raw.cli_write_enabled,
                auto_check_updates: raw.auto_check_updates,
                telemetry_enabled: raw.telemetry_enabled,
                apple_photos_data_saver: raw.apple_photos_data_saver,
                global_capture_hotkey: raw.global_capture_hotkey,
                gallery_inspector_open: raw.gallery_inspector_open,
                clips_inspector_open: raw.clips_inspector_open,
                sort: raw.sort,
                sidebar_collapsed: raw.sidebar_collapsed,
                window_x: raw.window_x,
                window_y: raw.window_y,
                window_w: raw.window_w,
                window_h: raw.window_h,
                update_checked_at: raw.update_checked_at,
                last_seen_version: raw.last_seen_version,
                extension_prompted: raw.extension_prompted,
                proxy_mode: raw.proxy_mode,
                proxy_url: raw.proxy_url,
                video_volume: raw.video_volume,
                video_muted: raw.video_muted,
                video_playback_rate_x100: raw.video_playback_rate_x100,
                video_auto_download_on_clip: raw.video_auto_download_on_clip,
                shortcut_overrides: raw.shortcut_overrides,
                translation: raw.translation,
            };
            s.normalize();
            return s;
        }
        // 单个字段类型异常时回退字段级宽容解析，保证不丢配置、不崩。
        parse_lenient_value(&value)
    }

    /// 从指定文件路径加载设置；文件不可读时返回默认值。
    pub fn load_from(path: &Path) -> AppSettings {
        let Ok(text) = fs::read_to_string(path) else {
            return AppSettings::default();
        };
        parse_settings_json(&text)
    }

    pub(crate) fn inherit_dev_external_repos(
        mut dev: AppSettings,
        release: AppSettings,
    ) -> AppSettings {
        if dev.quiet_repos.is_empty() {
            dev.quiet_repos = release.quiet_repos;
        }
        dev
    }

    /// 按运行身份加载设置（正式版支持旧 `tuxia` 目录一次性迁移，开发版绝不回退）。
    pub fn load_for_edition(edition: Edition) -> AppSettings {
        if let Some(p) = settings_path_for(edition.app_dir()) {
            if p.is_file() {
                let mut settings = load_from(&p);
                // 开发版使用独立设置目录，但外部仓库是用户主动挂载的只读路径。
                // 启动脚本通常只播种 last/recent，不能因此让开发版看不到已挂载的
                // Quiet、Obsidian 或本机文件夹。只继承来源定义，不继承正式库路径或界面设置。
                if edition == Edition::Dev && settings.quiet_repos.is_empty() {
                    if let Some(release_path) = settings_path_for(Edition::Release.app_dir()) {
                        settings = inherit_dev_external_repos(settings, load_from(&release_path));
                    }
                }
                return settings;
            }
        }
        if let Some(legacy) = legacy_settings_path(edition) {
            if legacy.is_file() {
                return load_from(&legacy);
            }
        }
        AppSettings::default()
    }

    /// 将设置原子写入指定文件路径（临时文件 + `sync_all` + `rename`）。
    pub fn save_to(path: &Path, settings: &AppSettings) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut normalized = settings.clone();
        normalized.normalize();
        let body = serde_json::to_string(&normalized)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let tmp = path.with_extension("json.tmp");
        let res = (|| -> std::io::Result<()> {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(body.as_bytes())?;
            f.sync_all()?;
            fs::rename(&tmp, path)
        })();
        if res.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        res
    }

    /// 按运行身份保存设置到对应目录的 `settings.json`。
    pub fn save_for_edition(edition: Edition, settings: &AppSettings) {
        let Some(p) = settings_path_for(edition.app_dir()) else {
            return;
        };
        let _ = save_to(&p, settings);
    }
}

#[cfg(not(target_family = "wasm"))]
pub use io_impl::{load_for_edition, load_from, parse_settings_json, save_for_edition, save_to};

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn dev_inherits_only_external_repo_definitions_when_empty() {
        let mut dev = AppSettings::default();
        dev.last = Some("/dev/library".into());
        let mut release = AppSettings::default();
        release.quiet_repos.push(QuietRepoSettings {
            name: "Quiet".into(),
            path: "/external/quiet".into(),
            color: None,
            kind: ExternalRepoKind::Quiet,
            cached_item_count: Some(3),
        });

        let seeded = super::io_impl::inherit_dev_external_repos(dev, release);
        assert_eq!(seeded.last.as_deref(), Some("/dev/library"));
        assert_eq!(seeded.quiet_repos.len(), 1);
        assert_eq!(seeded.quiet_repos[0].path, "/external/quiet");
    }

    #[test]
    fn inspector_width_defaults_and_bounds() {
        assert_eq!(
            parse_settings_json("{}").inspector_width,
            INSPECTOR_WIDTH_DEFAULT
        );
        for (value, expected) in [
            (1, INSPECTOR_WIDTH_MIN),
            (352, 352),
            (9000, INSPECTOR_WIDTH_MAX),
        ] {
            let s = parse_settings_json(&format!(r#"{{"inspector_width":{value}}}"#));
            assert_eq!(s.inspector_width, expected);
            let json = serde_json::to_string(&s).unwrap();
            assert_eq!(parse_settings_json(&json).inspector_width, expected);
        }
    }

    #[test]
    fn serde_roundtrip_and_legacy_defaults_compatible() {
        let old = r#"{"recent":["/tmp/a"],"last":"/tmp/lib","theme":"light","space":"clips","view_mode":"waterfall","tile_scale":215,"reader_font_size":15,"reader_line_height":175,"reader_width":"medium","sidebar_width":224,"clip_feed_width":336,"quiet_library":null,"quiet_folder":null,"quiet_include_highlights":true}"#;
        let s = parse_settings_json(old);
        assert!(s.translucent_glass);
        assert!(!s.cli_enabled);
        assert!(s.auto_check_updates);
        assert!(s.telemetry_enabled, "旧配置缺省必须默认开启匿名统计");
        let off = parse_settings_json(r#"{"telemetry_enabled":false}"#);
        assert!(!off.telemetry_enabled);
        assert!(s.gallery_inspector_open);
        assert!(!s.clips_inspector_open);
        assert_eq!(s.reader_font, "system");
        assert!(!s.reader_indent);
        assert_eq!(s.last.as_deref(), Some("/tmp/lib"));

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let mut custom = AppSettings::default();
        custom.remember("/Users/alice/Pictures/灵感");
        custom.reader_font = "kai".into();
        custom.reader_indent = true;
        custom.cli_enabled = true;
        custom.window_x = Some(-1920);
        custom.window_y = Some(-40);
        custom.window_w = Some(1360);
        custom.window_h = Some(860);
        save_to(&file, &custom).unwrap();
        let raw = fs::read_to_string(&file).unwrap();
        assert!(!raw.contains("quiet_gallery_path"));
        assert!(raw.contains("\"cli_enabled\":true"));
        assert_eq!(load_from(&file), custom);
    }

    #[test]
    fn legacy_always_on_top_field_is_ignored_without_losing_other_fields() {
        // 旧版 `settings.json` 里的 `always_on_top` 已废弃：必须静默忽略，
        // 即使类型损坏也不能拖垮整份设置。
        let legacy = parse_settings_json(
            r#"{"always_on_top":true,"theme":"dark","last":"/Users/alice/Pictures"}"#,
        );
        assert_eq!(legacy.theme, "dark");
        assert_eq!(legacy.last.as_deref(), Some("/Users/alice/Pictures"));

        let mistyped = parse_settings_json(r#"{"always_on_top":"yes","theme":"dark"}"#);
        assert_eq!(mistyped.theme, "dark");

        // 再次保存时该字段不得被写回，避免旧配置残留死字段。
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        fs::write(&file, r#"{"theme":"dark","always_on_top":true}"#).unwrap();
        let loaded = load_from(&file);
        assert_eq!(loaded.theme, "dark");
        let raw = serde_json::to_string(&loaded).unwrap();
        assert!(!raw.contains("always_on_top"));
    }

    #[test]
    fn legacy_quiet_gallery_path_and_bad_field_types_are_handled_safely() {
        let legacy = r#"{"quiet_gallery_path":"/Users/alice/Documents/Quiet.md"}"#;
        let s = parse_settings_json(legacy);
        assert_eq!(s.quiet_repos.len(), 1);
        assert_eq!(s.quiet_repos[0].name, "Quiet.md");

        // 单个字段类型错误时回退默认值且不影响其它合法字段。
        let mistyped = r#"{"cli_enabled":"true","last":"/tmp/ok","reader_font":"bogus","reader_font_size":999}"#;
        let s = parse_settings_json(mistyped);
        assert!(!s.cli_enabled);
        assert_eq!(s.last.as_deref(), Some("/tmp/ok"));
        assert_eq!(s.reader_font, "system");
        assert_eq!(s.reader_font_size, 22);
    }

    #[test]
    fn quiet_repo_color_survives_reload_and_old_settings_default_to_none() {
        let old = parse_settings_json(r#"{"quiet_repos":[{"name":"Quiet","path":"/tmp/quiet"}]}"#);
        assert_eq!(old.quiet_repos[0].color, None);
        let colored = parse_settings_json(
            r##"{"quiet_repos":[{"name":"Quiet","path":"/tmp/quiet","color":"#aabbcc"}]}"##,
        );
        assert_eq!(colored.quiet_repos[0].color.as_deref(), Some("#AABBCC"));
        let raw = serde_json::to_string(&colored).unwrap();
        assert_eq!(parse_settings_json(&raw).quiet_repos, colored.quiet_repos);
        let fallback = parse_settings_json(
            r##"{"cli_enabled":"bad","quiet_repos":[{"name":"Quiet","path":"/tmp/quiet","color":"#123456"}]}"##,
        );
        assert_eq!(fallback.quiet_repos[0].color.as_deref(), Some("#123456"));
    }

    #[test]
    fn external_repo_kind_defaults_to_quiet_and_round_trips_all_kinds() {
        // 旧配置没有 kind：必须仍按 Quiet 读出，已有挂载记录不丢。
        let old =
            parse_settings_json(r#"{"quiet_repos":[{"name":"Quiet.md","path":"/tmp/quiet"}]}"#);
        assert_eq!(old.quiet_repos.len(), 1);
        assert_eq!(old.quiet_repos[0].kind, ExternalRepoKind::Quiet);

        let all = parse_settings_json(
            r#"{"quiet_repos":[
                {"name":"Quiet.md","path":"/tmp/q","kind":"quiet"},
                {"name":"SecondBrain","path":"/tmp/ob","kind":"obsidian"},
                {"name":"PhotoRefs","path":"/tmp/pics","kind":"local-folder"},
                {"name":"Eagle 素材","path":"/tmp/assets.library","kind":"eagle"},
                {"name":"Apple 照片","path":"apple-photos://library","kind":"apple-photos"},
                {"name":"Logseq 素材","path":"/tmp/logseq/assets","kind":"logseq"},
                {"name":"思源素材","path":"/tmp/siyuan/data/assets","kind":"siyuan"},
                {"name":"截图","path":"/tmp/shots","kind":"screenshots"},
                {"name":"Telegram","path":"/tmp/tg","kind":"telegram"}
            ]}"#,
        );
        let kinds: Vec<_> = all.quiet_repos.iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            vec![
                ExternalRepoKind::Quiet,
                ExternalRepoKind::Obsidian,
                ExternalRepoKind::Folder,
                ExternalRepoKind::Eagle,
                ExternalRepoKind::ApplePhotos,
                ExternalRepoKind::Logseq,
                ExternalRepoKind::SiYuan,
                ExternalRepoKind::Screenshots,
                ExternalRepoKind::Telegram
            ]
        );

        // 序列化后重新解析，各类型都不漂移；Eagle 的路径按普通目录保留。
        let raw = serde_json::to_string(&all).unwrap();
        assert!(raw.contains("\"kind\":\"obsidian\""));
        assert!(raw.contains("\"kind\":\"folder\""));
        assert!(raw.contains("\"kind\":\"eagle\""));
        assert!(raw.contains("\"kind\":\"apple-photos\""));
        assert!(raw.contains("\"kind\":\"logseq\""));
        assert!(raw.contains("\"kind\":\"siyuan\""));
        assert!(raw.contains("\"kind\":\"screenshots\""));
        assert!(raw.contains("\"kind\":\"telegram\""));
        assert_eq!(parse_settings_json(&raw).quiet_repos, all.quiet_repos);

        // Eagle 别名解析与路径回读。
        for alias in ["eagle", "eagle-library", "EAGLE_LIBRARY", "eagle.library"] {
            let parsed = parse_settings_json(&format!(
                r#"{{"quiet_repos":[{{"name":"Eagle","path":"/tmp/e.library","kind":"{alias}"}}]}}"#
            ));
            assert_eq!(
                parsed.quiet_repos[0].kind,
                ExternalRepoKind::Eagle,
                "{alias}"
            );
            assert_eq!(parsed.quiet_repos[0].path, "/tmp/e.library");
        }

        // Apple 照片只读源归一化固定占位路径；别名与旧字段同样兼容。
        let aliased = parse_settings_json(
            r#"{"quiet_repos":[{"name":"Photos","path":"/tmp/ignored","kind":"apple_photos"}]}"#,
        );
        assert_eq!(aliased.quiet_repos[0].kind, ExternalRepoKind::ApplePhotos);
        assert_eq!(aliased.quiet_repos[0].path, super::APPLE_PHOTOS_REPO_PATH);

        // 未知类型不报错、优雅回退 Quiet；宽容解析路径同样生效。
        let unknown = parse_settings_json(
            r##"{"cli_enabled":"bad","quiet_repos":[{"name":"X","path":"/tmp/x","kind":"dropbox"}]}"##,
        );
        assert_eq!(unknown.quiet_repos[0].kind, ExternalRepoKind::Quiet);
    }

    #[test]
    fn proxy_settings_default_system_and_normalize_manual_url() {
        // 旧配置没有代理字段：默认跟随系统，地址为空。
        let old = r#"{"theme":"light"}"#;
        let s = parse_settings_json(old);
        assert_eq!(s.proxy_mode, "system");
        assert_eq!(s.proxy_url, "");
        assert_eq!(s.proxy_config().mode, crate::net::ProxyMode::System);

        let manual = r#"{"proxy_mode":"manual","proxy_url":"  http://127.0.0.1:7890  "}"#;
        let s = parse_settings_json(manual);
        assert_eq!(s.proxy_mode, "manual");
        assert_eq!(s.proxy_url, "http://127.0.0.1:7890");
        assert_eq!(s.proxy_config().mode, crate::net::ProxyMode::Manual);

        // 非 manual 模式不保留地址；未知模式回退跟随系统。
        let direct = r#"{"proxy_mode":"direct","proxy_url":"http://127.0.0.1:7890"}"#;
        let s = parse_settings_json(direct);
        assert_eq!(s.proxy_mode, "direct");
        assert_eq!(s.proxy_url, "");

        let bogus = r#"{"proxy_mode":"turbo","proxy_url":"x"}"#;
        let s = parse_settings_json(bogus);
        assert_eq!(s.proxy_mode, "system");
        assert_eq!(s.proxy_url, "");
    }

    #[test]
    fn video_playback_prefs_persist_and_normalize_safely() {
        let old = parse_settings_json(r#"{"theme":"light"}"#);
        assert_eq!(old.video_volume, 75);
        assert!(!old.video_muted);
        assert_eq!(old.video_playback_rate_x100, 100);

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let mut custom = AppSettings::default();
        custom.video_volume = 42;
        custom.video_muted = true;
        custom.video_playback_rate_x100 = 150;
        save_to(&file, &custom).unwrap();
        let loaded = load_from(&file);
        assert_eq!(loaded.video_volume, 42);
        assert!(loaded.video_muted);
        assert_eq!(loaded.video_playback_rate_x100, 150);

        // 越界与非法值自动钳制/就近归档；字段损坏走宽容路径。
        let clamped = parse_settings_json(
            r#"{"video_volume":250,"video_muted":true,"video_playback_rate_x100":140}"#,
        );
        assert_eq!(clamped.video_volume, 100);
        assert!(clamped.video_muted);
        assert_eq!(clamped.video_playback_rate_x100, 150);

        let lenient = parse_settings_json(
            r#"{"cli_enabled":"bad","video_volume":60,"video_muted":true,"video_playback_rate_x100":125}"#,
        );
        assert_eq!(lenient.video_volume, 60);
        assert!(lenient.video_muted);
        assert_eq!(lenient.video_playback_rate_x100, 125);
    }
    #[test]
    fn quiet_repo_cached_item_count_is_optional_and_round_trips() {
        // 旧配置没有 cached_item_count：必须兼容读出 None，不丢挂载记录。
        let old = parse_settings_json(r#"{"quiet_repos":[{"name":"Quiet","path":"/tmp/quiet"}]}"#);
        assert_eq!(old.quiet_repos[0].cached_item_count, None);

        // 新配置写入数量后往返不丢；宽容解析路径同样保留。
        let mut s = AppSettings::default();
        s.quiet_repos = vec![QuietRepoSettings {
            name: "Pics".into(),
            path: "/tmp/pics".into(),
            color: None,
            kind: ExternalRepoKind::Folder,
            cached_item_count: Some(42),
        }];
        let raw = serde_json::to_string(&s).unwrap();
        assert!(raw.contains("\"cached_item_count\":42"));
        assert_eq!(
            parse_settings_json(&raw).quiet_repos[0].cached_item_count,
            Some(42)
        );

        let lenient = parse_settings_json(
            r##"{"cli_enabled":"bad","quiet_repos":[{"name":"Pics","path":"/tmp/pics","cached_item_count":7}]}"##,
        );
        assert_eq!(lenient.quiet_repos[0].cached_item_count, Some(7));
        let bad = parse_settings_json(
            r#"{"quiet_repos":[{"name":"Pics","path":"/tmp/pics","cached_item_count":"many"}]}"#,
        );
        assert_eq!(bad.quiet_repos[0].cached_item_count, None);
    }

    #[test]
    fn shortcut_overrides_default_empty_and_round_trip() {
        let old = parse_settings_json(r#"{"theme":"light"}"#);
        assert!(old.shortcut_overrides.is_empty());

        let mut custom = AppSettings::default();
        custom
            .shortcut_overrides
            .insert("search.panel".into(), "mod+shift+k".into());
        let raw = serde_json::to_string(&custom).unwrap();
        let loaded = parse_settings_json(&raw);
        assert_eq!(
            loaded
                .shortcut_overrides
                .get("search.panel")
                .map(String::as_str),
            Some("mod+shift+k")
        );

        let lenient = parse_settings_json(
            r#"{"cli_enabled":"bad","shortcut_overrides":{"panel.sidebar":"  mod+b  ","bad":7}}"#,
        );
        assert_eq!(
            lenient
                .shortcut_overrides
                .get("panel.sidebar")
                .map(String::as_str),
            Some("mod+b")
        );
        assert!(!lenient.shortcut_overrides.contains_key("bad"));
    }

    #[test]
    fn v9_prefs_default_on_for_legacy_and_round_trip() {
        let old = parse_settings_json(r#"{"theme":"dark","reader_font_size":16}"#);
        assert!(old.ui_motion);
        assert!(old.sidebar_show_tags);
        assert!(old.clipboard_image_prompt);
        assert!(old.reader_show_annotations);
        assert!(old.reader_show_captions);
        assert_eq!(old.reader_default_mode, "clean");

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let mut custom = AppSettings::default();
        custom.ui_motion = false;
        custom.sidebar_show_tags = false;
        custom.clipboard_image_prompt = false;
        custom.reader_default_mode = "snapshot".to_string();
        custom.reader_show_annotations = false;
        custom.reader_show_captions = false;
        save_to(&file, &custom).unwrap();
        let loaded = load_from(&file);
        assert!(!loaded.ui_motion);
        assert!(!loaded.sidebar_show_tags);
        assert!(!loaded.clipboard_image_prompt);
        assert_eq!(loaded.reader_default_mode, "snapshot");
        assert!(!loaded.reader_show_annotations);
        assert!(!loaded.reader_show_captions);

        // 宽容解析：单个字段类型损坏时其余合法开关仍照读。
        let lenient = parse_settings_json(
            r#"{"ui_motion":"bad","sidebar_show_tags":false,"reader_default_mode":"weird","reader_show_captions":false}"#,
        );
        assert!(lenient.ui_motion);
        assert!(!lenient.sidebar_show_tags);
        assert!(lenient.clipboard_image_prompt);
        assert_eq!(lenient.reader_default_mode, "clean");
        assert!(!lenient.reader_show_captions);
    }

    #[test]
    fn global_capture_hotkey_defaults_off_for_new_users_and_keeps_legacy_behavior() {
        assert!(
            !AppSettings::default().global_capture_hotkey,
            "全新安装默认关闭"
        );
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.json");
        assert!(
            !load_from(&missing).global_capture_hotkey,
            "无配置文件默认关闭"
        );

        // 显式开/关：严格解析与宽容解析都照读。
        assert!(parse_settings_json(r#"{"global_capture_hotkey":true}"#).global_capture_hotkey);
        assert!(!parse_settings_json(r#"{"global_capture_hotkey":false}"#).global_capture_hotkey);
        assert!(
            parse_settings_json(r#"{"cli_enabled":"bad","global_capture_hotkey":true}"#)
                .global_capture_hotkey
        );
        assert!(
            !parse_settings_json(r#"{"cli_enabled":"bad","global_capture_hotkey":false}"#)
                .global_capture_hotkey
        );

        // 合法旧配置缺字段：严格路径与宽容路径都沿用旧默认开启。
        assert!(
            parse_settings_json(r#"{"theme":"light","shortcut_overrides":{}}"#)
                .global_capture_hotkey
        );
        assert!(parse_settings_json(r#"{"cli_enabled":"bad"}"#).global_capture_hotkey);
        let direct: AppSettings = serde_json::from_str(r#"{"theme":"light"}"#).unwrap();
        assert!(
            direct.global_capture_hotkey,
            "直接反序列化缺字段同样沿用旧默认"
        );
        // 单个热键字段类型损坏：宽容解析按旧默认兜底，不拖垮其它合法字段。
        let damaged = parse_settings_json(r#"{"global_capture_hotkey":"yes","theme":"dark"}"#);
        assert!(damaged.global_capture_hotkey);
        assert_eq!(damaged.theme, "dark");

        // 整份配置损坏/不可解析：回退全新默认关闭。
        assert!(!parse_settings_json("not json").global_capture_hotkey);
        assert!(!parse_settings_json("[]").global_capture_hotkey);
        assert!(!parse_settings_json("").global_capture_hotkey);

        // 重启回读：显式写入后保持原值，不再被旧默认改写。
        for value in [false, true] {
            let file = dir.path().join(format!("roundtrip-{value}.json"));
            let mut custom = AppSettings::default();
            custom.global_capture_hotkey = value;
            save_to(&file, &custom).unwrap();
            let raw = fs::read_to_string(&file).unwrap();
            assert!(raw.contains(&format!(r#""global_capture_hotkey":{value}"#)));
            assert_eq!(load_from(&file).global_capture_hotkey, value);
        }
    }

    #[test]
    fn video_auto_download_defaults_off_and_roundtrips() {
        let old = parse_settings_json(r#"{"theme":"light"}"#);
        assert!(
            !old.video_auto_download_on_clip,
            "旧库缺省必须默认关闭自动离线下载"
        );
        assert!(!AppSettings::default().video_auto_download_on_clip);
        let lenient =
            parse_settings_json(r#"{"video_auto_download_on_clip":"yes","theme":"dark"}"#);
        assert!(!lenient.video_auto_download_on_clip);
        assert_eq!(lenient.theme, "dark");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let mut custom = AppSettings::default();
        custom.video_auto_download_on_clip = true;
        save_to(&file, &custom).unwrap();
        let raw = fs::read_to_string(&file).unwrap();
        assert!(raw.contains(r#""video_auto_download_on_clip":true"#));
        assert!(load_from(&file).video_auto_download_on_clip);
    }
}
