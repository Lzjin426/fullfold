//! 应用设置的 app 侧薄适配层：存储模型、路径隔离与 JSON 读写全部委托 `fullfold_core::config`。

#[cfg(not(target_family = "wasm"))]
use std::path::PathBuf;

pub use fullfold_core::config::settings::{AppSettings as Settings, QuietRepoSettings};

/// 配置目录（`settings.json` 所在目录）：更新待办 / 安装结果等旁路文件也放这里。
#[cfg(not(target_family = "wasm"))]
pub fn config_dir() -> Option<PathBuf> {
    fullfold_core::config::paths::config_dir_for(crate::edition::current())
}

/// 网页演示没有本地配置目录（偏好只在本次页面会话内生效）。
#[cfg(target_family = "wasm")]
pub fn config_dir() -> Option<PathBuf> {
    None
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
    let settings = fullfold_core::config::settings::load_for_edition(crate::edition::current());
    // 进程级网络出口跟随设置为准：视频探测/下载、抓图与引擎安装共用同一套代理。
    fullfold_core::net::set_proxy_config(settings.proxy_config());
    settings
}

#[cfg(target_family = "wasm")]
pub fn save(_settings: &Settings) {}

#[cfg(not(target_family = "wasm"))]
pub fn save(settings: &Settings) {
    fullfold_core::config::settings::save_for_edition(crate::edition::current(), settings);
    fullfold_core::net::set_proxy_config(settings.proxy_config());
}

/// 四个窗口字段齐全且尺寸为正时，返回可恢复的矩形。
pub fn window_bounds(settings: &Settings) -> Option<crate::window_state::SavedBounds> {
    let (Some(x), Some(y), Some(w), Some(h)) = (
        settings.window_x,
        settings.window_y,
        settings.window_w,
        settings.window_h,
    ) else {
        return None;
    };
    if w == 0 || h == 0 {
        return None;
    }
    let bounds = crate::window_state::SavedBounds::new(x as f32, y as f32, w as f32, h as f32);
    bounds.is_valid().then_some(bounds)
}

/// 把窗口矩形写回设置（四舍五入到整数逻辑像素）。
pub fn set_window_bounds(settings: &mut Settings, bounds: crate::window_state::SavedBounds) {
    settings.window_x = Some(bounds.x.round() as i32);
    settings.window_y = Some(bounds.y.round() as i32);
    settings.window_w = Some(bounds.w.round().max(1.0) as u32);
    settings.window_h = Some(bounds.h.round().max(1.0) as u32);
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;

    #[test]
    fn config_dir_matches_current_edition() {
        let dir = config_dir().expect("当前平台应能解析出配置目录");
        let expected = crate::edition::current().app_dir();
        assert_eq!(dir.file_name().and_then(|s| s.to_str()), Some(expected));
    }

    #[test]
    fn window_bounds_roundtrip_and_invalid_rejection() {
        let mut s = Settings::default();
        assert!(window_bounds(&s).is_none());
        set_window_bounds(
            &mut s,
            crate::window_state::SavedBounds::new(-120.5, 64.4, 1360.0, 860.0),
        );
        assert_eq!(
            window_bounds(&s),
            Some(crate::window_state::SavedBounds::new(-121.0, 64.0, 1360.0, 860.0))
        );
        s.window_w = Some(0);
        assert!(window_bounds(&s).is_none());
    }
}
