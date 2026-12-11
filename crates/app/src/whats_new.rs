//! 离线内置的版本亮点（Quiet 式侧栏底部更新卡的数据源）。
//!
//! 设计要点：
//! - 数据随安装包编译进二进制，断网也能秒开，不依赖任何网络请求；
//! - 只登记「当前版本」的 3–5 条人话亮点，跨多版本升级也只展示最新一版；
//! - 触发判定是纯函数，便于覆盖全新安装、升级、重启、降级、非法版本串等边界。

/// 一条版本亮点：短标题 + 一句说明。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Highlight {
    pub title: &'static str,
    pub detail: &'static str,
}

/// 一个版本的亮点清单。
#[derive(Clone, Copy, Debug)]
pub struct Release {
    pub version: &'static str,
    pub highlights: &'static [Highlight],
}

/// 完整更新历史（GitHub Releases 页面）。
pub const RELEASES_URL: &str = "https://github.com/Lzjin426/fullfold/releases";

/// 内置版本亮点。发版前必须为 `Cargo.toml` 的当前版本补一条，
/// `scripts/release_checklist.py` 与 `sh scripts/check.sh` 会自动核对。
pub const RELEASES: &[Release] = &[
    Release {
        version: "0.0.4",
        highlights: &[
            Highlight {
                title: "自动更新更省心",
                detail: "校验后静默安装并自动重启，侧栏底部胶囊六态提示进度，开启自动更新即自动下载新版。",
            },
            Highlight {
                title: "更新失败有记录",
                detail: "安装失败与待手动安装状态落盘，不会对同一版本反复自动重试。",
            },
            Highlight {
                title: "阅读目录刻度条",
                detail: "纯净阅读左缘以刻度条就地展开目录，滚动高亮跟随、窄窗自动收起，刻度间距不再溢出。",
            },
            Highlight {
                title: "按钮与开关统一",
                detail: "按主界面标准收编按钮与开关，视觉与交互在全应用保持一致。",
            },
            Highlight {
                title: "旧版插件有提醒",
                detail: "按浏览器识别并提醒升级扩展，启动轻提示、弹窗与设置列表三处可见。",
            },
        ],
    },
    Release {
        version: "0.0.3",
        highlights: &[
            Highlight {
                title: "看图更快更稳",
                detail: "空格速看、双击进详情，超大原图先出低清首帧再补高清，不再空白、闪动或响提示音。",
            },
            Highlight {
                title: "多平台剪藏",
                detail: "X、小红书、B 站与微信公众号深度适配，正文、原图与整页离线快照一次存全。",
            },
            Highlight {
                title: "Quiet 四色高亮",
                detail: "划词按黄绿蓝粉四色原位写入 Quiet，文字批注自动落到对应段落。",
            },
            Highlight {
                title: "侧栏更清爽",
                detail: "主导航精简为收件箱/全部/归档，回收站移到底部，新增未分类与未标签筛选。",
            },
            Highlight {
                title: "开发版不串台",
                detail: "Fullfold Dev 独立配置、日志与端口且不自动更新；插件会标明连到正式版还是开发版。",
            },
        ],
    },
    Release {
        version: "0.0.2",
        highlights: &[
            Highlight {
                title: "检查器一键开关",
                detail: "图库默认展开并记住偏好，剪藏时自动收起，不挡正文。",
            },
            Highlight {
                title: "统一快捷键",
                detail: "E 归档、Shift+E 导出，按 ? 随时呼出快捷键速查卡。",
            },
            Highlight {
                title: "X 帖子与长文章",
                detail: "长串自动补齐、引用与卡片完整保留，原图直存更清晰。",
            },
            Highlight {
                title: "Windows 一键安装",
                detail: "向导装完即用，更新检查自动认领安装包并核对文件完整。",
            },
        ],
    },
];

/// 侧栏更新卡最多展示的亮点条数；设置页版本历史不受此限。
pub const CARD_HIGHLIGHT_LIMIT: usize = 4;

/// 侧栏更新卡要展示的亮点：只取前几条标题，详细说明留给设置里的版本历史。
pub fn card_highlights(release: &Release) -> &[Highlight] {
    let len = release.highlights.len().min(CARD_HIGHLIGHT_LIMIT);
    &release.highlights[..len]
}

/// 当前编译版本对应的高亮条目；未登记时返回 `None`（卡片会保持安静）。
pub fn current_release() -> Option<&'static Release> {
    release_for(env!("CARGO_PKG_VERSION"))
}

/// 按版本号查内置条目。
pub fn release_for(version: &str) -> Option<&'static Release> {
    RELEASES.iter().find(|release| release.version == version)
}

/// 全新安装：既没有历史库，也没有上次打开的库路径。
///
/// 只看 `recent` 会把「上次库路径失效、重新选库」的老用户误判成新装，
/// 从而静默吞掉本该出现的版本亮点。
pub fn is_fresh_install(recent_is_empty: bool, last: Option<&str>) -> bool {
    recent_is_empty && last.is_none()
}

/// 卡内滚动渐隐：内容真的溢出，且还没滚到底时才显示。
///
/// `offset_y` 为负值（向下滚动为负）；滚到底时 `-offset_y >= max_offset_y`，
/// 渐隐必须消失，不能永久盖住最后一条说明。
pub fn fade_visible(max_offset_y: f32, offset_y: f32) -> bool {
    max_offset_y > 2.0 && -offset_y < max_offset_y - 2.0
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_install_requires_no_last_library_too() {
        assert!(is_fresh_install(true, None));
        assert!(!is_fresh_install(false, None), "有历史库的老用户不是新装");
        assert!(
            !is_fresh_install(true, Some("C:\\Users\\a\\Library")),
            "上次库路径还在时，重选库不能被当成新装"
        );
    }

    #[test]
    fn fade_only_while_content_overflows_and_not_at_bottom() {
        assert!(!fade_visible(0.0, 0.0), "不溢出时没有渐隐");
        assert!(!fade_visible(1.0, 0.0), "1px 抖动不算溢出");
        assert!(fade_visible(120.0, 0.0), "溢出且停在顶部时显示渐隐");
        assert!(fade_visible(120.0, -60.0), "滚到中间仍有渐隐");
        assert!(!fade_visible(120.0, -120.0), "滚到底渐隐必须消失");
        assert!(!fade_visible(120.0, -119.0), "距底部 1px 内视为到底");
    }

    #[test]
    fn parses_plain_and_v_prefixed_versions() {
        assert_eq!(parse_version("0.0.2"), Some((0, 0, 2)));
        assert_eq!(parse_version("v1.2.30"), Some((1, 2, 30)));
        assert_eq!(parse_version(" 0.1.0 "), Some((0, 1, 0)));
        assert_eq!(parse_version("0.0"), None);
        assert_eq!(parse_version("0.0.2.1"), None);
        assert_eq!(parse_version("abc"), None);
        assert_eq!(parse_version("0.0.x"), None);
    }

    #[test]
    fn fresh_install_records_silently_without_showing() {
        let t = decide(None, "0.0.2", true, false, false);
        assert!(!t.show, "全新安装绝不展示更新卡");
        assert!(t.record, "全新安装要静默记录当前版本");
    }

    #[test]
    fn onboarding_records_silently_without_showing() {
        let t = decide(None, "0.0.2", false, true, false);
        assert!(!t.show);
        assert!(t.record);
    }

    #[test]
    fn upgrade_shows_once_then_stays_quiet_across_restarts() {
        let first = decide(Some("0.0.1"), "0.0.2", false, false, false);
        assert!(first.show, "旧版升新版应展示一次");
        assert!(first.record, "一展示就要把当前版本落盘");
        let restart = decide(Some("0.0.2"), "0.0.2", false, false, false);
        assert!(!restart.show, "重启后同版不应复现");
        assert!(!restart.record);
    }

    #[test]
    fn legacy_user_without_field_sees_card_once() {
        let t = decide(None, "0.0.2", false, false, false);
        assert!(t.show, "已有图库的老用户首次引入字段应看到一次");
        assert!(t.record);
    }

    #[test]
    fn same_or_downgraded_version_never_shows() {
        assert!(!decide(Some("0.0.2"), "0.0.2", false, false, false).show);
        assert!(!decide(Some("0.0.3"), "0.0.2", false, false, false).show);
    }

    #[test]
    fn multi_version_jump_shows_latest_release_only() {
        let t = decide(
            Some("0.0.0"),
            env!("CARGO_PKG_VERSION"),
            false,
            false,
            false,
        );
        assert!(t.show);
        // 卡片数据只取当前版本这一条，不逐版回放。
        assert!(release_for("0.0.0").is_none());
        assert_eq!(
            current_release().map(|r| r.version),
            Some(env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn invalid_versions_fall_back_safely() {
        // 旧值非法：当作没记录过，展示一次并写入当前版本。
        let broken_old = decide(Some("nightly"), "0.0.2", false, false, false);
        assert!(broken_old.show);
        assert!(broken_old.record);
        // 当前值非法：不展示也不写。
        let broken_current = decide(Some("0.0.1"), "dev", false, false, false);
        assert!(!broken_current.show);
        assert!(!broken_current.record);
    }

    #[test]
    fn perf_mode_never_shows_or_records() {
        let t = decide(None, "0.0.2", false, false, true);
        assert!(!t.show);
        assert!(!t.record);
    }

    #[test]
    fn every_registered_release_has_three_to_five_highlights() {
        for release in RELEASES {
            assert!(
                (3..=5).contains(&release.highlights.len()),
                "版本 {} 的亮点数量应为 3–5 条",
                release.version
            );
            for highlight in release.highlights {
                assert!(!highlight.title.trim().is_empty());
                assert!(!highlight.detail.trim().is_empty());
            }
        }
    }

    #[test]
    fn card_caps_highlights_at_four_and_keeps_titles_in_order() {
        for release in RELEASES {
            let shown = card_highlights(release);
            assert!(
                shown.len() <= CARD_HIGHLIGHT_LIMIT,
                "更新卡最多 {} 条，版本 {} 展示了 {} 条",
                CARD_HIGHLIGHT_LIMIT,
                release.version,
                shown.len()
            );
            let expected = &release.highlights[..shown.len()];
            assert_eq!(shown, expected, "按原有顺序截取前几条");
        }
        let with_five = RELEASES
            .iter()
            .find(|release| release.highlights.len() > CARD_HIGHLIGHT_LIMIT)
            .expect("至少有一个版本登记了超过 4 条亮点，才能验证上限生效");
        assert_eq!(card_highlights(with_five).len(), CARD_HIGHLIGHT_LIMIT);
        // 0.0.4 登记了 5 条：更新卡必须按顺序只列前 4 条标题，第 5 条留给设置页历史。
        let v004 = release_for("0.0.4").expect("0.0.4 已登记亮点");
        let titles: Vec<&str> = card_highlights(v004).iter().map(|h| h.title).collect();
        assert_eq!(
            titles,
            vec![
                "自动更新更省心",
                "更新失败有记录",
                "阅读目录刻度条",
                "按钮与开关统一",
            ],
            "0.0.4 有 5 条亮点，更新卡只列前 4 条且保持原顺序"
        );
    }

    #[test]
    fn current_version_is_registered() {
        assert!(
            current_release().is_some(),
            "当前版本 {} 尚未在 whats_new.rs 登记亮点",
            env!("CARGO_PKG_VERSION")
        );
    }
}
