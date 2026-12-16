//! 离线内置的版本亮点（Quiet 式侧栏底部更新卡的数据源）。
//!
//! 设计要点：
//! - 数据随安装包编译进二进制，断网也能秒开，不依赖任何网络请求；
//! - 每个版本按实际改动列出更新，条数不限。跨多版本升级时，侧栏只展示最新一版；
//! - 触发判定是纯函数，便于覆盖全新安装、升级、重启、降级、非法版本串等边界。

/// 一条版本亮点：短标题 + 一句说明。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Highlight {
    pub title: &'static str,
    pub detail: &'static str,
}

/// 侧栏卡片摘要条目：短标题 + 是否置顶强调（主题蓝加粗）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CardItem {
    pub title: &'static str,
    pub featured: bool,
}

/// 一个版本的亮点清单。
#[derive(Clone, Copy, Debug)]
pub struct Release {
    pub version: &'static str,
    /// 侧栏卡片摘要；旧版本未单列摘要时留空，卡片回退展示 `highlights` 标题。
    pub card: Option<&'static [CardItem]>,
    /// 版本历史完整清单（标题 + 说明），设置 → 关于逐条展示。
    pub highlights: &'static [Highlight],
}

impl Release {
    /// 卡片底部「查看全部 N 项更新」的 N：自动取该版本的完整历史条数，不设上限。
    pub fn update_count(&self) -> usize {
        self.highlights.len()
    }
}

/// 0.1.3 侧栏卡片摘要：仅列 10 条短标题（前 4 条置顶强调），完整 42 项标题与说明见版本历史。
const CARD_0_1_3: &[CardItem] = &[
    CardItem {
        title: "新增独立图片对照窗",
        featured: true,
    },
    CardItem {
        title: "浏览器插件升级",
        featured: true,
    },
    CardItem {
        title: "剪藏标注系统优化",
        featured: true,
    },
    CardItem {
        title: "Mac 版接入 iCloud 照片",
        featured: true,
    },
    CardItem {
        title: "自定义快捷键与全局粘贴",
        featured: false,
    },
    CardItem {
        title: "视频下载与播放优化",
        featured: false,
    },
    CardItem {
        title: "外部图库加载性能优化",
        featured: false,
    },
    CardItem {
        title: "修复大图模糊和快看抖动",
        featured: false,
    },
    CardItem {
        title: "修复列表跳动和顶栏重叠",
        featured: false,
    },
    CardItem {
        title: "修复插件截图偏移及误截",
        featured: false,
    },
];

/// 完整更新历史（GitHub Releases 页面）。
pub const RELEASES_URL: &str = "https://github.com/Lzjin426/fullfold/releases";

/// 内置版本亮点。发版前必须为 `Cargo.toml` 的当前版本补一条，
/// `scripts/release_checklist.py` 与 `sh scripts/check.sh` 会自动核对。
pub const RELEASES: &[Release] = &[
    Release {
        version: "0.1.3",
        card: Some(CARD_0_1_3),
        highlights: &[
            Highlight {
                title: "新增独立图片对照窗",
                detail: "从主图库、外部图库或图片详情拖出单张图片，松手打开置顶对照窗。也能从右键菜单或详情工具栏打开。在 Mac 上按住 ⌥ 再开始拖动，可把原文件复制到其他应用。",
            },
            Highlight {
                title: "网页图片拖拽收藏",
                detail: "打开新版浏览器插件的拖图开关。把网页图片拖进右上角浅蓝描边的「存入 Fullfold」，看到实心蓝和「松开保存」后松手即可。",
            },
            Highlight {
                title: "网页图片筛选与批量保存",
                detail: "打开插件的「挑选本页图片」，在高清图和全部图片之间切换，支持全选和反选。单次最多 50 张。",
            },
            Highlight {
                title: "区域截图与剪贴板支持",
                detail: "自由框选区域后，可以复制到剪贴板或直接存入 Fullfold。菜单移除了整页长图和可视区域截图。",
            },
            Highlight {
                title: "剪藏标注系统优化",
                detail: "支持高亮、横线、波浪线三种标注样式和八种颜色。边注与对应原文对齐，便于对照阅读。",
            },
            Highlight {
                title: "Mac 版接入 Apple / iCloud 照片",
                detail: "Mac 上可以查看获准访问的照片和视频，切换「全部照片」与「个人收藏」。云端内容按需加载，浏览不会改动系统相册。",
            },
            Highlight {
                title: "修复大图显示模糊",
                detail: "修复部分高分辨率图片打开后仍显示低清预览的问题，详情和快看会保留正在看的原图。",
            },
            Highlight {
                title: "修复快看画面及背景抖动",
                detail: "减少静止画面反复解码和重绘，关闭或切图后释放上一张大图占用的内存。",
            },
            Highlight {
                title: "修复剪藏列表跳动及异常边框",
                detail: "点击卡片周围空白时不再挤窄整列。键盘导航仍保留可见的焦点提示。",
            },
            Highlight {
                title: "视频下载进度显示",
                detail: "封面下方显示下载进度，右下角的小圆点汇总下载状态。任务失败后可以重试。",
            },
            Highlight {
                title: "快捷键自定义设置",
                detail: "快捷键按系统显示对应符号，点击就能录入新组合。遇到冲突会提示。",
            },
            Highlight {
                title: "全局粘贴、搜索与窗口控制",
                detail: "开启全局快捷粘贴后，在其他应用复制的图片或链接可以直接存入 Fullfold。还可以为唤出搜索和显示或隐藏窗口设置快捷键，具体支持范围取决于系统。",
            },
            Highlight {
                title: "Mac 跨窗口拖拽动效",
                detail: "图片越过窗口边缘时先跟着鼠标放大，松手后再展开。拖回窗口会缩回。普通拖出不会在桌面留下副本。",
            },
            Highlight {
                title: "对照窗缩放与置顶控制",
                detail: "支持缩放、平移、适应窗口、按实际大小查看和取消置顶。重复打开同一张图时，回到已有窗口。",
            },
            Highlight {
                title: "外部图库浏览位置恢复",
                detail: "Quiet、Obsidian 和本机文件夹会复用近期浏览结果和滚动位置。侧栏先显示上次的数量，再在后台更新。",
            },
            Highlight {
                title: "外部图库加载性能优化",
                detail: "浏览 Apple 照片时不再逐张查询原件名。其他外部图库再次扫描时，未变更的图片可以复用已读过的尺寸。",
            },
            Highlight {
                title: "浏览器插件菜单调整",
                detail: "打开插件即可剪藏当前网页、区域截图或挑选本页图片。拖图开关也放在这里，文件夹、标签和站点规则收进右上角的设置。",
            },
            Highlight {
                title: "修复截图偏移及跨标签页误截",
                detail: "按页面缩放比例裁切。中途切换标签页会丢弃这次截图。若页面滚动或缩放使原选区失效，会提示重新框选。",
            },
            Highlight {
                title: "截图失败提示与重试",
                detail: "遇到授权不足、剪贴板写入失败或插件刚更新时，会提示下一步。选区仍然有效时，可直接重试。",
            },
            Highlight {
                title: "保存结果与重复收藏提示",
                detail: "区分「已存入」「已在库中」和「结果未确认」。同一张图还在保存时，再拖一次会提醒正在处理。",
            },
            Highlight {
                title: "离线任务重试优化",
                detail: "批量保存时，成功的图片不再重复发送。失败或尚未确认的图片保留在队列里，自动重试停止后仍可手动重试。",
            },
            Highlight {
                title: "纯净阅读与网页快照标注同步",
                detail: "纯净阅读和网页快照可以查看同一条标注。切换模式或文章时先保存正在编辑的批注。",
            },
            Highlight {
                title: "正文配图尺寸调整",
                detail: "拖动图片外侧的四角，在正文宽度的 25% 到 100% 之间调整。双击折角恢复默认宽度，导出到 Quiet 时保留居中和宽度设置。",
            },
            Highlight {
                title: "网页快照外链跳转",
                detail: "点击外链用系统浏览器打开，页内链接仍在原文中跳转。找不到按钮目标时，可以返回原网页。",
            },
            Highlight {
                title: "导出目录搜索与层级展示",
                detail: "目标目录改为可展开的树状列表，搜索会展开上级文件夹。Obsidian 仓库重名时才显示上级目录，方便区分。",
            },
            Highlight {
                title: "视频原生播放控件",
                detail: "文章、放大查看和图库视频沿用原生播放控件。从放大画面回到文章时从原来的位置继续播放。",
            },
            Highlight {
                title: "图库视频预览与播放",
                detail: "本机文件夹等外部图库支持显示视频封面和时长，可以在快看与详情中播放。",
            },
            Highlight {
                title: "视频切换与播放状态管理",
                detail: "切换视频或关闭预览时停止上一个视频。窗口被遮挡时，推迟加载暂时看不到的视频。",
            },
            Highlight {
                title: "下载任务退出提醒",
                detail: "确认退出后，等待下载任务停止并清理临时文件。",
            },
            Highlight {
                title: "支持 F6 切换焦点区域",
                detail: "按 F6 或 Shift + F6 在不同区域间移动焦点，方向键继续操作列表。",
            },
            Highlight {
                title: "支持 Tab 切换搜索范围",
                detail: "按 ⌘K 或 Ctrl+K 打开搜索，按 Tab 或 Shift + Tab 切换搜索范围，光标留在输入框。",
            },
            Highlight {
                title: "侧栏文件夹切换优化",
                detail: "点击文件夹进入对应列表，顶栏显示文件夹名和数量。剪藏区的加号直接新建文件夹。",
            },
            Highlight {
                title: "更新安装与重启确认",
                detail: "左下角的圆形标记提示更新进度。新版下载好后，等你确认再安装重启。「关于」页集中显示更新状态和版本历史。",
            },
            Highlight {
                title: "修复跨窗口拖图截断及重影",
                detail: "Mac 上单图拖动改用同一张预览。修正快速拖回又拖出时，图片偏离鼠标的问题。",
            },
            Highlight {
                title: "修复相册计数及权限显示异常",
                detail: "区分未授权、读取中和空相册。访问范围变小时，清理旧列表、计数和预览，重新核对后再显示。",
            },
            Highlight {
                title: "修复图库切换后显示旧内容",
                detail: "快速切换来源时，丢弃上一个图库迟到的结果，避免覆盖当前画面。",
            },
            Highlight {
                title: "修复长文滚动及标注异常",
                detail: "修正长文滚动时一处可能导致闪退的问题，以及同段多条标注显示不全、收起边注仍留刻度的问题。",
            },
            Highlight {
                title: "修复搜索快捷键偶发失效",
                detail: "修复部分页面按搜索快捷键没有反应、切换范围时输入框失去焦点，以及阅读界面复制没有跟随改键的问题。",
            },
            Highlight {
                title: "修复顶栏重叠及弹窗偏移",
                detail: "改善窄窗口下标题、数量与按钮挤在一起的情况，减少新建、重命名和导出弹窗因内容变化而跳位。",
            },
            Highlight {
                title: "降低后台图片缓存占用",
                detail: "限制图片、视频封面和相册预览的缓存占用，应用退到后台后收缩缓存。",
            },
            Highlight {
                title: "官网与在线试玩语言同步",
                detail: "官网与试玩界面同步切换语言，无需重新载入，保留选中项和阅读位置。",
            },
            Highlight {
                title: "提升在线试玩图片清晰度",
                detail: "更换高清演示素材，修复部分静态 WebP 图片误判为动图、刷新后仍显示旧图片的问题。",
            },
        ],
    },
    Release {
        version: "0.1.2",
        card: None,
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
        card: None,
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
        card: None,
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
                detail: "顶栏新增查找入口，支持中文输入法与双色高亮跳转，长文定位更顺手。",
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
        card: None,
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
        card: None,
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
        card: None,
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
        card: None,
        highlights: &[
            Highlight {
                title: "检查器一键开关",
                detail: "图库默认展开并记住偏好，剪藏时自动收起，不挡正文。",
            },
            Highlight {
                title: "统一快捷键",
                detail: "支持归档、导出与快捷键速查卡，键帽随平台自动适配。",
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
    fn every_registered_release_has_nonempty_highlights() {
        for release in RELEASES {
            assert!(
                !release.highlights.is_empty(),
                "版本 {} 缺少更新内容",
                release.version
            );
            for highlight in release.highlights {
                assert!(!highlight.title.trim().is_empty());
                assert!(!highlight.detail.trim().is_empty());
            }
        }
    }

    #[test]
    fn latest_release_card_summary_is_separate_from_full_history() {
        let release = release_for("0.1.3").expect("0.1.3 必须内置");
        let card = release.card.expect("0.1.3 卡片应使用独立摘要");
        assert_eq!(card.len(), 10);
        assert!(
            card[..4].iter().all(|item| item.featured),
            "前 4 条置顶强调"
        );
        assert!(
            card[4..].iter().all(|item| !item.featured),
            "后 6 条次级样式"
        );
        assert!(card.iter().all(|item| !item.title.trim().is_empty()));
        assert_eq!(release.highlights.len(), 42, "版本历史保留全部 42 项");
        assert_eq!(release.update_count(), 42, "查看全部 N 自动取完整历史条数");
        assert!(release
            .highlights
            .iter()
            .all(|h| !h.title.trim().is_empty() && !h.detail.trim().is_empty()));
    }

    #[test]
    fn older_releases_without_card_fall_back_to_highlight_titles() {
        let old = release_for("0.1.2").expect("0.1.2 保留");
        assert!(old.card.is_none(), "旧版本卡片回退展示亮点标题");
        assert_eq!(old.update_count(), old.highlights.len());
    }

    #[test]
    fn release_copy_has_english_translations() {
        use crate::i18n::{has_key, translate_for, Lang};
        let release = release_for("0.1.3").expect("0.1.3 必须内置");
        let mut keys: Vec<&'static str> = release
            .highlights
            .iter()
            .flat_map(|h| [h.title, h.detail])
            .collect();
        if let Some(card) = release.card {
            keys.extend(card.iter().map(|item| item.title));
        }
        for key in keys {
            assert!(has_key(key), "缺少英文词典：{key}");
            let en = translate_for(Lang::En, key);
            assert!(!en.trim().is_empty() && en != key, "英文译文缺失：{key}");
        }
        assert_eq!(
            translate_for(Lang::En, "查看全部 {} 项更新"),
            "View all {0} updates"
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
