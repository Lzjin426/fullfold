pub(super) const ENTRIES: &[(&str, &str)] = &[
    ("离线视频", "Offline videos"),
    ("管理视频…", "Manage videos…"),
    ("离线视频 · {count}", "Offline videos · {count}"),
    (
        "已选 {count} 个 · 可释放 {bytes}",
        "{count} selected · {bytes} releasable",
    ),
    ("本地占用 {bytes}", "{bytes} stored locally"),
    ("全部", "All"),
    ("可释放缓存", "Releasable cache"),
    ("受保护原片与实况", "Protected originals & Live"),
    ("体积最大", "Largest first"),
    ("全选可释放项", "Select all releasable"),
    ("释放已选", "Release selected"),
    ("查看全部", "View all"),
    ("受保护", "Protected"),
    (
        "仅删除本地离线视频文件，保留网页剪藏正文与原链接，随时可重新下载",
        "Only local offline video files are deleted. Article text and the original link stay intact and can be downloaded again anytime.",
    ),
    ("暂无本地离线视频", "No local offline videos"),
    ("可释放缓存已清空", "No releasable cache left"),
    ("暂无受保护视频", "No protected videos"),
    ("未命名视频", "Untitled video"),
    ("受保护 · 不可释放", "Protected · Cannot release"),
    ("本地导入唯一原片", "Local original import"),
    ("实况伴生视频", "Live photo companion"),
    ("共享引用文件", "Shared reference file"),
    ("来源不明视频", "Unknown-origin video"),
    ("释放缓存", "Release cache"),
    ("正在释放…", "Releasing…"),
    ("释放 {count} 个视频", "Release {count} videos"),
    (
        "释放已选 {count} 个视频（省出 {bytes}）",
        "Release {count} selected videos (free {bytes})",
    ),
    (
        "释放这 1 个视频的本地缓存？",
        "Release the local cache of this video?",
    ),
    (
        "释放「{title}」的本地缓存？",
        "Release local cache for \"{title}\"?",
    ),
    (
        "释放已选 {count} 个视频的本地缓存？",
        "Release local cache for {count} selected videos?",
    ),
    (
        "可省出 {bytes}。仅删除本地离线视频文件，保留封面、网页剪藏正文与原链接，随时可重新下载。",
        "Free up {bytes}. Only local offline video files are deleted; covers, article text and the original link are kept and can be downloaded again anytime.",
    ),
    (
        "已释放 {count} 个视频（省出 {bytes}）· 网页剪藏已保留",
        "Released {count} videos (freed {bytes}) · web clip preserved",
    ),
    (
        "已释放 {count} 个视频（省出 {bytes}），{rest} 个未能释放",
        "Released {count} videos (freed {bytes}); {rest} could not be released",
    ),
    ("释放失败：{err}", "Release failed: {err}"),
    (
        "文件可能正被占用或无法删除",
        "The file may be in use or cannot be deleted",
    ),
    ("没有可释放的离线视频", "No offline videos to release"),
    (
        "视频列表已变化，未释放任何视频",
        "The video list changed; nothing was released",
    ),
    (
        "视频列表已变化，请重新确认",
        "The video list changed. Please confirm again",
    ),
    (
        "部分离线视频未能释放",
        "Some offline videos could not be released",
    ),
    (
        "剪藏时自动离线下载",
        "Automatically download videos when clipping",
    ),
    (
        "默认关闭：剪藏视频只保存封面、标题、正文与原视频链接，需要时再手动离线下载",
        "Off by default: clipping saves only the poster, title, article text, and original video link; download offline when needed",
    ),
    ("离线下载", "Download offline"),
];
