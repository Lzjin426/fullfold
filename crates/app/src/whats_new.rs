//! 离线内置的版本亮点（Quiet 式侧栏底部更新卡的数据源）。
//!
//! 设计要点：
//! - 数据随安装包编译进二进制，断网也能秒开，不依赖任何网络请求；
//! - 只登记「当前版本」的 3–8 条人话亮点，跨多版本升级也只展示最新一版；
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
        version: "0.1.2",
        highlights: &[
            Highlight {
                title: "中英文双语界面",
                detail: "桌面端与浏览器插件完整支持简体中文和英文，支持跟随系统或手动切换。",
            },
            Highlight {
                title: "外部仓库只读看图",
                detail: "侧栏直接按色板浏览 Quiet、Obsidian 或本机文件夹里的图片，秒开不闪白，点所在文档直达原笔记。",
            },
            Highlight {
                title: "一键导出到 Obsidian",
                detail: "全新统一导出弹窗，同时支持导出到 Quiet 与 Obsidian，并支持就地新建子文件夹。",
            },
            Highlight {
                title: "全局搜索与设置页重做",
                detail: "全新极简全局搜索浮层，设置全页清爽重构、控件统一对齐，新增独立「快捷键」页并适配各平台键位。",
            },
            Highlight {
                title: "浏览器插件焕新与自动配对",
                detail: "插件弹窗全新设计，打开自动匹配本机客户端，剪藏一步到位。",
            },
            Highlight {
                title: "看图与触控板手感升级",
                detail: "重做空格快看和大图查看交互，缩放、拖拽与切图复位更跟手顺滑。",
            },
            Highlight {
                title: "macOS 窗口与视频修复",
                detail: "修复切后台/最小化后出现透明空框、点程序坞唤不回、正文已下载视频点不动，以及悬停提示叠在一起的问题。",
            },
            Highlight {
                title: "更新更稳与透明匿名统计",
                detail: "检查更新改经官网中转加速（失败自动兜底），新增可在设置里一键关闭的匿名使用统计。",
            },
        ],
    },
    Release {
        version: "0.1.1",
        highlights: &[
            Highlight {
                title: "新版筛选与二维调色板",
                detail: "主色改为 9 彩 + 白灰黑拼接色带，点彩虹小环原地展开二维调色板与色号输入，找图配色更顺手。",
            },
            Highlight {
                title: "全界面去重变轻",
                detail: "设置页与阅读器排版浮层改为轻柔无槽文字轻选，右侧信息栏选标签/文件夹同色微沉底，浅深色更耐看。",
            },
            Highlight {
                title: "顶栏气泡与设置越界修复",
                detail: "顶栏搜索悬停提示完整浮在筛选条件条之上，修复设置页更新开关越界与高级页长版本号压住按钮。",
            },
            Highlight {
                title: "Windows 正式版无黑窗",
                detail: "修复 Windows 正式版双击启动时弹出控制台黑窗的回退，并加入防回退保护。",
            },
        ],
    },
    Release {
        version: "0.1.0",
        highlights: &[
            Highlight {
                title: "正文原位视频剪藏与播放",
                detail: "剪藏网页自动在正文原位保留单条或多条视频，阅读时点一下原位极速下载，下完自动开播。",
            },
            Highlight {
                title: "X 与多平台剪藏加固",
                detail: "修复全站首图白边，X 短推文去重复大标题、长串不再混入评论，离线快照完整保留视频封面。",
            },
            Highlight {
                title: "纯净阅读页内查找",
                detail: "顶栏新增查找入口（Cmd/Ctrl+F），支持中文输入法与双色高亮跳转，长文定位更顺手。",
            },
            Highlight {
                title: "触控板捏合缩放看图",
                detail: "空格快看、大图详情与外部仓库图库统一支持双指捏合缩放与拖拽平移，直接快速出原图。",
            },
            Highlight {
                title: "更新断点续传与减负",
                detail: "自动更新支持断点续传；阅读顶栏与设置页精简瘦身，长库名不再挤压侧栏底部按钮。",
            },
            Highlight {
                title: "Quiet 导出与外部仓库",
                detail: "支持一键将剪藏正文、配图与四色高亮导出到 Quiet，并在侧栏直接按色板浏览外部仓库图库。",
            },
        ],
    },
    Release {
        version: "0.0.5",
        highlights: &[
            Highlight {
                title: "七站深度剪藏",
                detail: "知乎、微博、Pinterest、飞书文档、少数派、掘金与 CSDN 专项适配，正文、原图与离线快照一次存全。",
            },
            Highlight {
                title: "站点图标自动采集",
                detail: "剪藏时自动找到网站图标并随条目保存，图库卡片与检查器一眼认出出处。",
            },
            Highlight {
                title: "更多图片格式",
                detail: "SVG、TIFF、BMP、ICO 入库自动转出 PNG，灯箱、剪贴板与导出都能正常使用。",
            },
            Highlight {
                title: "图片还原更完整",
                detail: "懒加载、srcset 与 noscript 回退图都能正确取回，X 图片查看页不再缺图。",
            },
            Highlight {
                title: "文章图片上限 500",
                detail: "单篇文章最多可存 500 张图，超限时明确提醒，长图集不再半途截断。",
            },
            Highlight {
                title: "长文滚动更稳",
                detail: "正文图片先按真实尺寸占位，加载完成不再跳动打乱阅读位置。",
            },
            Highlight {
                title: "界面细节打磨",
                detail: "图库空间更名「图像」，文件夹可自定义图标颜色，快捷键速查表按平台显示。",
            },
        ],
    },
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
    fn every_registered_release_has_three_to_eight_highlights() {
        for release in RELEASES {
            assert!(
                (3..=8).contains(&release.highlights.len()),
                "版本 {} 的亮点数量应为 3–8 条",
                release.version
            );
            for highlight in release.highlights {
                assert!(!highlight.title.trim().is_empty());
                assert!(!highlight.detail.trim().is_empty());
            }
        }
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
