/// 解析 `x.y.z` 形式的版本号；非法字符串返回 `None`。
pub fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let text = text.trim().trim_start_matches('v');
    let mut parts = text.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next()?.parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// 本次启动对更新卡片的处理决定。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trigger {
    /// 是否在侧栏底部展示更新卡片。
    pub show: bool,
    /// 是否静默把当前版本记为已读（不展示）。
    pub record: bool,
}

/// 纯触发判定。
///
/// - `fresh_install`：全新安装（无历史库）或新手引导正在显示；
/// - `onboarding`：首次建库引导页可见；
/// - `perf_mode`：性能基准模式，绝不弹卡片、也不写已读。
pub fn decide(
    last_seen: Option<&str>,
    current: &str,
    fresh_install: bool,
    onboarding: bool,
    perf_mode: bool,
) -> Trigger {
    if perf_mode {
        return Trigger {
            show: false,
            record: false,
        };
    }
    // 全新安装 / 引导页：静默记录，绝不和新手引导撞车。
    if fresh_install || onboarding {
        return Trigger {
            show: false,
            record: true,
        };
    }
    let Some(current_parsed) = parse_version(current) else {
        // 当前版本号都读不出来时不冒险打扰用户。
        return Trigger {
            show: false,
            record: false,
        };
    };
    match last_seen.and_then(parse_version) {
        Some(seen) if seen >= current_parsed => Trigger {
            show: false,
            record: false,
        },
        // 老用户首次引入字段（None）或确实升级：展示一次并立即记已读。
        _ => Trigger {
            show: true,
            record: true,
        },
    }
}
