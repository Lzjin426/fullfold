//! 快捷键唯一真相源：声明式命令表、平台无关和弦模型、自定义覆盖解析、
//! 冲突检测与跨平台键帽格式化。
//!
//! 展示界面（设置 → 快捷键、`?` 速查与各处悬停提示）与真实键盘分发层都从这里取
//! 生效键位；自定义覆盖持久化在 `AppSettings::shortcut_overrides`（命令 ID → wire 和弦）。

use std::collections::BTreeMap;
use std::sync::{OnceLock, RwLock};

use crate::platform::{caps, PlatformCaps};

/// 快捷键分组标识。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShortcutGroupId {
    Organize,
    General,
    Reading,
    System,
}

impl ShortcutGroupId {
    pub(crate) const ALL: &'static [Self] = &[Self::System, Self::Organize, Self::General, Self::Reading];

    pub(crate) const fn title_key(self) -> &'static str {
        match self {
            Self::Organize => "整理与导航",
            Self::General => "视图与通用",
            Self::Reading => "阅读与看图",
            Self::System => "全局热键",
        }
    }

    pub(crate) fn title(self) -> &'static str {
        crate::i18n::t(self.title_key())
    }
}

/// 命令作用域（冲突提示与分组展示的语义标签）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShortcutScope {
    Global,
    Window,
    Library,
    Preview,
    Reader,
    Modal,
}

/// 声明式命令规格：单表定义稳定 ID、分组、展示名、真实默认和弦与是否可改键。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CommandSpec {
    pub id: &'static str,
    pub group: ShortcutGroupId,
    pub label: &'static str,
    pub scope: ShortcutScope,
    pub default_chord: &'static str,
    pub editable: bool,
}

const fn cmd(
    id: &'static str,
    group: ShortcutGroupId,
    label: &'static str,
    scope: ShortcutScope,
    default_chord: &'static str,
    editable: bool,
) -> CommandSpec {
    CommandSpec {
        id,
        group,
        label,
        scope,
        default_chord,
        editable,
    }
}

use ShortcutGroupId::{General, Organize, Reading, System};
use ShortcutScope::{Global, Library, Modal, Preview, Reader, Window};

/// 全部声明式快捷键命令：展示表与真实分发层共用同一份默认绑定（全局唯一）。
pub(crate) const COMMANDS: &[CommandSpec] = &[
    // 整理与导航
    cmd("nav.prev", Organize, "上一条 / 上一张", Library, "up", false),
    cmd("nav.next", Organize, "下一条 / 下一张", Library, "down", false),
    cmd("nav.prev_list", Organize, "上一条 / 上一张（K 键）", Library, "k", true),
    cmd("nav.next_list", Organize, "下一条 / 下一张（J 键）", Library, "j", true),
    cmd("item.select_all", Organize, "全选当前列表", Library, "mod+a", true),
    cmd("item.copy", Organize, "复制选中内容或图片", Library, "mod+c", true),
    cmd("item.copy_ai", Organize, "复制给 Agent 引用", Library, "mod+shift+c", true),
    cmd("item.paste", Organize, "粘贴剪贴板图片或链接", Library, "mod+v", true),
    cmd("item.tag", Organize, "快速打标签", Library, "t", true),
    cmd("item.folder", Organize, "归入文件夹", Library, "m", true),
    cmd("item.archive", Organize, "归档 / 取消归档", Library, "e", true),
    cmd("item.unarchive", Organize, "取消归档（已归档列表）", Library, "u", true),
    cmd("item.archive_alt", Organize, "归档 / 取消归档（兼容快捷键）", Library, "mod+shift+a", true),
    cmd("item.trash", Organize, "移入回收站", Library, "backspace", true),
    cmd("item.undo", Organize, "撤回最近一次操作", Library, "mod+z", true),
    cmd("item.redo", Organize, "重做标注（组合键）", Reader, "mod+shift+z", true),
    cmd("item.redo_y", Organize, "重做标注（Y 键备用）", Reader, "mod+y", true),
    cmd("nav.history_back", Organize, "历史后退", Library, "mod+[", true),
    cmd("nav.history_forward", Organize, "历史前进", Library, "mod+]", true),
    cmd("dialog.new_folder", Organize, "新建文件夹", Modal, "mod+shift+n", true),
    cmd("list.page_down", Organize, "列表向下翻页", Library, "pagedown", false),
    cmd("list.page_up", Organize, "列表向上翻页", Library, "pageup", false),
    cmd("list.home", Organize, "跳到列表开头", Library, "home", false),
    cmd("list.end", Organize, "跳到列表末尾", Library, "end", false),
    // 视图与通用
    cmd("search.panel", General, "应用内搜索（标题与正文）", Global, "mod+k", true),
    cmd("quick_jump.open", Organize, "全局快捷跳转", Global, "mod+j", true),
    cmd("search.find", General, "页内查找或聚焦搜索", Global, "mod+f", true),
    cmd("panel.sidebar", General, "收起 / 展开侧栏", Global, "mod+\\", true),
    cmd("panel.inspector", General, "开关右侧信息栏", Global, "mod+i", true),
    cmd("space.clips", General, "切到剪藏空间", Global, "mod+1", true),
    cmd("space.gallery", General, "切到图像空间", Global, "mod+2", true),
    cmd("view.zoom_in", General, "放大内容或字号", Global, "mod+=", true),
    cmd("view.zoom_out", General, "缩小内容或字号", Global, "mod+-", true),
    cmd("view.zoom_reset", General, "重置缩放或适应画面", Preview, "mod+0", true),
    cmd("settings.open", General, "打开设置", Global, "mod+,", true),
    cmd("shortcuts.open", General, "打开快捷键速查", Global, "shift+?", true),
    cmd("global.capture", System, "全局快捷粘贴", Global, "mod+alt+v", true),
    cmd("global.visibility", System, "全局显示 / 隐藏 Fullfold", Global, "", true),
    cmd("global.search", System, "全局唤出搜索", Global, "", true),
    cmd("window.minimize", General, "最小化窗口", Window, "mod+m", false),
    cmd("window.close", General, "关闭当前窗口", Window, "mod+w", false),
    cmd("window.fullscreen", General, "进入 / 退出全屏", Window, "ctrl+mod+f", false),
    cmd("focus.next", General, "聚焦下一区域", Window, "f6", false),
    cmd("focus.previous", General, "聚焦上一区域", Window, "shift+f6", false),
    cmd("export.open", General, "导出到 Quiet / Obsidian", Library, "mod+shift+e", true),
    // 阅读与看图
    cmd("reader.focus", Reading, "专注全宽阅读", Reader, "mod+shift+f", true),
    cmd("reader.annotations", Reading, "展开 / 收起批注栏", Reader, "mod+shift+h", true),
    cmd("reader.view_toggle", Reading, "切换纯净阅读 / 网页快照", Reader, "shift+r", true),
    cmd("reader.share", Reading, "打开更多（分享与导出）", Reader, "shift+e", true),
    cmd("reader.open_source", Reading, "打开原网页", Reader, "mod+o", true),
    cmd("reader.open_source_key", Reading, "打开原网页（O 键）", Reader, "o", true),
    cmd("gallery.quicklook", Reading, "空格快看大图", Preview, "space", false),
    cmd("gallery.detail", Reading, "进入大图详情", Preview, "enter", false),
    cmd("gallery.back", Reading, "返回 / 关闭预览", Preview, "escape", false),
    cmd("gallery.zoom_in", Reading, "放大图片", Preview, "=", true),
    cmd("gallery.zoom_out", Reading, "缩小图片", Preview, "-", true),
    cmd("gallery.actual", Reading, "图片 1:1 实际像素", Preview, "1", true),
    cmd("gallery.fit", Reading, "图片适应窗口", Preview, "0", true),
];

/// 按键修饰键快照（与 GPUI Modifiers 解耦的纯数据，便于跨平台单测）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct KeyMods {
    pub control: bool,
    pub platform: bool,
    pub alt: bool,
    pub shift: bool,
}

impl KeyMods {
    pub(crate) fn from_gpui(mods: gpui_kit::Modifiers) -> Self {
        Self {
            control: mods.control,
            platform: mods.platform,
            alt: mods.alt,
            shift: mods.shift,
        }
    }
}

/// 平台无关和弦：归一化主键 + 修饰键集合。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Chord {
    pub mod_key: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String,
}

fn canonical_key(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "return" | "enter" => "enter".into(),
        "esc" | "escape" => "escape".into(),
        "delete" | "del" | "backspace" => "backspace".into(),
        "spacebar" | "space" => "space".into(),
        "tab" => "tab".into(),
        "arrowup" | "up" => "up".into(),
        "arrowdown" | "down" => "down".into(),
        "arrowleft" | "left" => "left".into(),
        "arrowright" | "right" => "right".into(),
        "pgdn" | "pagedown" => "pagedown".into(),
        "pgup" | "pageup" => "pageup".into(),
        "plus" | "+" => "=".into(),
        "minus" | "_" => "-".into(),
        other => other.to_string(),
    }
}

fn is_shift_symbol(raw: &str) -> bool {
    raw.chars().count() == 1 && "~!@#$%^&*()_+{}|:\"<>?".contains(raw)
}

impl Chord {
    /// 解析 wire 和弦（如 `mod+shift+k`、`shift+?`、`mod+alt+v`）；非法返回 `None`。
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        // 单字符 "+" 视为等号键（与 canonical_key / `mod+=` 一致）。
        if text == "+" {
            return Some(Self {
                mod_key: false,
                ctrl: false,
                alt: false,
                shift: false,
                key: "=".into(),
            });
        }
        let mut chord = Self {
            mod_key: false,
            ctrl: false,
            alt: false,
            shift: false,
            key: String::new(),
        };
        let mut has_key = false;
        for raw in text.split('+') {
            let token = raw.trim().to_ascii_lowercase();
            if token.is_empty() {
                return None;
            }
            match token.as_str() {
                "mod" | "cmd" | "command" | "meta" | "super" => chord.mod_key = true,
                "ctrl" | "control" => chord.ctrl = true,
                "alt" | "option" | "opt" => chord.alt = true,
                "shift" => chord.shift = true,
                _ if !has_key => {
                    if token.chars().any(char::is_whitespace) {
                        return None;
                    }
                    chord.key = canonical_key(&token);
                    has_key = true;
                }
                _ => return None,
            }
        }
        has_key.then_some(chord)
    }

    /// 规范化 wire 字符串（持久化用）。
    pub(crate) fn to_wire(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.mod_key {
            parts.push("mod".into());
        }
        if self.ctrl {
            parts.push("ctrl".into());
        }
        if self.alt {
            parts.push("alt".into());
        }
        if self.shift {
            parts.push("shift".into());
        }
        let key = if self.key == "=" { "plus".into() } else { self.key.clone() };
        parts.push(key);
        parts.join("+")
    }

    /// 从真实键盘事件构造和弦；纯修饰键返回 `None`。
    pub(crate) fn from_event(key: &str, mods: KeyMods, mac: bool) -> Option<Self> {
        let lowered = key.trim().to_ascii_lowercase();
        if matches!(
            lowered.as_str(),
            "control" | "ctrl" | "shift" | "alt" | "option" | "meta" | "cmd" | "command" | "platform" | "super" | "os"
        ) || lowered.is_empty()
        {
            return None;
        }
        let (mod_key, ctrl) = if mac {
            (mods.platform, mods.control)
        } else {
            (mods.control || mods.platform, false)
        };
        Some(Self {
            mod_key,
            ctrl,
            alt: mods.alt,
            shift: mods.shift,
            key: canonical_key(key),
        })
    }

    /// 录制有效性：至少一个修饰键 + 任意键，或无修饰键的可打印字符 / Backspace；
    /// 禁止裸 Esc / Space / Tab / Enter / 方向键 / 翻页键作为自定义绑定。
    pub(crate) fn is_recordable(&self) -> bool {
        if self.mod_key || self.ctrl || self.alt || self.shift {
            return !self.key.is_empty();
        }
        if matches!(
            self.key.as_str(),
            "escape" | "space" | "tab" | "enter" | "up" | "down" | "left" | "right" | "pagedown" | "pageup" | "home" | "end"
        ) {
            return false;
        }
        self.key.chars().count() == 1 || self.key == "backspace"
    }

    /// 真实键盘事件是否命中此和弦：未声明的修饰键一律拒绝，避免 `⌃⌘F` 之类
    /// 多修饰键组合误命中 `⌘F` 绑定；符号键保留 Shift 隐式等价（`+` / `?`）。
    pub(crate) fn matches(&self, key: &str, mods: KeyMods, mac: bool) -> bool {
        if canonical_key(key) != self.key {
            return false;
        }
        if mac {
            // macOS 严格区分 ⌘ 与 ⌃：多按任一未声明的主修饰键都不命中。
            if mods.platform != self.mod_key || mods.control != self.ctrl {
                return false;
            }
        } else {
            // Windows/Linux 将 Ctrl 归一到 mod（事件层也会折叠 platform），仅认主修饰键有无。
            let declared = self.mod_key || self.ctrl;
            let pressed = mods.control || mods.platform;
            if declared != pressed {
                return false;
            }
            // 显式 ctrl 和弦仍需真实 Control，避免仅 platform 误触。
            if self.ctrl && !mods.control {
                return false;
            }
        }
        if mods.alt != self.alt {
            return false;
        }
        mods.shift == self.shift || is_shift_symbol(key)
    }

    /// 平台键帽序列（macOS 用原生符号，Windows/Linux 用标准键名）。
    pub(crate) fn keycaps(&self, platform: PlatformCaps) -> Vec<String> {
        let mut out = Vec::new();
        if platform.is_macos {
            if self.ctrl {
                out.push(platform.ctrl_key_cap.to_string());
            }
            if self.alt {
                out.push(platform.alt_key_cap.to_string());
            }
            if self.shift {
                out.push(platform.shift_key_cap.to_string());
            }
            if self.mod_key {
                out.push(platform.mod_key_cap.to_string());
            }
        } else {
            if self.mod_key || self.ctrl {
                out.push(platform.mod_key_cap.to_string());
            }
            if self.alt {
                out.push(platform.alt_key_cap.to_string());
            }
            if self.shift {
                out.push(platform.shift_key_cap.to_string());
            }
        }
        out.push(key_display(&self.key, platform));
        out
    }

    /// 组合键文本：macOS「⌘⇧F」/ Windows·Linux「Ctrl+Shift+F」。
    pub(crate) fn label(&self, platform: PlatformCaps) -> String {
        let caps = self.keycaps(platform);
        if platform.is_macos {
            caps.concat()
        } else {
            caps.join("+")
        }
    }
}

fn key_display(key: &str, platform: PlatformCaps) -> String {
    match key {
        "enter" => platform.enter_key_cap.to_string(),
        "backspace" => platform.delete_key_cap.to_string(),
        "escape" => "Esc".to_string(),
        "space" => "Space".to_string(),
        "tab" => "Tab".to_string(),
        "up" => "↑".to_string(),
        "down" => "↓".to_string(),
        "left" => "←".to_string(),
        "right" => "→".to_string(),
        "pagedown" => "PgDn".to_string(),
        "pageup" => "PgUp".to_string(),
        "home" => "Home".to_string(),
        "end" => "End".to_string(),
        _ if key.chars().count() == 1 && key.chars().all(|c| c.is_ascii_alphabetic()) => {
            key.to_ascii_uppercase()
        }
        other => other.to_string(),
    }
}

/// 查找命令规格。
pub(crate) fn find_command(id: &str) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|spec| spec.id == id)
}

impl CommandSpec {
    pub(crate) fn is_system(&self) -> bool {
        self.group == System
    }
}

pub(crate) fn command_supported_on(spec: &CommandSpec, platform: PlatformCaps) -> bool {
    if platform.is_wasm && (spec.is_system() || spec.scope == Window) {
        return false;
    }
    match spec.id {
        "global.capture" | "global.visibility" | "global.search" => platform.supports_global_hotkey,
        "window.minimize" => platform.is_macos,
        _ => true,
    }
}

fn default_chord_on(spec: &CommandSpec, mac: bool) -> Option<Chord> {
    let wire = match (mac, spec.id) {
        (false, "window.minimize") => return None,
        (false, "window.close") => "alt+f4",
        (false, "window.fullscreen") => "f11",
        _ => spec.default_chord,
    };
    Chord::parse(wire)
}

pub(crate) fn default_chord(spec: &CommandSpec) -> Option<Chord> {
    default_chord_on(spec, caps().is_macos)
}

fn override_chord(spec: &CommandSpec, overrides: &BTreeMap<String, String>) -> Option<Chord> {
    Chord::parse(overrides.get(spec.id)?)
}

fn effective_chord_on(
    spec: &CommandSpec,
    overrides: &BTreeMap<String, String>,
    mac: bool,
) -> Option<Chord> {
    let chord = override_chord(spec, overrides).or_else(|| default_chord_on(spec, mac))?;
    // New fixed window shortcuts yield to saved custom bindings everywhere, including settings.
    if spec.scope == Window && !overrides.is_empty() && COMMANDS.iter().any(|other| {
        other.editable && other.id != spec.id
            && override_chord(other, overrides)
                .is_some_and(|saved| {
                    (!other.is_system() || crate::hotkey::validated_platform_spec(&saved).is_ok())
                        && chords_conflict(&saved, &chord, mac)
                })
    }) {
        return None;
    }
    Some(chord)
}

pub(crate) fn effective_chord_with(
    id: &str,
    overrides: &BTreeMap<String, String>,
) -> Option<Chord> {
    effective_chord_on(find_command(id)?, overrides, caps().is_macos)
}

/// 该命令当前是否有生效的自定义覆盖（与默认不同）。
pub(crate) fn is_customized(id: &str, overrides: &BTreeMap<String, String>) -> bool {
    let Some(spec) = find_command(id) else {
        return false;
    };
    let Some(raw) = overrides.get(id) else {
        return false;
    };
    Chord::parse(raw).is_some_and(|chord| Some(chord) != default_chord(spec))
}

/// 录制校验：全局热键必须带至少一个修饰键，且能被真实系统热键层解析，
/// 避免界面展示合法而底层静默回退默认热键。
pub(crate) fn validate_recorded_chord(
    command_id: &str,
    chord: &Chord,
) -> Result<(), &'static str> {
    if !find_command(command_id).is_some_and(CommandSpec::is_system) {
        return Ok(());
    }
    if !(chord.mod_key || chord.ctrl || chord.alt || chord.shift) {
        return Err(if caps().is_macos {
            "全局热键需包含 ⌘、⌥ 或 ⌃ 等修饰键"
        } else {
            "全局热键需包含 Ctrl 或 Alt 等修饰键"
        });
    }
    crate::hotkey::validated_platform_spec(chord).map(|_| ())
}

/// 写入 / 清除单条覆盖：等于默认值时删除覆盖，保持持久化文件干净。
pub(crate) fn write_override(
    overrides: &mut BTreeMap<String, String>,
    id: &str,
    chord: &Chord,
) {
    let Some(spec) = find_command(id) else {
        return;
    };
    if Some(chord) == default_chord(spec).as_ref() {
        overrides.remove(id);
    } else {
        overrides.insert(id.to_string(), chord.to_wire());
    }
}

/// 冲突检测：另一条命令的生效主绑定是否已占用此和弦。
pub(crate) fn find_conflict(
    exclude_id: &str,
    chord: &Chord,
    overrides: &BTreeMap<String, String>,
) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|spec| {
        spec.id != exclude_id
            && effective_chord_with(spec.id, overrides).is_some_and(|existing| {
                (!spec.is_system() || crate::hotkey::validated_platform_spec(&existing).is_ok())
                    && chords_conflict(&existing, chord, caps().is_macos)
            })
    })
}

fn chords_conflict(first: &Chord, second: &Chord, mac: bool) -> bool {
    first.key == second.key && first.alt == second.alt && first.shift == second.shift
        && if mac {
            first.mod_key == second.mod_key && first.ctrl == second.ctrl
        } else {
            (first.mod_key || first.ctrl) == (second.mod_key || second.ctrl)
        }
}

/// 指定命令当前生效绑定是否命中按键（真实分发层与局部叠层共用）。
pub(crate) fn command_matches_with(
    id: &str,
    key: &str,
    mods: KeyMods,
    mac: bool,
    overrides: &BTreeMap<String, String>,
) -> bool {
    let Some(spec) = find_command(id) else {
        return false;
    };
    effective_chord_on(spec, overrides, mac).is_some_and(|chord| chord.matches(key, mods, mac))
}

/// 判断按键是否命中任一当前生效的全局命令（供嵌入 WebView 保留全局快捷键）。
pub(crate) fn global_command_matches(
    key: &str,
    mods: KeyMods,
    overrides: &BTreeMap<String, String>,
) -> bool {
    let caps = caps();
    COMMANDS.iter().any(|spec| {
        spec.scope == ShortcutScope::Global
            && command_supported_on(spec, caps)
            && command_matches_with(spec.id, key, mods, caps.is_macos, overrides)
    })
}

/// 真实分发层唯一的“按键 → 命令”匹配入口。
pub(crate) fn matched_command(
    key: &str,
    mods: KeyMods,
    mac: bool,
    overrides: &BTreeMap<String, String>,
) -> Option<&'static CommandSpec> {
    let matches = |spec: &&CommandSpec| {
        !spec.is_system() && command_matches_with(spec.id, key, mods, mac, overrides)
    };
    COMMANDS.iter().filter(|spec| overrides.contains_key(spec.id)).find(matches)
        .or_else(|| COMMANDS.iter().find(matches))
}

pub(crate) fn window_command(
    key: &str,
    mods: KeyMods,
    platform: PlatformCaps,
    overrides: &BTreeMap<String, String>,
) -> Option<&'static str> {
    COMMANDS.iter().find(|spec| {
        spec.scope == Window && command_supported_on(spec, platform)
            && command_matches_with(spec.id, key, mods, platform.is_macos, overrides)
    }).map(|spec| spec.id)
}

/// 冲突确认「替换」：当前命令改用新和弦，旧键位交换给冲突命令，避免任一命令失绑。
pub(crate) fn apply_conflict_swap(
    overrides: &mut BTreeMap<String, String>,
    pending: &PendingConflict,
) {
    let old = effective_chord_with(pending.command_id, overrides);
    write_override(overrides, pending.command_id, &pending.chord);
    if let Some(old) = old {
        write_override(overrides, pending.conflict_id, &old);
    }
}

/// 单项恢复默认：删除覆盖；返回是否确实存在自定义。
pub(crate) fn reset_override(overrides: &mut BTreeMap<String, String>, id: &str) -> bool {
    overrides.remove(id).is_some()
}

/// 全部恢复默认：清空覆盖；返回是否确实存在自定义。
pub(crate) fn reset_all_overrides(overrides: &mut BTreeMap<String, String>) -> bool {
    if overrides.is_empty() {
        return false;
    }
    overrides.clear();
    true
}

/// 设置页展示行：命令规格 + 当前生效和弦 + 是否自定义。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EffectiveRow {
    pub spec: &'static CommandSpec,
    pub chord: Option<Chord>,
    pub custom: bool,
}

/// 行是否命中搜索词：操作名与当前生效和弦（含双平台键帽文案）不区分大小写包含即可。
pub(crate) fn row_matches(
    row: &EffectiveRow,
    query: &str,
    platform: PlatformCaps,
) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    if row.spec.label.to_lowercase().contains(&q)
        || crate::i18n::t(row.spec.label).to_lowercase().contains(&q)
        || row.spec.group.title_key().to_lowercase().contains(&q)
        || row.spec.group.title().to_lowercase().contains(&q)
    {
        return true;
    }
    let Some(chord) = &row.chord else { return false; };
    let mut hay = String::new();
    if chord.mod_key {
        hay.push_str("cmd command ctrl ");
    }
    if chord.alt {
        hay.push_str("option ");
    }
    hay.push_str(&chord.to_wire());
    hay.push(' ');
    hay.push_str(&chord.label(platform));
    hay.push(' ');
    for cap in chord.keycaps(platform) {
        hay.push_str(&cap);
        hay.push(' ');
    }
    let other = PlatformCaps::for_platform(!platform.is_macos, platform.is_macos);
    hay.push_str(&chord.label(other));
    hay.push(' ');
    for cap in chord.keycaps(other) {
        hay.push_str(&cap);
        hay.push(' ');
    }
    hay.to_lowercase().contains(&q)
}

/// 过滤后的生效分组（只保留有命中的分组与行）；空查询返回全部。
pub(crate) fn filtered_rows(
    query: &str,
    overrides: &BTreeMap<String, String>,
    platform: PlatformCaps,
) -> Vec<(ShortcutGroupId, Vec<EffectiveRow>)> {
    ShortcutGroupId::ALL
        .iter()
        .copied()
        .filter_map(|group| {
            let rows: Vec<EffectiveRow> = COMMANDS
                .iter()
                .filter(|spec| {
                    spec.group == group
                        && ((spec.is_system() && !platform.is_wasm) || command_supported_on(spec, platform))
                })
                .filter_map(|spec| {
                    let chord = effective_chord_on(spec, overrides, platform.is_macos);
                    let row = EffectiveRow {
                        spec,
                        custom: is_customized(spec.id, overrides),
                        chord,
                    };
                    row_matches(&row, query, platform).then_some(row)
                })
                .collect();
            (!rows.is_empty()).then_some((group, rows))
        })
        .collect()
}

/// 设置页录制中等待确认的冲突状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingConflict {
    pub command_id: &'static str,
    pub chord: Chord,
    pub conflict_id: &'static str,
}

// ---------- 进程级生效表缓存（供工具栏 / 菜单 / 提示等无 AppView 调用点读取） ----------

static GLOBAL_OVERRIDES: OnceLock<RwLock<BTreeMap<String, String>>> = OnceLock::new();

fn global_overrides() -> &'static RwLock<BTreeMap<String, String>> {
    GLOBAL_OVERRIDES.get_or_init(|| RwLock::new(BTreeMap::new()))
}

/// 同步当前自定义覆盖到进程级缓存（启动加载与每次改键/恢复默认后调用）。
pub(crate) fn sync_global_overrides(overrides: &BTreeMap<String, String>) {
    if let Ok(mut guard) = global_overrides().write() {
        *guard = overrides.clone();
    }
}

/// 当前进程级自定义覆盖快照（独立对照窗等无 AppView 调用点读取同一份生效表）。
pub(crate) fn current_overrides() -> BTreeMap<String, String> {
    global_overrides()
        .read()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

/// 进程级生效和弦。
pub(crate) fn effective_chord(id: &str) -> Option<Chord> {
    let guard = global_overrides().read().ok()?;
    effective_chord_with(id, &guard)
}

/// 进程级生效命令的组合文本（用于悬停提示、菜单角标与动态文案）。
pub(crate) fn command_combo_label(id: &str) -> String {
    effective_chord(id)
        .map(|chord| chord.label(caps()))
        .unwrap_or_default()
}

/// 进程级生效命令的键帽序列。
pub(crate) fn command_keycaps(id: &str, platform: PlatformCaps) -> Vec<String> {
    effective_chord_with(id, &global_overrides().read().map(|g| g.clone()).unwrap_or_default())
        .map(|chord| chord.keycaps(platform))
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "../tests/unit/keymap_tests.rs"]
mod keymap_tests;
