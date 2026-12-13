//! 应用设置：最近库列表、上次图库及界面偏好（主题/视图/缩略图密度），跨平台持久化。
//!
//! 存储位置（正式版，路径保持不变）：
//! - macOS:   `~/Library/Application Support/fullfold/settings.json`
//! - Windows: `%APPDATA%\fullfold\settings.json`
//! - Linux:   `$XDG_CONFIG_HOME/fullfold/settings.json`（回退 `~/.config/fullfold/settings.json`）
//!
//! 开发版（Fullfold Dev）改用独立的 `fullfold-dev` 目录：首次启动没有 `last`/`recent`，
//! 不会自动打开正式版的真实图库。旧 `tuxia` 目录只对正式版做一次性迁移。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// 已导入的 Quiet 仓库（只读图库来源）：quiet 库名 + 库根路径，顺序即侧栏顺序。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuietRepoSettings {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub recent: Vec<String>,
    pub last: Option<String>,
    pub theme: String,
    pub space: String,
    pub view_mode: String,
    pub tile_scale: u32,
    pub reader_font_size: u32,
    pub reader_line_height: u32,
    pub reader_width: String,
    /// 纯净阅读字体预设：`system`（默认）/ `serif` / `kai` / `round`。
    /// 存预设名而不是平台字体名，跨平台共用同一份设置。
    pub reader_font: String,
    /// 正文首行缩进两字（渲染层，默认关闭）。
    pub reader_indent: bool,
    pub sidebar_width: u32,
    pub clip_feed_width: u32,
    pub quiet_library: Option<String>,
    pub quiet_folder: Option<String>,
    pub quiet_include_highlights: bool,
    /// Quiet 图库：用户通过「+ → 导入 Quiet 仓库…」挑选的库列表（只读浏览来源）。
    pub quiet_repos: Vec<QuietRepoSettings>,
    /// 「透明玻璃效果」开关：默认开启；关闭后在 macOS 也退回纯净不透明底色。
    pub translucent_glass: bool,
    /// 命令行总开关，与 `fullfold-cli` 共用该字段（缺省 false）。
    pub cli_enabled: bool,
    /// 启动时自动检查更新（缺省 true）。
    pub auto_check_updates: bool,
    /// 图库空间是否默认展开右侧检查器（缺省 true）。
    pub gallery_inspector_open: bool,
    /// 剪藏空间是否展开右侧信息栏（缺省 false；与图库一样跨启动记住）。
    pub clips_inspector_open: bool,
    /// 列表排序方式（`Sort::as_str` 的稳定名称，缺省 `added-desc`）。
    pub sort: String,
    /// 左侧栏是否收起（缺省 false = 展开）。
    pub sidebar_collapsed: bool,
    /// 上次窗口位置与尺寸（逻辑像素）；四个字段齐全才恢复，缺一即回退居中。
    pub window_x: Option<i32>,
    pub window_y: Option<i32>,
    pub window_w: Option<u32>,
    pub window_h: Option<u32>,
    /// 上次检查更新的 Unix 时间戳（秒），用于 12 小时节流与跨启动记忆。
    pub update_checked_at: Option<u64>,
    /// 上次已读过「新版本亮点」的版本号；`None` 表示老配置首次引入该字段。
    pub last_seen_version: Option<String>,
    /// 已提示过的旧插件批次签名（内置版本 + 各浏览器版本）；同一批只提示一次。
    pub extension_prompted: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            recent: Vec::new(),
            last: None,
            theme: "light".to_string(),
            space: "clips".to_string(),
            view_mode: "waterfall".to_string(),
            tile_scale: 215,
            reader_font_size: 15,
            reader_line_height: 175,
            reader_width: "medium".to_string(),
            reader_font: "system".to_string(),
            reader_indent: false,
            sidebar_width: 224,
            clip_feed_width: 336,
            quiet_library: None,
            quiet_folder: None,
            quiet_include_highlights: true,
            quiet_repos: Vec::new(),
            translucent_glass: true,
            cli_enabled: false,
            auto_check_updates: true,
            gallery_inspector_open: true,
            clips_inspector_open: false,
            sort: "added-desc".to_string(),
            sidebar_collapsed: false,
            window_x: None,
            window_y: None,
            window_w: None,
            window_h: None,
            update_checked_at: None,
            last_seen_version: None,
            extension_prompted: None,
        }
    }
}

fn path_for(app_dir: &str) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join(app_dir)
                .join("settings.json"),
        )
    }
    #[cfg(target_os = "windows")]
    {
        let appdata = std::env::var_os("APPDATA")?;
        Some(PathBuf::from(appdata).join(app_dir).join("settings.json"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return Some(PathBuf::from(xdg).join(app_dir).join("settings.json"));
            }
        }
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join(".config")
                .join(app_dir)
                .join("settings.json"),
        )
    }
}

#[cfg(not(target_family = "wasm"))]
fn path() -> Option<PathBuf> {
    // 目录名由身份决定：正式版 `fullfold`，开发版 `fullfold-dev`。
    path_for(crate::edition::current().app_dir())
}

/// 配置目录（`settings.json` 所在目录）：更新待办 / 安装结果等旁路文件也放这里。
#[cfg(not(target_family = "wasm"))]
pub fn config_dir() -> Option<PathBuf> {
    path().and_then(|p| p.parent().map(Path::to_path_buf))
}

/// 网页演示没有本地配置目录（偏好只在本次页面会话内生效）。
#[cfg(target_family = "wasm")]
pub fn config_dir() -> Option<PathBuf> {
    None
}

/// 旧 `tuxia` 设置只在正式版做一次性迁移。
///
/// 开发版绝不能借迁移之名读到正式版的 `last`/`recent`，否则又会自动打开真实图库。
#[cfg(not(target_family = "wasm"))]
fn legacy_path(edition: crate::edition::Edition) -> Option<PathBuf> {
    if edition == crate::edition::Edition::Release {
        path_for("tuxia")
    } else {
        None
    }
}

#[cfg(target_family = "wasm")]
pub fn load() -> Settings {
    // 网页演示：固定落在图库空间、关闭桌面玻璃效果；偏好不落盘。
    Settings {
        space: "gallery".to_string(),
        translucent_glass: false,
        ..Settings::default()
    }
}

#[cfg(not(target_family = "wasm"))]
pub fn load() -> Settings {
    let edition = crate::edition::current();
    if let Some(p) = path_for(edition.app_dir()) {
        if p.is_file() {
            return load_from(&p);
        }
    }
    // 兼容从旧配置目录迁移，不丢失上次打开的库与偏好；开发版不做迁移。
    if let Some(legacy) = legacy_path(edition) {
        if legacy.is_file() {
            return load_from(&legacy);
        }
    }
    Settings::default()
}

#[cfg(not(target_family = "wasm"))]
fn load_from(p: &Path) -> Settings {
    let Ok(text) = fs::read_to_string(p) else {
        return Settings::default();
    };
    parse_settings_json(&text)
}

fn extract_strings(s: &str) -> Vec<String> {
    let cs: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        if cs[i] == '"' {
            let mut buf = String::new();
            i += 1;
            while i < cs.len() {
                let c = cs[i];
                if c == '\\' && i + 1 < cs.len() {
                    match cs[i + 1] {
                        '"' => buf.push('"'),
                        '\\' => buf.push('\\'),
                        'n' => buf.push('\n'),
                        other => {
                            buf.push('\\');
                            buf.push(other);
                        }
                    }
                    i += 2;
                    continue;
                }
                if c == '"' {
                    break;
                }
                buf.push(c);
                i += 1;
            }
            out.push(buf);
        }
        i += 1;
    }
    out
}

fn extract_string_field(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let idx = text.rfind(&needle)?;
    let tail = text[idx + needle.len()..]
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    if tail.starts_with("null") {
        return None;
    }
    extract_strings(tail).into_iter().next()
}

fn extract_u32_field(text: &str, key: &str) -> Option<u32> {
    let needle = format!("\"{key}\"");
    let idx = text.rfind(&needle)?;
    let tail = text[idx + needle.len()..]
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn extract_u64_field(text: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\"");
    let idx = text.rfind(&needle)?;
    let tail = text[idx + needle.len()..]
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn extract_i32_field(text: &str, key: &str) -> Option<i32> {
    let needle = format!("\"{key}\"");
    let idx = text.rfind(&needle)?;
    let tail = text[idx + needle.len()..]
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    let mut end = 0;
    for (i, c) in tail.char_indices() {
        if c == '-' || c.is_ascii_digit() {
            end = i + c.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    tail[..end].parse().ok()
}

fn extract_bool_field(text: &str, key: &str) -> Option<bool> {
    let needle = format!("\"{key}\"");
    let idx = text.rfind(&needle)?;
    let tail = text[idx + needle.len()..]
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    if tail.starts_with("true") {
        Some(true)
    } else if tail.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

/// 解析 `quiet_repos` 数组：跳过缺名/缺路径的坏条目，保持写入顺序。
fn extract_quiet_repos(text: &str) -> Vec<QuietRepoSettings> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let Some(items) = value.get("quiet_repos").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let path = item
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if name.is_empty() || path.is_empty() {
            continue;
        }
        out.push(QuietRepoSettings { name, path });
    }
    out
}

fn parse_settings_json(text: &str) -> Settings {
    let mut s = Settings::default();
    if let Some(start) = text.find('[') {
        if let Some(end) = text[start..].find(']') {
            s.recent = extract_strings(&text[start..=start + end]);
        }
    }
    s.last = extract_string_field(text, "last").filter(|v| !v.trim().is_empty());
    if let Some(theme) = extract_string_field(text, "theme") {
        if matches!(theme.as_str(), "light" | "dark" | "system") {
            s.theme = theme;
        }
    }
    if let Some(space) = extract_string_field(text, "space") {
        if matches!(space.as_str(), "clips" | "gallery") {
            s.space = space;
        }
    }
    if let Some(vm) = extract_string_field(text, "view_mode") {
        if matches!(vm.as_str(), "waterfall" | "rows" | "list") {
            s.view_mode = vm;
        }
    }
    if let Some(scale) = extract_u32_field(text, "tile_scale") {
        s.tile_scale = scale.clamp(140, 360);
    }
    if let Some(fs) = extract_u32_field(text, "reader_font_size") {
        s.reader_font_size = fs.clamp(13, 22);
    }
    if let Some(lh) = extract_u32_field(text, "reader_line_height") {
        s.reader_line_height = lh.clamp(145, 215);
    }
    if let Some(rw) = extract_string_field(text, "reader_width") {
        if matches!(rw.as_str(), "narrow" | "medium" | "wide") {
            s.reader_width = rw;
        }
    }
    if let Some(font) = extract_string_field(text, "reader_font") {
        if matches!(font.as_str(), "system" | "serif" | "kai" | "round") {
            s.reader_font = font;
        }
    }
    if let Some(v) = extract_bool_field(text, "reader_indent") {
        s.reader_indent = v;
    }
    if let Some(sw) = extract_u32_field(text, "sidebar_width") {
        s.sidebar_width = sw.clamp(180, 360);
    }
    if let Some(cw) = extract_u32_field(text, "clip_feed_width") {
        s.clip_feed_width = cw.clamp(240, 520);
    }
    s.quiet_library = extract_string_field(text, "quiet_library").filter(|v| !v.trim().is_empty());
    s.quiet_folder = extract_string_field(text, "quiet_folder").filter(|v| !v.trim().is_empty());
    s.quiet_repos = extract_quiet_repos(text);
    if s.quiet_repos.is_empty() {
        // 旧版设置里的单条手动扫描路径：一次性迁移为仓库条目，此后只写 quiet_repos。
        if let Some(path) = extract_string_field(text, "quiet_gallery_path")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
        {
            let name = Path::new(&path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "Quiet".to_string());
            s.quiet_repos.push(QuietRepoSettings { name, path });
        }
    }
    if let Some(inc) = extract_bool_field(text, "quiet_include_highlights") {
        s.quiet_include_highlights = inc;
    }
    // 新版字段：旧配置缺失时保持默认（玻璃开、自动检查更新开、命令行关）。
    if let Some(v) = extract_bool_field(text, "translucent_glass") {
        s.translucent_glass = v;
    }
    if let Some(v) = extract_bool_field(text, "cli_enabled") {
        s.cli_enabled = v;
    }
    if let Some(v) = extract_bool_field(text, "auto_check_updates") {
        s.auto_check_updates = v;
    }
    if let Some(v) = extract_bool_field(text, "gallery_inspector_open") {
        s.gallery_inspector_open = v;
    }
    if let Some(v) = extract_bool_field(text, "clips_inspector_open") {
        s.clips_inspector_open = v;
    }
    // 排序：只接受已知名称，未知值回退默认（旧配置缺字段同样回退）。
    if let Some(sort) = extract_string_field(text, "sort") {
        if crate::api::Sort::from_str(&sort).is_some() {
            s.sort = sort;
        }
    }
    if let Some(v) = extract_bool_field(text, "sidebar_collapsed") {
        s.sidebar_collapsed = v;
    }
    s.window_x = extract_i32_field(text, "window_x");
    s.window_y = extract_i32_field(text, "window_y");
    s.window_w = extract_u32_field(text, "window_w");
    s.window_h = extract_u32_field(text, "window_h");
    s.update_checked_at = extract_u64_field(text, "update_checked_at");
    // 旧配置没有该字段时保持 None，由启动逻辑判定为「老用户首次引入」。
    s.last_seen_version =
        extract_string_field(text, "last_seen_version").filter(|v| !v.trim().is_empty());
    s.extension_prompted =
        extract_string_field(text, "extension_prompted").filter(|v| !v.trim().is_empty());
    s
}

#[cfg(target_family = "wasm")]
pub fn save(_settings: &Settings) {}

#[cfg(not(target_family = "wasm"))]
pub fn save(settings: &Settings) {
    let Some(p) = path() else { return };
    let _ = save_to(&p, settings);
}

#[cfg(not(target_family = "wasm"))]
fn save_to(p: &Path, settings: &Settings) -> std::io::Result<()> {
    if let Some(dir) = p.parent() {
        fs::create_dir_all(dir)?;
    }
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let recent = settings
        .recent
        .iter()
        .map(|s| format!("\"{}\"", esc(s)))
        .collect::<Vec<_>>()
        .join(",");
    let opt_json = |v: &Option<String>| match v {
        Some(s) => format!("\"{}\"", esc(s)),
        None => "null".to_string(),
    };
    let last = opt_json(&settings.last);
    let qlib = opt_json(&settings.quiet_library);
    let qfld = opt_json(&settings.quiet_folder);
    let qrepos = settings
        .quiet_repos
        .iter()
        .map(|r| {
            format!(
                "{{\"name\":\"{}\",\"path\":\"{}\"}}",
                esc(&r.name),
                esc(&r.path)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let body = format!(
        "{{\"recent\":[{recent}],\"last\":{last},\"theme\":\"{}\",\"space\":\"{}\",\"view_mode\":\"{}\",\"tile_scale\":{},\"reader_font_size\":{},\"reader_line_height\":{},\"reader_width\":\"{}\",\"reader_font\":\"{}\",\"reader_indent\":{},\"sidebar_width\":{},\"clip_feed_width\":{},\"quiet_library\":{qlib},\"quiet_folder\":{qfld},\"quiet_repos\":[{qrepos}],\"quiet_include_highlights\":{},\"translucent_glass\":{},\"cli_enabled\":{},\"auto_check_updates\":{},\"gallery_inspector_open\":{},\"clips_inspector_open\":{},\"sort\":\"{}\",\"sidebar_collapsed\":{},\"window_x\":{},\"window_y\":{},\"window_w\":{},\"window_h\":{},\"update_checked_at\":{},\"last_seen_version\":{},\"extension_prompted\":{}}}",
        esc(&settings.theme),
        esc(&settings.space),
        esc(&settings.view_mode),
        settings.tile_scale.clamp(140, 360),
        settings.reader_font_size.clamp(13, 22),
        settings.reader_line_height.clamp(145, 215),
        esc(&settings.reader_width),
        esc(&settings.reader_font),
        settings.reader_indent,
        settings.sidebar_width.clamp(180, 360),
        settings.clip_feed_width.clamp(240, 520),
        settings.quiet_include_highlights,
        settings.translucent_glass,
        settings.cli_enabled,
        settings.auto_check_updates,
        settings.gallery_inspector_open,
        settings.clips_inspector_open,
        esc(&settings.sort),
        settings.sidebar_collapsed,
        settings.window_x.map(|v| v.to_string()).unwrap_or_else(|| "null".to_string()),
        settings.window_y.map(|v| v.to_string()).unwrap_or_else(|| "null".to_string()),
        settings.window_w.map(|v| v.to_string()).unwrap_or_else(|| "null".to_string()),
        settings.window_h.map(|v| v.to_string()).unwrap_or_else(|| "null".to_string()),
        settings
            .update_checked_at
            .map(|v| v.to_string())
            .unwrap_or_else(|| "null".to_string()),
        opt_json(&settings.last_seen_version),
        opt_json(&settings.extension_prompted),
    );
    let tmp = p.with_extension("json.tmp");
    let res = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(body.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, p)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

impl Settings {
    pub fn remember(&mut self, root: &str) {
        self.recent.retain(|r| r != root);
        self.recent.insert(0, root.to_string());
        self.recent.truncate(8);
        self.last = Some(root.to_string());
    }

    /// 持久化的排序方式；未知/损坏值回退「最近添加」。
    pub fn sort_value(&self) -> crate::api::Sort {
        crate::api::Sort::from_str(&self.sort).unwrap_or(crate::api::Sort::AddedDesc)
    }

    pub fn set_sort(&mut self, sort: crate::api::Sort) {
        self.sort = sort.as_str().to_string();
    }

    /// 四个窗口字段齐全且尺寸为正时，返回可恢复的矩形。
    pub fn window_bounds(&self) -> Option<crate::window_state::SavedBounds> {
        let (Some(x), Some(y), Some(w), Some(h)) =
            (self.window_x, self.window_y, self.window_w, self.window_h)
        else {
            return None;
        };
        if w == 0 || h == 0 {
            return None;
        }
        let bounds = crate::window_state::SavedBounds::new(x as f32, y as f32, w as f32, h as f32);
        bounds.is_valid().then_some(bounds)
    }

    /// 把窗口矩形写回设置（四舍五入到整数逻辑像素）。
    pub fn set_window_bounds(&mut self, bounds: crate::window_state::SavedBounds) {
        self.window_x = Some(bounds.x.round() as i32);
        self.window_y = Some(bounds.y.round() as i32);
        self.window_w = Some(bounds.w.round().max(1.0) as u32);
        self.window_h = Some(bounds.h.round().max(1.0) as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_path_is_resolved_on_current_platform() {
        let p = path().expect("当前平台应能解析出 settings.json 路径");
        let dir = crate::edition::current().app_dir();
        assert!(
            p.ends_with(format!("{dir}/settings.json"))
                || p.ends_with(format!("{dir}\\settings.json")),
            "settings.json 必须落在当前身份的目录下：{}",
            p.display()
        );
    }

    #[test]
    fn dev_and_release_resolve_different_settings_files() {
        use crate::edition::Edition;
        let dev = path_for(Edition::Dev.app_dir()).expect("开发版应能解析设置路径");
        let release = path_for(Edition::Release.app_dir()).expect("正式版应能解析设置路径");
        // 开发版与正式版必须是两个文件，绝不共用配置或图库记录。
        assert_ne!(dev, release);
        assert!(
            dev.ends_with("fullfold-dev/settings.json")
                || dev.ends_with("fullfold-dev\\settings.json")
        );
        assert!(
            release.ends_with("fullfold/settings.json")
                || release.ends_with("fullfold\\settings.json")
        );
        // 两个目录必须是兄弟：开发版不能嵌在正式版目录里。
        assert_ne!(dev.parent(), release.parent());
        assert!(!dev.starts_with(release.parent().expect("正式版目录应存在")));
    }

    #[test]
    fn legacy_tuxia_config_is_only_read_by_release() {
        use crate::edition::Edition;
        // 正式版继续从旧 `tuxia` 目录迁移；开发版必须从空白配置起步。
        let legacy = legacy_path(Edition::Release).expect("正式版应保留旧目录迁移");
        assert!(
            legacy.ends_with("tuxia/settings.json")
                || legacy.ends_with("tuxia\\settings.json")
        );
        assert_eq!(legacy_path(Edition::Dev), None, "开发版不得读取正式版旧配置");
    }

    #[test]
    fn save_and_load_roundtrip_with_preferences() {
        let dir = std::env::temp_dir().join(format!("fullfold_settings_test_{}", std::process::id()));
        let file = dir.join("settings.json");
        let mut s = Settings::default();
        s.remember("/Users/alice/Pictures/灵感 图库");
        s.remember("/Users/alice/Desktop/last");
        s.theme = "dark".into();
        s.view_mode = "rows".into();
        s.tile_scale = 260;
        s.sidebar_width = 250;
        s.clip_feed_width = 380;
        s.quiet_include_highlights = false;
        s.quiet_repos = vec![
            QuietRepoSettings {
                name: "doc".into(),
                path: "/Users/alice/Documents/Quiet.md".into(),
            },
            QuietRepoSettings {
                name: "work".into(),
                path: "/Users/alice/Documents/工作 库".into(),
            },
        ];
        save_to(&file, &s).expect("写入 settings.json 失败");

        let loaded = load_from(&file);
        assert_eq!(loaded, s);
        assert_eq!(loaded.quiet_repos.len(), 2);
        assert_eq!(loaded.quiet_repos[1].name, "work");
        let raw = fs::read_to_string(&file).expect("读取 settings.json 失败");
        assert!(raw.contains("\"quiet_repos\":["));
        assert!(
            !raw.contains("quiet_gallery_path"),
            "旧扫描路径字段不应再写入：{raw}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_quiet_gallery_path_migrates_to_one_repo() {
        let text = r#"{"recent":[],"last":"/tmp/lib","theme":"light","space":"gallery","view_mode":"waterfall","tile_scale":215,"reader_font_size":15,"reader_line_height":175,"reader_width":"medium","sidebar_width":224,"clip_feed_width":336,"quiet_library":null,"quiet_folder":null,"quiet_gallery_path":"/Users/alice/Documents/Quiet.md","quiet_include_highlights":true}"#;
        let s = parse_settings_json(text);
        assert_eq!(s.quiet_repos.len(), 1, "旧手动路径应迁移为一条仓库");
        assert_eq!(s.quiet_repos[0].name, "Quiet.md");
        assert_eq!(s.quiet_repos[0].path, "/Users/alice/Documents/Quiet.md");

        // 已有 quiet_repos 时旧字段被忽略（不重复迁移）。
        let both = r#"{"quiet_repos":[{"name":"doc","path":"/tmp/doc"}],"quiet_gallery_path":"/tmp/old"}"#;
        let s = parse_settings_json(both);
        assert_eq!(s.quiet_repos.len(), 1);
        assert_eq!(s.quiet_repos[0].name, "doc");

        // 坏条目（缺路径）被丢弃，不产生空仓库行。
        let broken = r#"{"quiet_repos":[{"name":"x"},{"name":"ok","path":"/tmp/ok"}]}"#;
        let s = parse_settings_json(broken);
        assert_eq!(s.quiet_repos.len(), 1);
        assert_eq!(s.quiet_repos[0].name, "ok");
    }

    #[test]
    fn reader_font_and_indent_roundtrip_and_default_off() {
        // 新字段：字体预设默认「系统黑体」，首行缩进默认关闭。
        let d = Settings::default();
        assert_eq!(d.reader_font, "system");
        assert!(!d.reader_indent, "首行缩进默认必须关闭");

        let dir = std::env::temp_dir().join(format!(
            "fullfold_settings_reader_font_{}",
            std::process::id()
        ));
        let file = dir.join("settings.json");
        let mut s = Settings::default();
        s.reader_font = "kai".into();
        s.reader_indent = true;
        save_to(&file, &s).expect("写入 settings.json 失败");
        let raw = fs::read_to_string(&file).expect("读取 settings.json 失败");
        assert!(raw.contains("\"reader_font\":\"kai\""));
        assert!(raw.contains("\"reader_indent\":true"));
        let loaded = load_from(&file);
        assert_eq!(loaded.reader_font, "kai");
        assert!(loaded.reader_indent);
        assert_eq!(loaded, s);

        // 未知预设名回退默认，不污染选中态；显式关掉缩进能读回 false。
        s.reader_font = "bogus".into();
        save_to(&file, &s).expect("写入 settings.json 失败");
        assert_eq!(load_from(&file).reader_font, "system");
        s.reader_font = "serif".into();
        s.reader_indent = false;
        save_to(&file, &s).expect("写入 settings.json 失败");
        let loaded = load_from(&file);
        assert_eq!(loaded.reader_font, "serif");
        assert!(!loaded.reader_indent);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_config_defaults_new_preferences() {
        // 第一波之前的 settings.json：不含玻璃 / 命令行 / 自动更新字段。
        let text = r#"{"recent":[],"last":"/tmp/lib","theme":"light","space":"clips","view_mode":"waterfall","tile_scale":215,"reader_font_size":15,"reader_line_height":175,"reader_width":"medium","sidebar_width":224,"clip_feed_width":336,"quiet_library":null,"quiet_folder":null,"quiet_include_highlights":true}"#;
        let s = parse_settings_json(text);
        assert!(s.translucent_glass, "旧配置应默认开启透明玻璃");
        assert!(!s.cli_enabled, "旧配置应默认关闭命令行");
        assert!(s.auto_check_updates, "旧配置应默认开启自动检查更新");
        assert_eq!(s.update_checked_at, None);
        assert!(s.gallery_inspector_open, "旧配置应默认在图库展开检查器");
        assert!(!s.clips_inspector_open, "旧配置应默认收起剪藏信息栏");
        assert_eq!(s.last_seen_version, None, "旧配置没有已读版本号");
        assert_eq!(s.extension_prompted, None, "旧配置没有插件提示签名");
        assert_eq!(s.reader_font, "system", "旧配置缺少字体预设时回退系统黑体");
        assert!(!s.reader_indent, "旧配置缺少缩进开关时默认关闭");
        assert_eq!(s.last.as_deref(), Some("/tmp/lib"));
    }

    #[test]
    fn gallery_inspector_preference_roundtrips() {
        let dir = std::env::temp_dir().join(format!("fullfold_settings_insp_{}", std::process::id()));
        let file = dir.join("settings.json");
        let mut s = Settings::default();
        assert!(s.gallery_inspector_open, "默认在图库展开检查器");
        s.gallery_inspector_open = false;
        save_to(&file, &s).expect("写入 settings.json 失败");
        let raw = fs::read_to_string(&file).expect("读取 settings.json 失败");
        assert!(raw.contains("\"gallery_inspector_open\":false"));
        let loaded = load_from(&file);
        assert!(!loaded.gallery_inspector_open);
        assert_eq!(loaded, s);
        // 再开回来也能读回 true。
        s.gallery_inspector_open = true;
        save_to(&file, &s).expect("写入 settings.json 失败");
        assert!(load_from(&file).gallery_inspector_open);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clips_inspector_preference_roundtrips() {
        let dir = std::env::temp_dir().join(format!(
            "fullfold_settings_clips_insp_{}",
            std::process::id()
        ));
        let file = dir.join("settings.json");
        let mut s = Settings::default();
        assert!(!s.clips_inspector_open, "默认收起剪藏信息栏");
        s.clips_inspector_open = true;
        save_to(&file, &s).expect("写入 settings.json 失败");
        let raw = fs::read_to_string(&file).expect("读取 settings.json 失败");
        assert!(raw.contains("\"clips_inspector_open\":true"));
        let loaded = load_from(&file);
        assert!(loaded.clips_inspector_open);
        assert_eq!(loaded, s);
        // 再关回去也要原样读回。
        s.clips_inspector_open = false;
        save_to(&file, &s).expect("写入 settings.json 失败");
        assert!(!load_from(&file).clips_inspector_open);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn last_seen_version_roundtrips_and_legacy_defaults_to_none() {
        let dir =
            std::env::temp_dir().join(format!("fullfold_settings_whatsnew_{}", std::process::id()));
        let file = dir.join("settings.json");
        let mut s = Settings::default();
        s.last_seen_version = Some("0.0.2".to_string());
        save_to(&file, &s).expect("写入 settings.json 失败");
        let raw = fs::read_to_string(&file).expect("读取 settings.json 失败");
        assert!(raw.contains("\"last_seen_version\":\"0.0.2\""));
        let loaded = load_from(&file);
        assert_eq!(loaded.last_seen_version.as_deref(), Some("0.0.2"));
        assert_eq!(loaded, s);

        // 再写回 None 也要能清掉。
        s.last_seen_version = None;
        save_to(&file, &s).expect("写入 settings.json 失败");
        assert_eq!(load_from(&file).last_seen_version, None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn extension_prompted_roundtrips_and_can_be_cleared() {
        let dir = std::env::temp_dir().join(format!(
            "fullfold_settings_ext_prompt_{}",
            std::process::id()
        ));
        let file = dir.join("settings.json");
        let mut s = Settings::default();
        s.extension_prompted = Some("0.2.1|chrome=0.2.0".to_string());
        save_to(&file, &s).expect("写入 settings.json 失败");
        let raw = fs::read_to_string(&file).expect("读取 settings.json 失败");
        assert!(raw.contains("\"extension_prompted\":\"0.2.1|chrome=0.2.0\""));
        assert_eq!(load_from(&file).extension_prompted, s.extension_prompted);

        s.extension_prompted = None;
        save_to(&file, &s).expect("写入 settings.json 失败");
        assert_eq!(load_from(&file).extension_prompted, None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_preferences_roundtrip_and_cli_enabled_is_kept() {
        let dir =
            std::env::temp_dir().join(format!("fullfold_settings_prefs_{}", std::process::id()));
        let file = dir.join("settings.json");
        let mut s = Settings::default();
        s.translucent_glass = false;
        s.auto_check_updates = false;
        s.update_checked_at = Some(1_777_000_000);
        // 关闭态：必须被 save_to 原样写入，不能被丢弃。
        s.cli_enabled = false;
        save_to(&file, &s).expect("写入 settings.json 失败");
        let raw = fs::read_to_string(&file).expect("读取 settings.json 失败");
        assert!(raw.contains("\"cli_enabled\":false"));
        assert!(raw.contains("\"translucent_glass\":false"));
        assert_eq!(load_from(&file), s);

        // 开启态同样完整往返。
        s.cli_enabled = true;
        save_to(&file, &s).expect("写入 settings.json 失败");
        let raw = fs::read_to_string(&file).expect("读取 settings.json 失败");
        assert!(raw.contains("\"cli_enabled\":true"));
        let loaded = load_from(&file);
        assert!(loaded.cli_enabled);
        assert_eq!(loaded, s);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sort_sidebar_and_window_roundtrip() {
        let dir = std::env::temp_dir().join(format!("fullfold_settings_b1_{}", std::process::id()));
        let file = dir.join("settings.json");
        let mut s = Settings::default();
        assert_eq!(s.sort_value(), crate::api::Sort::AddedDesc);
        assert!(!s.sidebar_collapsed);
        assert!(s.window_bounds().is_none());

        s.set_sort(crate::api::Sort::TitleDesc);
        s.sidebar_collapsed = true;
        s.set_window_bounds(crate::window_state::SavedBounds::new(-120.5, 64.4, 1360.0, 860.0));
        save_to(&file, &s).expect("写入 settings.json 失败");
        let loaded = load_from(&file);
        assert_eq!(loaded.sort, "title-desc");
        assert_eq!(loaded.sort_value(), crate::api::Sort::TitleDesc);
        assert!(loaded.sidebar_collapsed);
        assert_eq!(
            loaded.window_bounds(),
            // -120.5 四舍五入按「远离零」取整为 -121（与 set_window_bounds 一致）。
            Some(crate::window_state::SavedBounds::new(-121.0, 64.0, 1360.0, 860.0))
        );
        assert_eq!(loaded, s);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_config_defaults_new_hand_feel_fields() {
        let text = r#"{"recent":[],"last":"/tmp/lib","theme":"light","space":"gallery","view_mode":"rows","tile_scale":215,"reader_font_size":15,"reader_line_height":175,"reader_width":"medium","sidebar_width":224,"clip_feed_width":336,"quiet_library":null,"quiet_folder":null,"quiet_include_highlights":true,"translucent_glass":true,"cli_enabled":false,"auto_check_updates":true,"gallery_inspector_open":false}"#;
        let s = parse_settings_json(text);
        assert_eq!(s.sort, "added-desc", "旧配置应回退最近添加");
        assert!(!s.sidebar_collapsed, "旧配置应默认展开侧栏");
        assert!(s.window_bounds().is_none(), "旧配置没有窗口记忆");
        assert!(!s.gallery_inspector_open);
        assert!(!s.clips_inspector_open, "旧配置应默认收起剪藏信息栏");
    }

    #[test]
    fn unknown_sort_value_falls_back_to_default() {
        let text = r#"{"recent":[],"sort":"最近添加","window_x":10,"window_y":20,"window_w":0,"window_h":860}"#;
        let s = parse_settings_json(text);
        assert_eq!(s.sort, "added-desc");
        assert_eq!(s.sort_value(), crate::api::Sort::AddedDesc);
        assert!(s.window_bounds().is_none(), "宽高为 0 的窗口记忆必须丢弃");
    }

    #[test]
    fn partial_window_fields_are_ignored() {
        let text = r#"{"recent":[],"window_x":10,"window_y":20}"#;
        let s = parse_settings_json(text);
        assert_eq!(s.window_x, Some(10));
        assert_eq!(s.window_y, Some(20));
        assert!(s.window_bounds().is_none(), "缺宽高时不得恢复窗口");
    }

    #[test]
    fn negative_window_origin_is_parsed() {
        let text = r#"{"recent":[],"window_x":-1920,"window_y":-40,"window_w":1360,"window_h":860}"#;
        let s = parse_settings_json(text);
        assert_eq!(s.window_x, Some(-1920));
        assert_eq!(s.window_y, Some(-40));
        assert_eq!(
            s.window_bounds(),
            Some(crate::window_state::SavedBounds::new(-1920.0, -40.0, 1360.0, 860.0))
        );
    }
}
