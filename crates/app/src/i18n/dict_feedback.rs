//! 意见反馈、macOS 应用菜单与反馈状态文案词典（简体中文 → English）。

pub(super) const ENTRIES: &[(&str, &str)] = &[
    // macOS 顶部应用菜单（`{app}` 随正式版 / 开发版应用名替换）
    ("关于 {app}", "About {app}"),
    ("检查更新…", "Check for Updates…"),
    ("设置…", "Settings…"),
    ("隐藏 {app}", "Hide {app}"),
    ("隐藏其他", "Hide Others"),
    ("全部显示", "Show All"),
    ("退出 {app}", "Quit {app}"),
    // 设置页签与表单
    ("意见反馈", "Feedback"),
    ("请描述你遇到的问题或建议…", "Describe the issue or suggestion…"),
    ("反馈类型", "Feedback type"),
    ("问题反馈", "Bug report"),
    ("功能建议", "Feature request"),
    ("其他", "Other"),
    ("问题描述", "Description"),
    ("截图", "Screenshots"),
    (
        "可选，最多 {max} 张；单张不超过 5 MB",
        "Optional, up to {max}; max 5 MB each",
    ),
    ("读取中…", "Reading…"),
    ("拖拽截图到这里", "Drop screenshots here"),
    (
        "支持 PNG、JPEG、WebP、GIF；可从文件管理器或浏览器拖入",
        "Supports PNG, JPEG, WebP, or GIF; drag in from your file manager or browser",
    ),
    ("正在读取并校验图片…", "Reading and validating images…"),
    ("可移除一张后继续拖入", "Remove one to add another"),
    ("截图 {index}", "Screenshot {index}"),
    ("移除截图", "Remove"),
    ("附带诊断信息", "Attach diagnostics"),
    (
        "软件版本、系统版本与最近脱敏日志，用于更快定位问题；不含图库内容、剪藏正文或本地路径",
        "App version, OS version, and recent redacted logs to help diagnose the issue; no library content, clipped text, or local paths",
    ),
    (
        "仅上传你填写的内容、所选截图，以及勾选时附带的脱敏诊断信息；不会上传图库内容、剪藏正文或本地文件路径。",
        "Only what you type, selected screenshots, and redacted diagnostics when opted in are uploaded; library content, clipped text, and local paths are never uploaded.",
    ),
    ("提交中…", "Submitting…"),
    ("重新提交", "Submit again"),
    ("提交反馈", "Submit feedback"),
    ("反馈已提交", "Feedback submitted"),
    ("追踪编号：{tracking}", "Tracking ID: {tracking}"),
    (
        "可在下方「我的反馈」查看处理状态与官方回复；关闭重启后仍会保留。",
        "View status and official replies under My feedback below; it stays after closing or restarting.",
    ),
    ("继续反馈", "Send another"),
    // 我的反馈
    ("我的反馈", "My feedback"),
    (
        "仅保存在本机，免登录；状态与官方回复来自反馈仓库",
        "Stored only on this device, no sign-in; status and official replies come from the feedback repository",
    ),
    ("同步中…", "Syncing…"),
    ("还没有提交过反馈。", "No feedback submitted yet."),
    ("同步失败", "Sync failed"),
    ("正在同步状态…", "Syncing status…"),
    ("官方回复", "Official reply"),
    ("已收到", "Received"),
    ("排查中", "Investigating"),
    ("已修复", "Fixed"),
    ("暂不计划", "Not planned"),
    // 校验与错误提示
    ("请填写问题描述", "Please enter a description"),
    (
        "问题描述过长（最多 8000 字）",
        "Description is too long (up to 8,000 characters)",
    ),
    ("最多上传 3 张截图", "Up to 3 screenshots"),
    ("所选截图文件为空", "The selected screenshot is empty"),
    ("单张截图不能超过 5 MB", "Each screenshot must be 5 MB or smaller"),
    (
        "仅支持 PNG、JPEG、WebP 或 GIF 图片",
        "Only PNG, JPEG, WebP, or GIF images are supported",
    ),
    (
        "诊断日志过长，请稍后重试",
        "Diagnostics log is too long; try again later",
    ),
    (
        "反馈服务暂未配置，暂时无法提交或同步",
        "Feedback service is not configured yet; submit and sync are unavailable",
    ),
    (
        "网络连接失败，请检查网络后重试",
        "Network connection failed. Check your network and retry.",
    ),
    ("操作过于频繁，请稍后再试", "Too many requests. Try again later."),
    (
        "提交内容超出大小限制，请精简后重试",
        "Submission exceeds the size limit; shorten it and retry.",
    ),
    (
        "提交内容未通过校验，请检查后重试",
        "Submission failed validation; check it and retry.",
    ),
    (
        "未找到这条反馈，可能已被删除",
        "Feedback not found; it may have been deleted.",
    ),
    (
        "此记录来自旧版本，缺少追踪凭据，无法查询；请重新提交反馈",
        "This record is from an older version and lacks a tracking token, so it cannot be queried. Please submit a new report.",
    ),
    (
        "反馈服务暂时不可用，请稍后重试",
        "Feedback service is temporarily unavailable. Try again later.",
    ),
    ("无法读取所选图片", "Could not read the selected image"),
];
