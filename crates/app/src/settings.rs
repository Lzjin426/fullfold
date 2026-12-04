//! 应用设置：最近库列表、上次图库及界面偏好（主题/视图/缩略图密度），跨平台持久化。
//!
//! 存储位置：
//! - macOS:   `~/Library/Application Support/tuxia/settings.json`
//! - Windows: `%APPDATA%\tuxia\settings.json`
//! - Linux:   `$XDG_CONFIG_HOME/tuxia/settings.json`（回退 `~/.config/tuxia/settings.json`）

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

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
    pub sidebar_width: u32,
    pub clip_feed_width: u32,
    pub quiet_library: Option<String>,
    pub quiet_folder: Option<String>,
    pub quiet_include_highlights: bool,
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
            sidebar_width: 224,
            clip_feed_width: 336,
            quiet_library: None,
            quiet_folder: None,
            quiet_include_highlights: true,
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

fn path() -> Option<PathBuf> {
    path_for("fullfold")
}

pub fn load() -> Settings {
    if let Some(p) = path() {
        if p.is_file() {
            return load_from(&p);
        }
    }
    // 兼容从旧配置目录迁移，不丢失上次打开的库与偏好。
    if let Some(legacy) = path_for("tuxia") {
        if legacy.is_file() {
            return load_from(&legacy);
        }
    }
    Settings::default()
}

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
    if let Some(sw) = extract_u32_field(text, "sidebar_width") {
        s.sidebar_width = sw.clamp(180, 360);
    }
    if let Some(cw) = extract_u32_field(text, "clip_feed_width") {
        s.clip_feed_width = cw.clamp(240, 520);
    }
    s.quiet_library = extract_string_field(text, "quiet_library").filter(|v| !v.trim().is_empty());
    s.quiet_folder = extract_string_field(text, "quiet_folder").filter(|v| !v.trim().is_empty());
    if let Some(inc) = extract_bool_field(text, "quiet_include_highlights") {
        s.quiet_include_highlights = inc;
    }
    s
}

pub fn save(settings: &Settings) {
    let Some(p) = path() else { return };
    let _ = save_to(&p, settings);
}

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
    let body = format!(
        "{{\"recent\":[{recent}],\"last\":{last},\"theme\":\"{}\",\"space\":\"{}\",\"view_mode\":\"{}\",\"tile_scale\":{},\"reader_font_size\":{},\"reader_line_height\":{},\"reader_width\":\"{}\",\"sidebar_width\":{},\"clip_feed_width\":{},\"quiet_library\":{qlib},\"quiet_folder\":{qfld},\"quiet_include_highlights\":{}}}",
        esc(&settings.theme),
        esc(&settings.space),
        esc(&settings.view_mode),
        settings.tile_scale.clamp(140, 360),
        settings.reader_font_size.clamp(13, 22),
        settings.reader_line_height.clamp(145, 215),
        esc(&settings.reader_width),
        settings.sidebar_width.clamp(180, 360),
        settings.clip_feed_width.clamp(240, 520),
        settings.quiet_include_highlights,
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_path_is_resolved_on_current_platform() {
        let p = path().expect("当前平台应能解析出 settings.json 路径");
        assert!(p.ends_with("fullfold/settings.json") || p.ends_with("fullfold\\settings.json"));
    }

    #[test]
    fn save_and_load_roundtrip_with_preferences() {
        let dir = std::env::temp_dir().join(format!("fullfold_settings_test_{}", std::process::id()));
        let file = dir.join("settings.json");
        let mut s = Settings::default();
        s.remember("/Users/fullstop/Pictures/灵感 图库");
        s.remember("/Users/fullstop/Desktop/last");
        s.theme = "dark".into();
        s.view_mode = "rows".into();
        s.tile_scale = 260;
        s.sidebar_width = 250;
        s.clip_feed_width = 380;
        s.quiet_include_highlights = false;
        save_to(&file, &s).expect("写入 settings.json 失败");

        let loaded = load_from(&file);
        assert_eq!(loaded, s);
        let _ = fs::remove_dir_all(&dir);
    }
}
