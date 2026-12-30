//! 离线内置的版本亮点（Quiet 式侧栏底部更新卡的数据源）。
//!
//! 设计要点：
//! - 数据随安装包编译进二进制，断网也能秒开，不依赖任何网络请求；
//! - 当前版本按用户可感知的亮点写 3～6 条极简文案，历史版本保留完整记录。跨多版本升级时，侧栏只展示最新一版；
//! - 触发判定是纯函数，便于覆盖全新安装、升级、重启、降级、非法版本串等边界。

/// 更新大类（固定顺序：新增、改进、修复、移除；无内容的分类不展示）。
/// 判定口径见 `docs/RELEASE-NOTES.md`：用户以前做不了→新增；以前能做、现在更顺手→改进；
/// 以前是坏的、现在修好了→修复；真删了能力或入口→移除。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    New,
    Improved,
    Fixed,
    Removed,
}

impl ChangeKind {
    /// 固定展示顺序。
    pub const ORDER: [ChangeKind; 4] = [
        ChangeKind::New,
        ChangeKind::Improved,
        ChangeKind::Fixed,
        ChangeKind::Removed,
    ];

    /// 中文分类标题（`i18n` 词典提供英文）。
    pub const fn label(self) -> &'static str {
        match self {
            ChangeKind::New => "新增",
            ChangeKind::Improved => "改进",
            ChangeKind::Fixed => "修复",
            ChangeKind::Removed => "移除",
        }
    }
}

/// 一条版本亮点：短标题 + 一句说明 + 所属大类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Highlight {
    pub title: &'static str,
    pub detail: &'static str,
    /// 更新大类；旧版本条目为 `None`（保持平铺展示，不追改历史）。
    pub kind: Option<ChangeKind>,
}

/// 一个版本的亮点清单。
#[derive(Clone, Copy, Debug)]
pub struct Release {
    pub version: &'static str,
    /// 侧栏卡片摘要；未单列摘要时展示 `highlights` 标题。
    pub card: Option<&'static [&'static str]>,
    /// 版本历史完整清单（标题 + 说明），设置 → 关于逐条展示。
    pub highlights: &'static [Highlight],
}

impl Release {
    /// 卡片底部「查看全部 N 项更新」的 N：自动取该版本的完整历史条数，不设上限。
    pub fn update_count(&self) -> usize {
        self.highlights.len()
    }

    /// 按固定分类顺序分组；空分类不出现。旧版本条目（`kind: None`）保持原顺序平铺，
    /// 不追改历史。
    pub fn groups(&self) -> Vec<(Option<ChangeKind>, Vec<&'static Highlight>)> {
        if self.highlights.iter().all(|item| item.kind.is_none()) {
            return if self.highlights.is_empty() {
                Vec::new()
            } else {
                vec![(None, self.highlights.iter().collect())]
            };
        }
        let mut out = Vec::new();
        for kind in ChangeKind::ORDER {
            let items: Vec<&'static Highlight> = self
                .highlights
                .iter()
                .filter(|item| item.kind == Some(kind))
                .collect();
            if !items.is_empty() {
                out.push((Some(kind), items));
            }
        }
        let rest: Vec<&'static Highlight> = self
            .highlights
            .iter()
            .filter(|item| item.kind.is_none())
            .collect();
        if !rest.is_empty() {
            out.push((None, rest));
        }
        out
    }
}

/// 0.1.3 侧栏卡片摘要，完整标题与说明见版本历史。
const CARD_0_1_3: &[&str] = &[
    "新增独立图片对照窗",
    "浏览器插件升级",
    "剪藏标注系统优化",
    "Mac 版接入 iCloud 照片",
    "自定义快捷键与全局粘贴",
    "视频下载与播放优化",
    "外部图库加载性能优化",
    "修复大图模糊和快看抖动",
    "修复列表跳动和顶栏重叠",
    "修复插件截图偏移及误截",
];

/// 完整更新历史（GitHub Releases 页面）。
pub const RELEASES_URL: &str = "https://github.com/Lzjin426/fullfold/releases";
/// 内置版本亮点；发版前必须为 `Cargo.toml` 的当前版本补一条，`scripts/release_checklist.py` 与 `sh scripts/check.sh` 会自动核对。
pub const RELEASES: &[Release] = &[
    Release { version: "0.1.11", card: None, highlights: &[Highlight { title: "原图收集", detail: "Unsplash 与 Pinterest 页内收图，只收当前作品原图。", kind: Some(ChangeKind::New) }, Highlight { title: "X 长文与评论", detail: "长文完整保留正文配图，评论区回复可一键剪藏。", kind: Some(ChangeKind::New) }, Highlight { title: "X 引用与小红书头像", detail: "推文卡片引用头像与小红书画廊作者头像正确显示。", kind: Some(ChangeKind::Fixed) }, Highlight { title: "双向版本提醒", detail: "桌面端与浏览器插件互相提示更新，状态更清楚。", kind: Some(ChangeKind::New) }, Highlight { title: "图片预览工具栏", detail: "预览图片可切换缩放模式，工具栏操作更顺手。", kind: Some(ChangeKind::Improved) }, Highlight { title: "其他", detail: "离线补存只重试失败图片，修复 X 评论区按钮排版与窄栏显示。", kind: Some(ChangeKind::Fixed) },] },
    Release { version: "0.1.10", card: None, highlights: &[Highlight { title: "AI 对话剪藏", detail: "九个 AI 站点剪藏并保留图片，对话可续存，阅读器清晰呈现。", kind: Some(ChangeKind::New) }, Highlight { title: "外部仓库新入口", detail: "固定入口配品牌图标，Logseq 文件版与思源自动列库。", kind: Some(ChangeKind::New) }, Highlight { title: "剪藏独立阅读窗", detail: "剪藏可拖出独立窗，置顶、标注与主题同步，窄窗收纳。", kind: Some(ChangeKind::New) }, Highlight { title: "阅读与卡片优化", detail: "文章封面更清晰，多图长图可展开滚动阅读。", kind: Some(ChangeKind::Improved) }, Highlight { title: "导入导出更清晰", detail: "导入素材与导出整库拆为独立弹窗，入口更好找。", kind: Some(ChangeKind::Improved) }, Highlight { title: "其他", detail: "修复内嵌视频菜单遮挡、X 提取提示与更新检查等问题。", kind: Some(ChangeKind::Fixed) },] },
    Release { version: "0.1.9", card: None, highlights: &[Highlight { title: "全文双语翻译与划词轻译", detail: "阅读器并排对照全文翻译，选中词句即可轻译。", kind: Some(ChangeKind::New) }, Highlight { title: "页内一键剪藏", detail: "在 X、Unsplash 与小红书直接剪藏，更多站点提取更完整。", kind: Some(ChangeKind::New) }, Highlight { title: "批量导入与整库导出", detail: "文件夹导入保留多层目录，支持 Eagle 迁移与无锁定导出。", kind: Some(ChangeKind::New) }, Highlight { title: "快捷跳转与图标", detail: "按 ⌘J 用拼音直达文件夹和标签，可给文件夹与标签设图标。", kind: Some(ChangeKind::New) }, Highlight { title: "离线视频管理", detail: "可逐条查看与管理离线视频并释放空间，iCloud 日期筛选更顺手。", kind: Some(ChangeKind::New) }, Highlight { title: "其他", detail: "修复灯箱方向键切图、侧栏长图跳动与网页快照顶部留白等问题。", kind: Some(ChangeKind::Fixed) },] },
    Release {
        version: "0.1.8",
        card: None,
        highlights: &[
            Highlight { title: "新增「磁盘空间」与闪退上报", detail: "设置里看清占用并安全清理，异常闪退重开可一键反馈。", kind: Some(ChangeKind::New) },
            Highlight { title: "阅读器标注更顺手", detail: "划线纯下划线不遮字且可撤回，侧栏无框浮动不挤顶栏。", kind: Some(ChangeKind::Improved) },
            Highlight { title: "iCloud 详情更清晰", detail: "顶栏精简为6个入口，可拖出对照窗，「来自剪藏」前置。", kind: Some(ChangeKind::Improved) },
            Highlight { title: "解决切空间闪图与视频打断", detail: "剪藏切回图库不闪动，实况更清晰，视频菜单不再停播。", kind: Some(ChangeKind::Fixed) },
            Highlight { title: "修复 macOS 更新与输入异常", detail: "解决更新卡死，看快照后无法打字、候选框错位。", kind: Some(ChangeKind::Fixed) },
            Highlight { title: "其他", detail: "优化插件剪藏，修复快看按钮重叠等小问题。", kind: Some(ChangeKind::Fixed) },
        ],
    },
    Release {
        version: "0.1.7",
        card: None,
        highlights: &[
            Highlight { title: "实况照片原位播放", detail: "在 Mac iCloud 照片大图点 Live 原位播放。", kind: Some(ChangeKind::New) },
            Highlight { title: "视频放大标注", detail: "放大视频里可直接标注，编辑时自动暂停、完成后继续播放。", kind: Some(ChangeKind::New) },
            Highlight { title: "意见反馈更顺手", detail: "可拖拽或点选图片，自动附带版本与系统信息，并追踪官方回复。", kind: Some(ChangeKind::New) },
            Highlight { title: "剪贴板图片提示", detail: "复制图片后切回即询问加入收件箱，识别更准且失败可重试。", kind: Some(ChangeKind::Improved) },
            Highlight { title: "界面精简与红绿灯", detail: "阅读器与设置更精简，Mac 恢复液态玻璃红绿灯，菜单不再错位。", kind: Some(ChangeKind::Improved) },
            Highlight { title: "其他", detail: "修复旧图库升级与多处稳定性小问题。", kind: Some(ChangeKind::Fixed) },
        ],
    },
    Release {
        version: "0.1.6",
        card: None,
        highlights: &[
            Highlight {
                title: "iCloud 实况照片原位播放",
                detail: "Mac 版 iCloud 照片的大图预览点 Live 标识即可在原图位置播放实况，不再另起视频窗盖在静态图上；播完、停止、切图、关窗或切走都会立刻回到静态主图，失败可重试。",
                kind: Some(ChangeKind::New),
            },
            Highlight {
                title: "旧剪藏重新抓取",
                detail: "阅读器可重新抓取已保存的旧剪藏，先对照新旧正文再选择是否覆盖；保留原有标注与备注，覆盖前自动备份，避免误丢内容。",
                kind: Some(ChangeKind::New),
            },
            Highlight {
                title: "iCloud 导入保留动图与实况",
                detail: "从 iCloud 照片导入本地图库时，动图保留原动画，实况照片会一并拷贝伴随视频；系统相册始终只读不变。",
                kind: Some(ChangeKind::New),
            },
            Highlight {
                title: "社交图集随文轮播",
                detail: "X 与小红书多图恢复按原比例的完整轮播舞台，直接嵌在正文中随文章滚动，不再顶置或裁成方格；去掉多余提示字，引用与卡片图片不再误入，修复从图库跳回时的定位。",
                kind: Some(ChangeKind::Improved),
            },
            Highlight {
                title: "全软件动图有界播放",
                detail: "阅读器、详情、快看与灯箱中的动图按有界帧预算播放并缓存，网格与缩略图只显示静态首帧；旧阅读页面先显示静态首帧，不再空等或卡顿。",
                kind: Some(ChangeKind::Improved),
            },
            Highlight {
                title: "iCloud 照片浏览与顶栏整理",
                detail: "侧栏「iCloud 照片」可整块收起，切走再回到 iCloud 照片时不再白屏或重置当前画面；顶栏「全部照片 / 个人收藏」去掉数字，切换时不再跳动，修复按钮重叠与点不中。",
                kind: Some(ChangeKind::Improved),
            },
            Highlight {
                title: "X 新版页面剪藏",
                detail: "浏览器扩展升级到 0.2.11，适配 X 全站新版页面结构，包括无主帖标记、新语义区域、没有时间文本与 CSS 背景头像；清理快照噪声并隔离引用视频，同时保留旧版页面兼容。",
                kind: Some(ChangeKind::Fixed),
            },
            Highlight {
                title: "多站点剪藏实测修复",
                detail: "浏览器扩展逐站修复知乎、B 站图文、微博、少数派、CSDN、掘金与微信公众号在真实页面上的正文、图片或作者信息缺失；统一 12+ 站点的正文与作者头像提取。",
                kind: Some(ChangeKind::Fixed),
            },
            Highlight {
                title: "iCloud 照片权限复核与联网隔离",
                detail: "切到其他应用再回来时先静默复核权限与可见范围，核验完成前不再把旧画面当成可用；未通过核验不发起联网取图，撤权或范围变化会立即清空旧内容。",
                kind: Some(ChangeKind::Fixed),
            },
            Highlight {
                title: "阅读与导出细节修复",
                detail: "修复重抓导出弹窗底部空白，以及旧阅读页面里动图点开大图异常的问题；旧阅读叠层在动图首帧到位前先显示静态图。",
                kind: Some(ChangeKind::Fixed),
            },
        ],
    },
    Release {
        version: "0.1.5",
        card: None,
        highlights: &[
            Highlight { title: "三类网页模板视图", detail: "剪藏商品页、选型对比表或规格资料表后，阅读器会按原页结构显示商品信息、参数对比与多级表格；保留原页价格条件、单位、缺值与出处，旧剪藏仍按普通正文显示。", kind: Some(ChangeKind::New) },
            Highlight { title: "图片标注与视频笔记", detail: "在图片任意位置点选写标注，在视频进度条记下当前时间点的笔记；支持编辑、删除、撤销与草稿恢复，有未保存草稿或保存中时退出与切库会先保护内容。", kind: Some(ChangeKind::New) },
            Highlight { title: "图库星级评分", detail: "右侧信息栏可给图库图片打 1–5 星，再次点击同一星可清除；多选时可统一评分或显示「评分不一」，并可按星级筛选图库。", kind: Some(ChangeKind::New) },
            Highlight { title: "剪藏配图独立视图", detail: "侧栏新增「剪藏配图」，可按文章、作者、网站和时间浏览所有剪藏正文配图，批量加入图库并记录出处，不占用主图库，也能回到原文或补记出处。", kind: Some(ChangeKind::New) },
            Highlight { title: "外部图库接入 Eagle 与相册", detail: "外部仓库可接入本机 Eagle .library，只读浏览可见文件夹、原图与来源标签并选择导入；Mac 端 iCloud 照片新增按年/月/日/连续时间线与相簿浏览，可按日期范围、媒体类型、隐藏截屏与已导入筛选，支持多种排列、日期跳转与缩放。", kind: Some(ChangeKind::New) },
            Highlight { title: "全局搜索升级", detail: "支持最近搜索与最近打开、组合筛选（时间、色彩、尺寸方向、星级、来源等）、双栏预览、多选批量打标签、移动与导出以及返回原位；外部只读图片的操作会明确限制。", kind: Some(ChangeKind::Improved) },
            Highlight { title: "阅读与视频体验", detail: "随文边注与划词标注重新对齐原文，支持草稿复制与定位批注；X 短帖、连续帖、引用与小红书多图笔记按原序展示；视频下载共用状态行与任务卡显示进度、失败原因与完成动作。", kind: Some(ChangeKind::Improved) },
            Highlight { title: "首次使用、设置与界面", detail: "新增建库表单与切换资料库、使用指南与扩展安装配对教程；设置新增 Agent 授权与命令行检测、连接管理、真实磁盘占用与缓存清理；分栏分隔线可拖拽调宽并双击复位，界面支持动效开关、侧栏透明效果与阅读排版设置。", kind: Some(ChangeKind::Improved) },
            Highlight { title: "导出与整理", detail: "支持把剪藏导出为自选文件夹的 Markdown 与配图文件夹、在信息栏批量导出所选图片到本地目录；回收站提供独立信息栏，批量标签与移动支持失败重试和撤销，外部只读图片会明确跳过。", kind: Some(ChangeKind::Improved) },
            Highlight { title: "浏览器扩展 0.2.10", detail: "弹窗新增当前页面预览；批量存图会逐项报告失败并提供重试，主图不可用时按质量降级候选重试并如实提示降级或格式转换（含 AVIF / HEIC / HEIF 原图与独立预览）。", kind: Some(ChangeKind::Improved) },
            Highlight { title: "修复网页模板图片与选型解析", detail: "修复商品图编号被误当尺寸变体丢弃、响应式图片只取小图、带逗号图床地址被截断、装饰词误删商品图、宽表 colspan 错位，以及选型表首列表头为「产品」时被错误转置的问题。", kind: Some(ChangeKind::Fixed) },
            Highlight { title: "修复 X 剪藏与代码块", detail: "适配 X 的 role=article 推文结构，遇到页面短暂空白时自动重试；清理代码块里的复制按钮与语言栏时不再误删代码正文。", kind: Some(ChangeKind::Fixed) },
            Highlight { title: "修复搜索框裁切与外观刷新", detail: "全局搜索框在长关键词或窄宽度下不再裁掉文字；切换系统深浅色后界面会立即同步更新。", kind: Some(ChangeKind::Fixed) },
            Highlight { title: "修复标注草稿与导出提示", detail: "保存失败被暂存的视频标注草稿现在重新打开标注即可找回，不再卡住退出或切换资料库；批量导出到文件夹遇到缺图时仍保留失败篇数与原因提示。", kind: Some(ChangeKind::Fixed) },
            Highlight { title: "修复外部图库与存储统计", detail: "Eagle 图库在会话中给文件夹新设密码后，刷新目录与预览校验会立即隐藏受保护内容；设置里的磁盘占用会把 item.json 正确归入元数据而不是剪藏。", kind: Some(ChangeKind::Fixed) },
        ],
    },
    Release {
        version: "0.1.4",
        card: None,
        highlights: &[
            Highlight {
                title: "图库与外部图片统一搜索",
                detail: "可同时搜索 Fullfold、本机文件夹、Quiet 和 Obsidian 中的图片，并按来源筛选结果。",
                kind: None,
            },
            Highlight {
                title: "外部图片也能打标签",
                detail: "给本机文件夹、Quiet 和 Obsidian 里的图片添加 Fullfold 标签。标签保存在 Fullfold 库里，原文件保持原样。",
                kind: None,
            },
            Highlight {
                title: "剪藏配图可直接加入图库",
                detail: "在阅读器或网页快照里右键点击配图，或从大图工具栏选择「加入图库」。",
                kind: None,
            },
            Highlight {
                title: "Mac 相册支持自动补缩略图",
                detail: "关闭「相册省流量」后，停下滚动时自动加载屏幕内的 iCloud 缩略图。点云朵只加载当前一张。修复了长图重复显示和加载失败后反复重试的问题。",
                kind: None,
            },
            Highlight {
                title: "网页视频支持拖拽下载",
                detail: "使用浏览器扩展 0.2.9，把支持的网页视频拖进接收区并松手即可提交下载。遇到登录限制或链接失效时，可从提示返回原网页。",
                kind: None,
            },
        ],
    },
    Release {
        version: "0.1.3",
        card: Some(CARD_0_1_3),
        highlights: &[
            Highlight {
                title: "新增独立图片对照窗",
                detail: "从主图库、外部图库或图片详情拖出单张图片，松手打开置顶对照窗。也能从右键菜单或详情工具栏打开。在 Mac 上按住 ⌥ 再开始拖动，可把原文件复制到其他应用。",
                kind: None,
            },
            Highlight {
                title: "网页图片拖拽收藏",
                detail: "打开新版浏览器插件的拖图开关。把网页图片拖进右上角浅蓝描边的「存入 Fullfold」，看到实心蓝和「松开保存」后松手即可。",
                kind: None,
            },
            Highlight {
                title: "网页图片筛选与批量保存",
                detail: "打开插件的「挑选本页图片」，在高清图和全部图片之间切换，支持全选和反选。单次最多 50 张。",
                kind: None,
            },
            Highlight {
                title: "区域截图与剪贴板支持",
                detail: "自由框选区域后，可以复制到剪贴板或直接存入 Fullfold。菜单移除了整页长图和可视区域截图。",
                kind: None,
            },
            Highlight {
                title: "剪藏标注系统优化",
                detail: "支持高亮、横线、波浪线三种标注样式和八种颜色。边注与对应原文对齐，便于对照阅读。",
                kind: None,
            },
            Highlight {
                title: "Mac 版接入 iCloud 照片",
                detail: "Mac 上可以查看获准访问的照片和视频，切换「全部照片」与「个人收藏」。云端内容按需加载，浏览不会改动系统相册。",
                kind: None,
            },
            Highlight {
                title: "修复大图显示模糊",
                detail: "修复部分高分辨率图片打开后仍显示低清预览的问题，详情和快看会保留正在看的原图。",
                kind: None,
            },
            Highlight {
                title: "修复快看画面及背景抖动",
                detail: "减少静止画面反复解码和重绘，关闭或切图后释放上一张大图占用的内存。",
                kind: None,
            },
            Highlight {
                title: "修复剪藏列表跳动及异常边框",
                detail: "点击卡片周围空白时不再挤窄整列。键盘导航仍保留可见的焦点提示。",
                kind: None,
            },
            Highlight {
                title: "视频下载进度显示",
                detail: "封面下方显示下载进度，右下角的小圆点汇总下载状态。任务失败后可以重试。",
                kind: None,
            },
            Highlight {
                title: "快捷键自定义设置",
                detail: "快捷键按系统显示对应符号，点击就能录入新组合。遇到冲突会提示。",
                kind: None,
            },
            Highlight {
                title: "全局粘贴、搜索与窗口控制",
                detail: "开启全局快捷粘贴后，在其他应用复制的图片或链接可以直接存入 Fullfold。还可以为唤出搜索和显示或隐藏窗口设置快捷键，具体支持范围取决于系统。",
                kind: None,
            },
            Highlight {
                title: "Mac 跨窗口拖拽动效",
                detail: "图片越过窗口边缘时先跟着鼠标放大，松手后再展开。拖回窗口会缩回。普通拖出不会在桌面留下副本。",
                kind: None,
            },
            Highlight {
                title: "对照窗缩放与置顶控制",
                detail: "支持缩放、平移、适应窗口、按实际大小查看和取消置顶。重复打开同一张图时，回到已有窗口。",
                kind: None,
            },
            Highlight {
                title: "外部图库浏览位置恢复",
                detail: "Quiet、Obsidian 和本机文件夹会复用近期浏览结果和滚动位置。侧栏先显示上次的数量，再在后台更新。",
                kind: None,
            },
            Highlight {
                title: "外部图库加载性能优化",
                detail: "浏览 iCloud 照片时不再逐张查询原件名。其他外部图库再次扫描时，未变更的图片可以复用已读过的尺寸。",
                kind: None,
            },
            Highlight {
                title: "浏览器插件菜单调整",
                detail: "打开插件即可剪藏当前网页、区域截图或挑选本页图片。拖图开关也放在这里，文件夹、标签和站点规则收进右上角的设置。",
                kind: None,
            },
            Highlight {
                title: "修复截图偏移及跨标签页误截",
                detail: "按页面缩放比例裁切。中途切换标签页会丢弃这次截图。若页面滚动或缩放使原选区失效，会提示重新框选。",
                kind: None,
            },
            Highlight {
                title: "截图失败提示与重试",
                detail: "遇到授权不足、剪贴板写入失败或插件刚更新时，会提示下一步。选区仍然有效时，可直接重试。",
                kind: None,
            },
            Highlight {
                title: "保存结果与重复收藏提示",
                detail: "区分「已存入」「已在库中」和「结果未确认」。同一张图还在保存时，再拖一次会提醒正在处理。",
                kind: None,
            },
            Highlight {
                title: "离线任务重试优化",
                detail: "批量保存时，成功的图片不再重复发送。失败或尚未确认的图片保留在队列里，自动重试停止后仍可手动重试。",
                kind: None,
            },
            Highlight {
                title: "纯净阅读与网页快照标注同步",
                detail: "纯净阅读和网页快照可以查看同一条标注。切换模式或文章时先保存正在编辑的批注。",
                kind: None,
            },
            Highlight {
                title: "正文配图尺寸调整",
                detail: "拖动图片外侧的四角，在正文宽度的 25% 到 100% 之间调整。双击折角恢复默认宽度，导出到 Quiet 时保留居中和宽度设置。",
                kind: None,
            },
            Highlight {
                title: "网页快照外链跳转",
                detail: "点击外链用系统浏览器打开，页内链接仍在原文中跳转。找不到按钮目标时，可以返回原网页。",
                kind: None,
            },
            Highlight {
                title: "导出目录搜索与层级展示",
                detail: "目标目录改为可展开的树状列表，搜索会展开上级文件夹。Obsidian 仓库重名时才显示上级目录，方便区分。",
                kind: None,
            },
            Highlight {
                title: "视频原生播放控件",
                detail: "文章、放大查看和图库视频沿用原生播放控件。从放大画面回到文章时从原来的位置继续播放。",
                kind: None,
            },
            Highlight {
                title: "图库视频预览与播放",
                detail: "本机文件夹等外部图库支持显示视频封面和时长，可以在快看与详情中播放。",
                kind: None,
            },
            Highlight {
                title: "视频切换与播放状态管理",
                detail: "切换视频或关闭预览时停止上一个视频。窗口被遮挡时，推迟加载暂时看不到的视频。",
                kind: None,
            },
            Highlight {
                title: "下载任务退出提醒",
                detail: "确认退出后，等待下载任务停止并清理临时文件。",
                kind: None,
            },
            Highlight {
                title: "支持 F6 切换焦点区域",
                detail: "按 F6 或 Shift + F6 在不同区域间移动焦点，方向键继续操作列表。",
                kind: None,
            },
            Highlight {
                title: "支持 Tab 切换搜索范围",
                detail: "按 ⌘K 或 Ctrl+K 打开搜索，按 Tab 或 Shift + Tab 切换搜索范围，光标留在输入框。",
                kind: None,
            },
            Highlight {
                title: "侧栏文件夹切换优化",
                detail: "点击文件夹进入对应列表，顶栏显示文件夹名和数量。剪藏区的加号直接新建文件夹。",
                kind: None,
            },
            Highlight {
                title: "更新安装与重启确认",
                detail: "左下角的圆形标记提示更新进度。新版下载好后，等你确认再安装重启。「关于」页集中显示更新状态和版本历史。",
                kind: None,
            },
            Highlight {
                title: "修复跨窗口拖图截断及重影",
                detail: "Mac 上单图拖动改用同一张预览。修正快速拖回又拖出时，图片偏离鼠标的问题。",
                kind: None,
            },
            Highlight {
                title: "修复相册计数及权限显示异常",
                detail: "区分未授权、读取中和空相册。访问范围变小时，清理旧列表、计数和预览，重新核对后再显示。",
                kind: None,
            },
            Highlight {
                title: "修复图库切换后显示旧内容",
                detail: "快速切换来源时，丢弃上一个图库迟到的结果，避免覆盖当前画面。",
                kind: None,
            },
            Highlight {
                title: "修复长文滚动及标注异常",
                detail: "修正长文滚动时一处可能导致闪退的问题，以及同段多条标注显示不全、收起边注仍留刻度的问题。",
                kind: None,
            },
            Highlight {
                title: "修复搜索快捷键偶发失效",
                detail: "修复部分页面按搜索快捷键没有反应、切换范围时输入框失去焦点，以及阅读界面复制没有跟随改键的问题。",
                kind: None,
            },
            Highlight {
                title: "修复顶栏重叠及弹窗偏移",
                detail: "改善窄窗口下标题、数量与按钮挤在一起的情况，减少新建、重命名和导出弹窗因内容变化而跳位。",
                kind: None,
            },
            Highlight {
                title: "降低后台图片缓存占用",
                detail: "限制图片、视频封面和相册预览的缓存占用，应用退到后台后收缩缓存。",
                kind: None,
            },
            Highlight {
                title: "官网与在线试玩语言同步",
                detail: "官网与试玩界面同步切换语言，无需重新载入，保留选中项和阅读位置。",
                kind: None,
            },
            Highlight {
                title: "提升在线试玩图片清晰度",
                detail: "更换高清演示素材，修复部分静态 WebP 图片误判为动图、刷新后仍显示旧图片的问题。",
                kind: None,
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
                kind: None,
            },
            Highlight {
                title: "外部仓库只读看图",
                detail: "侧栏直接按色板浏览 Quiet、Obsidian 或本机文件夹里的图片，秒开不闪白，点所在文档直达原笔记。",
                kind: None,
            },
            Highlight {
                title: "一键导出到 Obsidian",
                detail: "全新统一导出弹窗，同时支持导出到 Quiet 与 Obsidian，并支持就地新建子文件夹。",
                kind: None,
            },
            Highlight {
                title: "全局搜索与设置页重做",
                detail: "全新极简全局搜索浮层，设置全页清爽重构、控件统一对齐，新增独立「快捷键」页并适配各平台键位。",
                kind: None,
            },
            Highlight {
                title: "浏览器插件焕新与自动配对",
                detail: "插件弹窗全新设计，打开自动匹配本机客户端，剪藏一步到位。",
                kind: None,
            },
            Highlight {
                title: "看图与触控板手感升级",
                detail: "重做空格快看和大图查看交互，缩放、拖拽与切图复位更跟手顺滑。",
                kind: None,
            },
            Highlight {
                title: "macOS 窗口与视频修复",
                detail: "修复切后台/最小化后出现透明空框、点程序坞唤不回、正文已下载视频点不动，以及悬停提示叠在一起的问题。",
                kind: None,
            },
            Highlight {
                title: "更新更稳与透明匿名统计",
                detail: "检查更新改经官网中转加速（失败自动兜底），新增可在设置里一键关闭的匿名使用统计。",
                kind: None,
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
                kind: None,
            },
            Highlight {
                title: "全界面去重变轻",
                detail: "设置页与阅读器排版浮层改为轻柔无槽文字轻选，右侧信息栏选标签/文件夹同色微沉底，浅深色更耐看。",
                kind: None,
            },
            Highlight {
                title: "顶栏气泡与设置越界修复",
                detail: "顶栏搜索悬停提示完整浮在筛选条件条之上，修复设置页更新开关越界与高级页长版本号压住按钮。",
                kind: None,
            },
            Highlight {
                title: "Windows 正式版无黑窗",
                detail: "修复 Windows 正式版双击启动时弹出控制台黑窗的回退，并加入防回退保护。",
                kind: None,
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
                kind: None,
            },
            Highlight {
                title: "X 与多平台剪藏加固",
                detail: "修复全站首图白边，X 短推文去重复大标题、长串不再混入评论，离线快照完整保留视频封面。",
                kind: None,
            },
            Highlight {
                title: "纯净阅读页内查找",
                detail: "顶栏新增查找入口，支持中文输入法与双色高亮跳转，长文定位更顺手。",
                kind: None,
            },
            Highlight {
                title: "触控板捏合缩放看图",
                detail: "空格快看、大图详情与外部仓库图库统一支持双指捏合缩放与拖拽平移，直接快速出原图。",
                kind: None,
            },
            Highlight {
                title: "更新断点续传与减负",
                detail: "自动更新支持断点续传；阅读顶栏与设置页精简瘦身，长库名不再挤压侧栏底部按钮。",
                kind: None,
            },
            Highlight {
                title: "Quiet 导出与外部仓库",
                detail: "支持一键将剪藏正文、配图与四色高亮导出到 Quiet，并在侧栏直接按色板浏览外部仓库图库。",
                kind: None,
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
                kind: None,
            },
            Highlight {
                title: "站点图标自动采集",
                detail: "剪藏时自动找到网站图标并随条目保存，图库卡片与检查器一眼认出出处。",
                kind: None,
            },
            Highlight {
                title: "更多图片格式",
                detail: "SVG、TIFF、BMP、ICO 入库自动转出 PNG，灯箱、剪贴板与导出都能正常使用。",
                kind: None,
            },
            Highlight {
                title: "图片还原更完整",
                detail: "懒加载、srcset 与 noscript 回退图都能正确取回，X 图片查看页不再缺图。",
                kind: None,
            },
            Highlight {
                title: "文章图片上限 500",
                detail: "单篇文章最多可存 500 张图，超限时明确提醒，长图集不再半途截断。",
                kind: None,
            },
            Highlight {
                title: "长文滚动更稳",
                detail: "正文图片先按真实尺寸占位，加载完成不再跳动打乱阅读位置。",
                kind: None,
            },
            Highlight {
                title: "界面细节打磨",
                detail: "图库空间更名「图像」，文件夹可自定义图标颜色，快捷键速查表按平台显示。",
                kind: None,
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
                kind: None,
            },
            Highlight {
                title: "更新失败有记录",
                detail: "安装失败与待手动安装状态落盘，不会对同一版本反复自动重试。",
                kind: None,
            },
            Highlight {
                title: "阅读目录刻度条",
                detail: "纯净阅读左缘以刻度条就地展开目录，滚动高亮跟随、窄窗自动收起，刻度间距不再溢出。",
                kind: None,
            },
            Highlight {
                title: "按钮与开关统一",
                detail: "按主界面标准收编按钮与开关，视觉与交互在全应用保持一致。",
                kind: None,
            },
            Highlight {
                title: "旧版插件有提醒",
                detail: "按浏览器识别并提醒升级扩展，启动轻提示、弹窗与设置列表三处可见。",
                kind: None,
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
                kind: None,
            },
            Highlight {
                title: "多平台剪藏",
                detail: "X、小红书、B 站与微信公众号深度适配，正文、原图与整页离线快照一次存全。",
                kind: None,
            },
            Highlight {
                title: "Quiet 四色高亮",
                detail: "划词按黄绿蓝粉四色原位写入 Quiet，文字批注自动落到对应段落。",
                kind: None,
            },
            Highlight {
                title: "侧栏更清爽",
                detail: "主导航精简为收件箱/全部/归档，回收站移到底部，新增未分类与未标签筛选。",
                kind: None,
            },
            Highlight {
                title: "开发版不串台",
                detail: "Fullfold Dev 独立配置、日志与端口且不自动更新；插件会标明连到正式版还是开发版。",
                kind: None,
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
                kind: None,
            },
            Highlight {
                title: "统一快捷键",
                detail: "支持归档、导出与快捷键速查卡，键帽随平台自动适配。",
                kind: None,
            },
            Highlight {
                title: "X 帖子与长文章",
                detail: "长串自动补齐、引用与卡片完整保留，原图直存更清晰。",
                kind: None,
            },
            Highlight {
                title: "Windows 一键安装",
                detail: "向导装完即用，更新检查自动认领安装包并核对文件完整。",
                kind: None,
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
#[path = "../tests/unit/whats_new_tests.rs"]
mod tests;
