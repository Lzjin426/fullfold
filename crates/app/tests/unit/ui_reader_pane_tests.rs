use super::*;

#[::core::prelude::v1::test]
fn note_draft_commits_on_enter_and_stashes_on_blur() {
    assert!(note_commits_on(&InputEvent::PressEnter { secondary: false, shift: false }));
    assert!(!note_commits_on(&InputEvent::PressEnter { secondary: false, shift: true }));
    assert!(!note_commits_on(&InputEvent::PressEnter { secondary: true, shift: false }));
    assert!(!note_commits_on(&InputEvent::Blur));
    assert!(!note_commits_on(&InputEvent::Change));
    assert!(!note_commits_on(&InputEvent::Focus));
    assert!(note_stashes_on(&InputEvent::Blur));
    assert!(!note_stashes_on(&InputEvent::Change));
    assert!(!note_stashes_on(&InputEvent::PressEnter { secondary: false, shift: false }));
}

#[::core::prelude::v1::test]
fn highlight_resync_waits_until_parsed_source_matches_markdown() {
    let md = "第一段\n\n第二段";
    // 挂载时解析尚未提交：渲染源为空，不能拿空源做区间映射。
    assert!(!highlight_resync_ready(true, "", md));
    // 解析提交后渲染源与正文一致：需要补同步一次。
    assert!(highlight_resync_ready(true, md, md));
    assert!(!highlight_resync_ready(false, md, md), "已同步过不重复触发");
    assert!(!highlight_resync_ready(true, "别的正文", md));
    assert!(!highlight_resync_ready(true, "", ""));
}

#[::core::prelude::v1::test]
fn reader_seg_uses_space_switch_tokens() {
    let light = crate::palette::Palette::light();
    let dark = crate::palette::Palette::dark();
    // 滑块与槽底和侧栏空间切换共用 seg_thumb / seg_trough token（瓷片 + 细描边 +
    // 凹槽），旧实现是 p.raised 实底 + pill_shadow，两者必须可区分。
    assert!((crate::palette::seg_thumb(&light).a - 0.92).abs() < 0.01, "浅色滑块应为 92% 瓷白");
    assert!((crate::palette::seg_thumb(&dark).a - 0.22).abs() < 0.01, "深色滑块为 22% 白");
    assert!((crate::palette::seg_thumb_border(&light).a - 0.08).abs() < 0.01);
    assert!((crate::palette::seg_thumb_border(&dark).a - 0.18).abs() < 0.01);
    assert_ne!(crate::palette::seg_thumb(&light), light.raised);
    assert_ne!(crate::palette::seg_thumb(&dark), dark.raised);
    // 槽底必须用凹槽 token，不能退回 subtle 平底。
    assert_ne!(crate::palette::seg_trough(&light), light.subtle);
    assert_ne!(crate::palette::seg_trough(&dark), dark.subtle);
    // 滑块圆角与槽底同心：外 10 − 内边距 2 − 1px 边框 = 7。
    assert_eq!(
        crate::palette::concentric_radius(10.0, 2.0 + crate::ui::metrics::SEG_TROUGH_BORDER),
        7.0
    );
    assert_eq!(crate::ui::metrics::SEG_TROUGH_BORDER, 1.0);
}

pub(super) fn bare_item(id: &str) -> Item {
    Item {
        id: id.to_string(),
        title: "测试条目".into(),
        note: String::new(),
        tags: Vec::new(),
        folders: Vec::new(),
        favorite: false,
        kind: ItemKind::Article,
        status: ItemStatus::Filed,
        added_at: 0,
        original_filename: "article.md".into(),
        ext: "md".into(),
        bytes: 0,
        width: 0,
        height: 0,
        sha256: String::new(),
        palette: Vec::new(),
        source_path: None,
        source_url: None,
        source_open_url: None,
        author: None,
        published_at: None,
        excerpt: None,
        reading_min: 0,
        duration_ms: 0,
        expected_bytes: None,
        platform: None,
        video_file: None,
        videos: Vec::new(),
        cover: None,
        inline_images: Vec::new(),
            image_widths: Default::default(),
        site_icon: None,
        author_avatar: None,
        render: None,
        read: false,
        read_progress: 0.0,
        highlights: Vec::new(),
        image_notes: Vec::new(),
        video_notes: Vec::new(),
        failed_images: Vec::new(),
        failed_images_dismissed: false,
        deleted_at: None,
        quiet_doc: None,
        rating: 0,
        sources: Vec::new(),
        template: None,
        is_live_photo: false,
        live_photo_video: None,
        chat: None,
    }
}

#[::core::prelude::v1::test]
fn reader_pane_has_no_switch_progress_bar() {
    // 事项 301：切换剪藏时直接去掉阅读栏顶栏下方 2px 蓝色进度线。
    // 单测环境没有 GPUI 渲染树探针，沿用仓内源码结构守卫：锁定该节点不再出现在
    // render_reader_pane，并保留 loading 字段的首屏/切换语义与其余蓝色元素。
    let pane = include_str!("../../src/ui/reader/pane.rs");
    let loading = include_str!("../../src/ui/reader/loading.rs");

    assert!(
        !pane.contains("if loading && item_opt.is_some()"),
        "loading=true 且已有上一篇 item 时不得再渲染切换进度线"
    );
    assert!(
        !pane.contains(".top(px(header_layout::READER_HEADER_H))"),
        "阅读栏不得在顶栏 52px 下沿挂任何绝对定位横条"
    );
    assert!(
        !pane.contains(".h(px(2.))"),
        "2px 进度线样式必须移除"
    );
    // 保留首屏无内容时的载入态与 loading 状态机，避免误删成「切文章不再加载」。
    assert!(pane.contains("if loading && item_opt.is_none()"));
    assert!(pane.contains("crate::i18n::t(\"正在载入内容…\")"));
    // 顶栏 52px 高度与底线保持不变，仅移除下方进度线。
    assert!(pane.contains(".h(px(header_layout::READER_HEADER_H))"));
    assert!(pane.contains(".border_b_1()"));
    assert!(loading.contains("clip.loading = true;"));
    assert!(loading.contains("clip.loading = false;"));
    assert!(
        loading.contains("if self.clip_reader.as_ref().is_some_and(|c| c.id == id)"),
        "点当前同一条仍必须提前返回，不重载"
    );

    // 非目标蓝色元素保持原样：卡片选中蓝边、视频下载进度线、导入进度线。
    let tiles = include_str!("../../src/ui/content/tiles.rs");
    assert!(tiles.contains(".border_2().border_color(p.accent)"));
    let rows = include_str!("../../src/ui/content/rows.rs");
    assert!(rows.contains(".w(relative(percent as f32 / 100.0))"));
    assert!(rows.contains(".bottom_0()\n                            .h(px(2.))"));
    let workspace = include_str!("../../src/ui/content/workspace.rs");
    assert!(workspace.contains(".h(px(2.5))"));
    assert!(workspace.contains("self.interaction.import.as_ref().map(|im|"));
}

#[::core::prelude::v1::test]
fn patch_target_is_the_rendered_item_during_transition() {
    // 切条目过渡期：clip.id 已排队指向新条目 B，屏幕上仍是旧条目 A。
    // 高亮/批注/标签等基于 item 数据的写回必须落在 A 上，不能拿 clip.id 错写 B。
    let mut clip = ClipReaderState::loading("cap_new".into());
    assert_eq!(clip.displayed_item_id(), None, "尚无展示内容时没有写回目标");
    clip.item = Some(bare_item("cap_old"));
    assert_ne!(clip.id, clip.item.as_ref().unwrap().id);
    assert_eq!(
        clip.displayed_item_id().map(String::as_str),
        Some("cap_old"),
        "过渡期写回目标必须取正在展示的 item.id"
    );
    // 新条目数据就绪、展示切换完成后两者自然一致。
    clip.id = "cap_old".into();
    assert_eq!(clip.displayed_item_id(), Some(&clip.id));
}

#[::core::prelude::v1::test]
fn reader_wait_frames_skips_plain_articles_and_waits_for_oversized_static_images() {
    let base = test_temp_dir("wait-frames");
    let dir = base.join("files");
    let cache = base.join("cache");
    std::fs::create_dir_all(&dir).expect("mkdir");
    write_test_jpeg(&dir.join("inline.jpg"), 1200, 800);
    write_test_jpeg(&dir.join("cover.jpg"), 2400, 1200);

    // 普通图文（无动图、无超大图）：直接首帧渲染，不进入等待门。
    let plain = "![a](inline.jpg)\n\n正文";
    let plan = crate::reader_frames::plan(plain, &dir, &cache);
    assert!(!reader_wait_frames(&plan));

    // 正文含 >2048px 的本地静态大图：必须先等后台缩放。
    let huge = "![cover](cover.jpg)";
    let plan = crate::reader_frames::plan(huge, &dir, &cache);
    assert!(reader_wait_frames(&plan));

    // 缓存就绪后不再等待，避免每次打开都闪一次载入白屏。
    let _ = crate::reader_frames::hydrate(huge, &dir, &cache);
    let plan = crate::reader_frames::plan(huge, &dir, &cache);
    assert!(!reader_wait_frames(&plan));
    let _ = std::fs::remove_dir_all(base);
}

#[::core::prelude::v1::test]
fn remote_images_are_recorded_as_failed_and_never_silently_dropped() {
    let mut failed = vec!["https://images.example.com/seen.jpg".to_string()];
    let markdown = concat!(
        "![a](https://images.example.com/a.jpg)\n",
        "![b](https://images.example.com/seen.jpg)\n",
        "![c](https://images.example.com/a.jpg)\n",
        "![local](files/inline/a.jpg)\n",
    );
    // 只补记新的远程地址；已由后台报告过的地址不重复计数。
    assert_eq!(record_remote_images(&mut failed, markdown), 1);
    assert_eq!(failed.len(), 2);
    assert!(failed.iter().any(|u| u == "https://images.example.com/a.jpg"));
    // 重复扫描（补丁回包后重算）保持稳定。
    assert_eq!(record_remote_images(&mut failed, markdown), 0);
    assert_eq!(failed.len(), 2);

    // 远程图片同时要有可见占位图，不能静默交给 GPUI 变空白。
    let base = test_temp_dir("remote-placeholder");
    let dir = base.join("files");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let map = crate::reader_frames::hydrate(markdown, &dir, &base.join("cache"));
    let placeholder = map
        .get("https://images.example.com/a.jpg")
        .expect("remote image must map to a placeholder");
    assert!(placeholder.is_file());
    let _ = std::fs::remove_dir_all(base);
}

#[::core::prelude::v1::test]
fn template_remote_failures_are_counted_once_without_duplicating_body_or_existing() {
    let mut failed = vec!["https://images.example.com/tpl-seen.jpg".to_string()];
    let template_urls = vec![
        "https://images.example.com/tpl-seen.jpg".to_string(),
        "https://images.example.com/tpl-new.jpg".to_string(),
        "https://images.example.com/tpl-new.jpg".to_string(),
        "files/template-local.jpg".to_string(),
    ];
    assert_eq!(record_remote_image_targets(&mut failed, &template_urls), 1);
    assert_eq!(
        failed,
        vec![
            "https://images.example.com/tpl-seen.jpg".to_string(),
            "https://images.example.com/tpl-new.jpg".to_string(),
        ]
    );
    // 模板远程图与正文引用同一地址时，后续正文扫描不得再次累加。
    let markdown = "![body](https://images.example.com/tpl-new.jpg)";
    assert_eq!(record_remote_images(&mut failed, markdown), 0);
    assert_eq!(failed.len(), 2);
}

fn test_temp_dir(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "fullfold-reader-{name}-{}-{}",
        std::process::id(),
        web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ))
}

fn write_test_jpeg(path: &std::path::Path, width: u32, height: u32) {
    let image = image::RgbImage::from_pixel(width, height, image::Rgb([120, 140, 160]));
    image.save(path).expect("write jpeg");
}

#[::core::prelude::v1::test]
fn x_sites_show_a_single_letter_source_label() {
    assert_eq!(clip_source_site(Some("https://x.com/alice/status/1")).as_deref(), Some("X"));
    assert_eq!(
        clip_source_site(Some("https://mobile.twitter.com/alice/status/1")).as_deref(),
        Some("X")
    );
    assert_eq!(
        clip_source_site(Some("https://example.com/post")).as_deref(),
        Some("example.com")
    );
    assert_eq!(clip_source_site(Some("https://pro.x.com/alice/status/1")).as_deref(), Some("X"));
    // 普通文章页不能被误判成 X
    assert_eq!(
        clip_source_site(Some("https://developer.x.com/docs/1")).as_deref(),
        Some("developer.x.com")
    );
    assert_eq!(
        clip_source_site(Some("https://WWW.X.COM/alice/status/1")).as_deref(),
        Some("X")
    );
    assert_eq!(clip_source_site(None), None);
}

#[::core::prelude::v1::test]
fn branded_sites_use_one_shared_source_label() {
    assert_eq!(
        clip_source_site(Some("https://unsplash.com/photos/a")).as_deref(),
        Some("Unsplash")
    );
    assert_eq!(
        clip_source_site(Some("https://images.unsplash.com/photo-1")).as_deref(),
        Some("Unsplash")
    );
    assert_eq!(
        clip_source_site(Some("https://www.xiaohongshu.com/explore/abc")).as_deref(),
        Some("小红书")
    );
    assert_eq!(
        clip_source_site(Some("https://xhslink.com/a1b2")).as_deref(),
        Some("小红书")
    );
    assert_eq!(
        clip_source_site(Some("https://www.bilibili.com/video/BV1xx")).as_deref(),
        Some("哔哩哔哩")
    );
    assert_eq!(
        clip_source_site(Some("https://b23.tv/abc")).as_deref(),
        Some("哔哩哔哩")
    );
    assert_eq!(
        clip_source_site(Some("https://m.bilibili.com/video/BV1xx")).as_deref(),
        Some("哔哩哔哩")
    );
    // 直播子域不在归档白名单内，保持原主机名
    assert_eq!(
        clip_source_site(Some("https://live.bilibili.com/1")).as_deref(),
        Some("live.bilibili.com")
    );
    // 微信公众号：只认内容域，后台/开放平台不套品牌名
    assert_eq!(
        clip_source_site(Some("https://mp.weixin.qq.com/s/AbCdEf123")).as_deref(),
        Some("微信公众号")
    );
    assert_eq!(
        clip_source_site(Some("https://mp.weixin.qq.com/s?__biz=MzA1&mid=1&idx=1&sn=x"))
            .as_deref(),
        Some("微信公众号")
    );
    assert_eq!(
        clip_source_site(Some("https://open.weixin.qq.com/connect/oauth2/authorize")).as_deref(),
        Some("open.weixin.qq.com")
    );
    assert_eq!(
        clip_source_site(Some("https://developers.weixin.qq.com/doc/")).as_deref(),
        Some("developers.weixin.qq.com")
    );
    // 仿冒子域不能命中
    assert_eq!(
        clip_source_site(Some("https://evil-mp.weixin.qq.com/s/abc")).as_deref(),
        Some("evil-mp.weixin.qq.com")
    );
}

#[::core::prelude::v1::test]
fn iso_timestamps_render_as_a_plain_date() {
    assert_eq!(
        clip_source_date(Some("2026-12-06T09:12:33.000Z")).as_deref(),
        Some("2026-12-06")
    );
    assert_eq!(clip_source_date(Some("2026-12-06 09:12")).as_deref(), Some("2026-12-06"));
    assert_eq!(clip_source_date(Some("2026-12-06")).as_deref(), Some("2026-12-06"));
    assert_eq!(clip_source_date(Some("12月6日")).as_deref(), Some("12月6日"));
    assert_eq!(clip_source_date(Some("   ")), None);
}

#[::core::prelude::v1::test]
fn reader_byline_date_and_duration_follow_sample_copy() {
    assert_eq!(
        format_published_date(Some("2026-12-15T08:00:00.000Z")).as_deref(),
        Some("2026 年 12 月 15 日")
    );
    assert_eq!(
        format_published_date(Some("2026-12-15")).as_deref(),
        Some("2026 年 12 月 15 日")
    );
    assert_eq!(format_published_date(Some("12月6日")).as_deref(), Some("12月6日"));
    assert_eq!(format_published_date(Some("   ")), None);
    assert_eq!(format_duration_cn(0), None);
    assert_eq!(format_duration_cn(84_000).as_deref(), Some("1 分 24 秒"));
    assert_eq!(format_duration_cn(120_000).as_deref(), Some("2 分钟"));
    assert_eq!(format_duration_cn(3_661_000).as_deref(), Some("1 小时 1 分 1 秒"));
    assert_eq!(format_duration_cn(45_000).as_deref(), Some("45 秒"));
}

#[::core::prelude::v1::test]
fn resolves_relative_and_absolute_links() {
    assert_eq!(
        resolve_link_url("https://example.com/a", None).as_deref(),
        Some("https://example.com/a")
    );
    assert_eq!(
        resolve_link_url("/docs/1", Some("https://x.com/user/status/123")).as_deref(),
        Some("https://x.com/docs/1")
    );
    assert_eq!(
        resolve_link_url("sub.html", Some("https://example.com/blog/post")).as_deref(),
        Some("https://example.com/blog/sub.html")
    );
    assert_eq!(resolve_link_url("#section", Some("https://example.com")), None);
}

#[::core::prelude::v1::test]
fn recovers_highlight_range_even_when_offsets_drift() {
    let md = "第一段文字。\n\n鼠标斜着移向子菜单时可以多等一下。\n";
    let exact_start = md.find("鼠标斜着").unwrap();
    let quote = "鼠标斜着移向子菜单时可以多等一下".to_string();
    let exact = Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
        id: "h1".into(),
        start: exact_start,
        end: exact_start + quote.len(),
        quote: quote.clone(),
        color: "yellow".into(),
        note: String::new(),
        created_at: 0,
    };
    assert_eq!(
        resolve_highlight_source_range(md, &exact),
        Some(exact_start..exact_start + quote.len())
    );
    let drifted = Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
        start: 0,
        end: 3,
        ..exact
    };
    assert_eq!(
        resolve_highlight_source_range(md, &drifted),
        Some(exact_start..exact_start + quote.len())
    );
}

#[::core::prelude::v1::test]
fn highlight_with_inline_markdown_keeps_source_range_and_uses_context() {
    let md = "开头 **重点词** 结尾。重复句。另一个重复句。";
    let start = md.find("**重点词**").unwrap();
    let end = start + "**重点词**".len();
    let bold = Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(),
        id: "h-bold".into(),
        start,
        end,
        quote: "重点词".into(),
        color: "purple".into(),
        note: String::new(),
        created_at: 0,
    };
    assert_eq!(resolve_highlight_source_range(md, &bold), Some(start..end));
    // 重复短句时按 prefix/suffix 语境区分，而不是永远命中第一次。
    let second = md.rfind("重复句").unwrap();
    let with_ctx = Highlight {
        id: "h-ctx".into(),
        style: Default::default(),
        start: 0,
        end: 3,
        quote: "重复句".into(),
        prefix: "另一个".into(),
        suffix: "。".into(),
        color: "blue".into(),
        note: String::new(),
        created_at: 0,
    };
    assert_eq!(
        resolve_highlight_source_range(md, &with_ctx),
        Some(second..second + "重复句".len())
    );
}

fn hl(id: &str) -> Highlight {

    Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
        id: id.into(),
        start: 0,
        end: 1,
        quote: "测".into(),
        color: "yellow".into(),
        note: String::new(),
        created_at: 0,
    }
}

#[::core::prelude::v1::test]
fn reader_tool_slots_skip_absent_typography_buttons() {
    // 原文 / 分享导出 / 复制都已并入「更多」，右侧只保留
    // 查找 / 排版 / 批注 / 归档 / 更多 / 信息面板（视图切换是带文字的分段控件，不算图标槽位）。
    assert_eq!(
        visible_reader_tools(false, true, false),
        vec!["rp:archive", "rp:more", "rp:inspector"]
    );
    let full = visible_reader_tools(true, true, true);
    assert_eq!(full.len(), 7);
    assert_eq!(full[0], "rp:find");
    assert_eq!(full[1], "rp:typo");
    assert_eq!(full[2], "rp:translate");
    assert_eq!(full[3], "rp:annotations");
    assert_eq!(full[4], "rp:archive");
    assert_eq!(full[5], "rp:more");
    assert_eq!(full[6], "rp:inspector");
    // 没有标注时不渲染划词标注图标，其余图标相对顺序不变。
    let no_annotations = visible_reader_tools(true, true, false);
    assert!(!no_annotations.contains(&"rp:annotations"));
    assert_eq!(no_annotations.len(), full.len() - 1);
    // 网页快照：查找入口隐藏，划词标注入口恒保留。
    let snapshot = visible_reader_tools(true, false, true);
    assert!(!snapshot.contains(&"rp:find"));
    assert!(snapshot.contains(&"rp:annotations"));
    assert_eq!(snapshot.len(), full.len() - 1);
}

#[::core::prelude::v1::test]
fn animated_reader_image_never_uses_original() {
    let tmp = tempfile::tempdir().unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = tmp.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    // 真实文件头嗅探：静态 WebP（VP8）/ 静态 AVIF（avif 品牌）必须放行原图。
    let static_webp = write(
        "static.webp",
        b"RIFF\x10\x00\x00\x00WEBPVP8 \x04\x00\x00\x00demo",
    );
    let static_avif = write(
        "static.avif",
        b"\x00\x00\x00\x18ftypavif\x00\x00\x00\x00mif1miaf",
    );
    // 真动图：VP8X 动画位 + GIF 扩展名，以及无法判定的未知容器。
    let animated_webp = write(
        "loop.webp",
        b"RIFF\x14\x00\x00\x00WEBPVP8X\x0a\x00\x00\x00\x02\x00\x00\x00\x00\x00\x00",
    );
    let animated_gif = write("loop.gif", b"GIF89a-demo");
    let unknown_webp = write("broken.webp", b"RIFF\x10\x00\x00\x00WEBP");
    let jpg = write("photo.jpg", b"not-a-real-jpeg");
    let thumb = Some(std::path::PathBuf::from("loop-thumb.jpg"));
    let thumb_512 = Some(std::path::PathBuf::from("loop-thumb-512.jpg"));

    assert_eq!(
        preferred_reader_image(Some(static_webp.clone()), thumb.clone(), None),
        Some(static_webp),
        "静态 webp 原图必须优先"
    );
    assert_eq!(
        preferred_reader_image(Some(static_avif.clone()), thumb.clone(), None),
        Some(static_avif),
        "静态 avif 原图必须优先"
    );
    assert_eq!(
        preferred_reader_image(Some(animated_webp), thumb.clone(), None),
        thumb,
        "真动图 webp 必须回退静态首帧缩略图"
    );
    assert_eq!(
        preferred_reader_image(Some(animated_gif), thumb.clone(), None),
        thumb
    );
    assert_eq!(
        preferred_reader_image(Some(unknown_webp), None, thumb_512.clone()),
        thumb_512,
        "无法判定动静时保守回退缩略图"
    );
    assert_eq!(
        preferred_reader_image(Some(jpg.clone()), thumb.clone(), None),
        Some(jpg),
        "普通静态图保持原图优先"
    );
    assert_eq!(
        preferred_reader_image(None, None, thumb.clone()),
        thumb,
        "缺原图时退回 512 缩略图"
    );
    assert_eq!(
        preferred_reader_image(None, thumb.clone(), thumb_512),
        thumb,
        "1024 缩略图优先于 512"
    );
}

#[::core::prelude::v1::test]
fn highlight_history_undoes_and_redoes_add_note_delete() {
    let mut history = HighlightHistory::default();
    let empty: Vec<Highlight> = Vec::new();

    // 添加
    history.record(&empty);
    let mut one = vec![hl("a")];
    assert_eq!(history.undo(&one), Some(empty.clone()));
    one = history.redo(&empty).expect("redo add");
    assert_eq!(one.len(), 1);

    // 修改批注
    history.record(&one);
    let mut noted = one.clone();
    noted[0].note = "批注".into();
    assert_eq!(history.undo(&noted), Some(one.clone()));
    let restored = history.redo(&one).expect("redo note");
    assert_eq!(restored[0].note, "批注");

    // 删除
    history.record(&noted);
    let deleted: Vec<Highlight> = Vec::new();
    assert_eq!(history.undo(&deleted), Some(noted.clone()));
    assert_eq!(history.redo(&noted), Some(deleted));
}

#[::core::prelude::v1::test]
fn highlight_history_new_edit_clears_redo_and_caps_depth() {
    let mut history = HighlightHistory::default();
    let empty: Vec<Highlight> = Vec::new();
    history.record(&empty);
    let _ = history.undo(&vec![hl("a")]);
    assert!(history.can_redo());
    history.record(&empty);
    assert!(!history.can_redo());

    for i in 0..(HL_HISTORY_CAP + 10) {
        history.record(&vec![hl(&format!("h{i}"))]);
    }
    assert!(history.undo.len() <= HL_HISTORY_CAP);
}

#[::core::prelude::v1::test]
fn highlight_alpha_is_visible_in_light_and_dark() {
    let light = highlight_hsla("yellow", false);
    let dark = highlight_hsla("blue", true);
    assert!(light.a >= 0.25);
    assert!(dark.a >= 0.20);
    assert_eq!(highlight_dot_hsla("purple"), super::annotations::palette::dot("purple"));
}

#[::core::prelude::v1::test]
fn toc_extracts_h1_h2_h3_with_block_indices_and_plain_titles() {
    let md = "# 第一章\n\n正文。\n\n## 1.1 小节\n\n更多正文。\n\n### 1.1.1 三级小节\n\n```\n# 代码里的井号\n```\n\n## 第二章 `代码` 与 [链接](https://example.com)\n";
    let toc = extract_toc(md);
    assert_eq!(toc.len(), 4, "一至三级标题全部收录");
    assert_eq!(toc[0].level, 1);
    assert_eq!(toc[0].title, "第一章");
    assert_eq!(toc[0].block_ix, 0);
    assert_eq!(toc[1].level, 2);
    assert_eq!(toc[1].title, "1.1 小节");
    // 块下标 = 顶层节点序号：标题、段落、标题、段落、标题(三级)、代码块、标题(二级)
    assert_eq!(toc[1].block_ix, 2);
    assert_eq!(toc[2].level, 3);
    assert_eq!(toc[2].title, "1.1.1 三级小节");
    assert_eq!(toc[2].block_ix, 4);
    assert_eq!(toc[3].title, "第二章 代码 与 链接");
    assert_eq!(toc[3].block_ix, 6);
    assert_eq!(toc[3].level, 2);
}

#[::core::prelude::v1::test]
fn toc_tick_layout_never_exceeds_the_rail_budget() {
    // 少量标题：按 10px 上限排布。
    let (slot, rail) = super::toc::toc_tick_layout(10, 460.0);
    assert_eq!(slot, 10.0);
    assert!((rail - 100.0).abs() < 0.01);
    // 中等数量：压缩到刚好铺满预算。
    let (slot, rail) = super::toc::toc_tick_layout(100, 460.0);
    assert!((slot - 4.6).abs() < 0.01, "{slot}");
    assert!((rail - 460.0).abs() < 0.01, "{rail}");
    // 超多标题：间距继续收缩，绝不再因 4px 下限溢出阅读区。
    for count in [1, 50, 115, 116, 200, 500, 2000] {
        let (_, rail) = super::toc::toc_tick_layout(count, 460.0);
        assert!(rail <= 460.0 + 0.01, "count={count} rail={rail}");
    }
    // 空目录按 1 条计算，不除零（实际渲染在空目录时直接不展示刻度条）。
    let (slot, rail) = super::toc::toc_tick_layout(0, 300.0);
    assert_eq!(slot, 10.0);
    assert!((rail - 10.0).abs() < 0.01);
}

#[::core::prelude::v1::test]
fn toc_rail_hit_height_keeps_sparse_headings_comfortable_and_ticks_inside_gutter() {
    let (slot, visual) = super::toc::toc_tick_layout(2, 460.0);
    assert_eq!(slot, 10.0);
    assert!((visual - 20.0).abs() < 0.01);
    assert_eq!(
        super::toc::toc_rail_hit_height(2, 460.0),
        super::toc::TOC_RAIL_MIN_HIT_H,
        "两个标题也必须有足够高的悬停热区，不再只剩 28×20 透明区"
    );
    assert!(super::toc::TOC_RAIL_MIN_HIT_H >= 44.0);
    assert_eq!(
        super::toc::toc_rail_hit_height(1, 460.0),
        super::toc::TOC_RAIL_MIN_HIT_H
    );
    for count in [100, 2000] {
        let (_, rail) = super::toc::toc_tick_layout(count, 460.0);
        let hit = super::toc::toc_rail_hit_height(count, 460.0);
        assert!(hit >= rail && hit <= 460.0 + 0.01, "count={count} hit={hit}");
    }
    let max_tick = [1u8, 2, 3]
        .into_iter()
        .map(super::toc::toc_tick_width)
        .fold(0.0_f32, f32::max);
    assert!(
        10.0 + max_tick <= 28.0 + 0.01,
        "左缘刻度视觉宽度不得压进常规 28px（进而紧凑 32px）正文侧距"
    );
}

#[::core::prelude::v1::test]
fn toc_hover_expands_smoothly_cancels_delayed_close_and_honors_reduce_motion() {
    let t0 = web_time::Instant::now();
    let mut clip = ClipReaderState::loading("cap_toc_anim".into());
    assert!(!clip.toc_open());
    clip.toc_scroll_anchor = Some(5);
    clip.toc_enter(false, t0);
    assert!(clip.toc_open() && clip.toc_hovered);
    assert_eq!(clip.toc_scroll_anchor, None, "每次展开重新定位当前章节");
    assert!(clip.toc_progress(false, t0) < 0.05, "展开从 0 平滑起跑");
    let done = t0 + std::time::Duration::from_millis(220);
    assert!(clip.toc_progress(false, done) > 0.99);

    let gen_old = clip
        .toc_begin_leave(false, done)
        .expect("离开先登记延迟收起");
    assert!(clip.toc_close_pending && clip.toc_open(), "延迟期内卡片保持展开");
    clip.toc_enter(false, done);
    assert!(
        !clip.toc_finish_leave(gen_old, false, done),
        "重新进入必须取消旧代的延迟收起"
    );
    assert!(clip.toc_open());
    let gen_new = clip.toc_begin_leave(false, done).unwrap();
    assert!(clip.toc_finish_leave(gen_new, false, done));
    assert!(!clip.toc_open() && !clip.toc_close_pending);
    let later = done + std::time::Duration::from_millis(220);
    assert!(clip.toc_progress(false, later) < 0.01);

    // 减弱动态：进入/关闭直接落位，不播放补间。
    let mut reduced = ClipReaderState::loading("cap_toc_rm".into());
    reduced.toc_enter(true, t0);
    assert_eq!(reduced.toc_progress(true, t0), 1.0);
    reduced.toc_dismiss(true, t0);
    assert_eq!(reduced.toc_progress(true, t0), 0.0);
    assert!(!reduced.toc_open());

    // 切文章/切呈现复位后，迟到计时器不得把新页面目录留在半开态。
    let mut reset = ClipReaderState::loading("cap_toc_reset".into());
    reset.toc_enter(false, t0);
    let stale = reset.toc_begin_leave(false, t0).unwrap();
    reset.toc_reset();
    assert!(!reset.toc_open() && reset.toc_progress(false, t0) == 0.0);
    assert!(!reset.toc_finish_leave(stale, false, t0));

    // Esc 撤下后同一代计时器也不能重新收起干扰输入。
    let mut dismissed = ClipReaderState::loading("cap_toc_esc".into());
    dismissed.toc_enter(false, t0);
    let pending = dismissed.toc_begin_leave(false, t0).unwrap();
    dismissed.toc_dismiss(false, t0);
    assert!(!dismissed.toc_finish_leave(pending, false, t0));
    assert!(!dismissed.toc_open());
}

#[::core::prelude::v1::test]
fn toc_hover_stays_hovered_through_rapid_reentry_and_closes_only_after_final_leave() {
    let t0 = web_time::Instant::now();
    let mut clip = ClipReaderState::loading("cap_toc_rapid".into());
    clip.toc_enter(false, t0);
    let t1 = t0 + std::time::Duration::from_millis(220);
    assert!(clip.toc_progress(false, t1) > 0.99);

    // 指针停在刻度/卡片上（布局展开、occlude 生效后重复 hover=true）不能产生 leave。
    for _ in 0..8 {
        clip.toc_enter(false, t1);
        assert!(clip.toc_open() && clip.toc_hovered && !clip.toc_close_pending);
        assert!(clip.toc_progress(false, t1) > 0.99);
    }

    // 快速反复进出：每次离开都换一代计时，旧代到点不得收起，最后一代离开才真正收起。
    let mut last_gen = 0;
    for _ in 0..6 {
        let gen_cur = clip.toc_begin_leave(false, t1).expect("离开登记延迟收起");
        assert!(clip.toc_close_pending && clip.toc_open());
        clip.toc_enter(false, t1);
        assert!(!clip.toc_finish_leave(gen_cur, false, t1), "重新进入取消旧代");
        last_gen = gen_cur;
    }
    let final_gen = clip.toc_begin_leave(false, t1).unwrap();
    assert!(final_gen != last_gen);
    assert!(clip.toc_finish_leave(final_gen, false, t1));
    assert!(!clip.toc_open() && !clip.toc_close_pending);
}

#[::core::prelude::v1::test]
fn toc_f_anchor_matches_selected_final_positions_for_three_windows() {
    // 真实 Windows 隔离窗（scale=1.0）的 body/头部布局高度：常规窗 body=750、
    // 长标题头 213 / 短标题头 141；短窗 body=570、长标题头 249。
    // 状态探针坐标为窗口逻辑坐标（含阅读顶栏 52px），取整后即 156/306/456 等目标。
    let header = super::header_layout::READER_HEADER_H;
    for (name, count, body_h, head_h, visual_h, anchor, top, center, bottom) in [
        ("常规长标题", 41usize, 750.0_f32, 213.0_f32, 300.0_f32, 104.125_f32, 156.0_f32, 306.0_f32, 456.0_f32),
        ("常规短标题", 4, 750.0, 141.0, 40.0, 121.0, 173.0, 193.0, 213.0),
        ("短窗长标题", 41, 570.0, 249.0, 246.0, 80.375, 132.0, 255.0, 378.0),
    ] {
        let anchor_value = super::toc::toc_rail_anchor_top(body_h, head_h);
        assert!((anchor_value - anchor).abs() < 0.01, "{name} anchor={anchor_value}");
        let rail = super::toc::toc_rail_layout(count, body_h, head_h);
        assert!((rail.visual_h - visual_h).abs() < 0.01, "{name} visual_h={}", rail.visual_h);
        assert!((rail.top - anchor).abs() < 0.01, "{name} top={}", rail.top);
        let window_top = rail.top + header;
        let window_center = window_top + rail.visual_h * 0.5;
        let window_bottom = window_top + rail.visual_h;
        assert!((window_top - top).abs() <= 0.5, "{name} window top={window_top}");
        assert!((window_center - center).abs() <= 0.5, "{name} window center={window_center}");
        assert!((window_bottom - bottom).abs() <= 0.5, "{name} window bottom={window_bottom}");
        assert!(window_top > 64.0, "{name} 仍应明显高于工具栏下 64px 参考");
    }
}

#[::core::prelude::v1::test]
fn toc_f_short_title_keeps_breath_anchor_before_two_steps() {
    let body_h = 750.0_f32;
    let head_h = 141.0_f32;
    let margin = super::toc::TOC_VIEW_MARGIN;
    let breath = crate::ui::metrics::SPACE_24;
    let usable_h = body_h - margin * 2.0;
    let b_top = margin + usable_h * 0.25;
    let d_raw = b_top - (b_top - margin) * 0.25;
    let step = ((b_top - margin) / 8.0).floor();
    let d_top = d_raw.max(head_h + breath);
    let expected_top = d_top - step * 2.0;
    assert!((step - 22.0).abs() < 0.01, "常规窗步长应为 floor(181.5/8)=22，实际 {step}");
    assert!(d_top > d_raw, "短标题 D 基准必须被头部 24px 呼吸间距托住");
    assert!((expected_top - 121.0).abs() < 0.01, "expected={expected_top}");
    let rail = super::toc::toc_rail_layout(4, body_h, head_h);
    assert!((rail.top - 121.0).abs() < 0.01);
    assert_eq!(rail.slot, super::toc::TOC_TICK_MAX_SLOT);
    assert!((rail.visual_h - 40.0).abs() < 0.01);
    assert_eq!(rail.hit_h, super::toc::TOC_RAIL_MIN_HIT_H);
    let header = super::header_layout::READER_HEADER_H;
    assert!(((rail.top + header) - 173.0).abs() < 0.01);
    assert!(((rail.top + rail.visual_h * 0.5 + header) - 193.0).abs() < 0.01);
    assert!(((rail.top + rail.visual_h + header) - 213.0).abs() < 0.01);
}

#[::core::prelude::v1::test]
fn toc_f_short_window_long_title_uses_min_spacing_and_scaled_step() {
    let body_h = 570.0_f32;
    let head_h = 249.0_f32;
    let margin = super::toc::TOC_VIEW_MARGIN;
    let b_top = margin + (body_h - margin * 2.0) * 0.25;
    let step = ((b_top - margin) / 8.0).floor();
    assert!((step - 17.0).abs() < 0.01, "短窗步长应为 floor(136.5/8)=17，实际 {step}");
    let d_top = b_top - (b_top - margin) * 0.25;
    let expected_top = d_top - step * 2.0;
    assert!((expected_top - 80.375).abs() < 0.01, "expected={expected_top}");
    let rail = super::toc::toc_rail_layout(41, body_h, head_h);
    assert_eq!(rail.slot, super::toc::TOC_TICK_MIN_SLOT);
    assert!((rail.visual_h - 246.0).abs() < 0.01);
    assert!((rail.top - 80.375).abs() < 0.01);
    assert!(rail.top + rail.visual_h <= body_h - margin + 0.01);
    let header = super::header_layout::READER_HEADER_H;
    assert!(((rail.top + header) - 132.0).abs() <= 0.5);
    assert!(((rail.top + rail.visual_h * 0.5 + header) - 255.0).abs() <= 0.5);
    assert!(((rail.top + rail.visual_h + header) - 378.0).abs() <= 0.5);
}

#[::core::prelude::v1::test]
fn toc_f_anchor_clamps_inside_visible_reading_area_on_tight_windows() {
    let margin_token = super::toc::TOC_VIEW_MARGIN;
    for body_h in [0.0_f32, 10.0, 40.0, 120.0, 200.0, 320.0, 570.0, 750.0] {
        let margin = margin_token.min(body_h * 0.5);
        for head_h in [0.0_f32, 20.0, 100.0, 200.0, 400.0, 2000.0] {
            for count in [0usize, 1, 4, 41, 200, 2000] {
                let rail = super::toc::toc_rail_layout(count, body_h, head_h);
                assert!(rail.top.is_finite() && rail.visual_h.is_finite() && rail.hit_h.is_finite());
                assert!(rail.top >= margin - 0.01, "body={body_h} head={head_h} count={count} top={}", rail.top);
                assert!(
                    rail.top + rail.visual_h <= body_h - margin + 0.01,
                    "body={body_h} head={head_h} count={count} top={} visual={}",
                    rail.top,
                    rail.visual_h
                );
                let expected_visual = rail.slot * count.max(1) as f32;
                assert!((rail.visual_h - expected_visual).abs() < 0.01);
                assert!(rail.hit_h >= 0.0 && rail.hit_h <= body_h + 0.01, "hit_h={}", rail.hit_h);
            }
        }
    }
}

#[::core::prelude::v1::test]
fn toc_f_anchor_handles_no_head_empty_toc_zero_height_and_panel_open() {
    // 无头部时不触发短标题呼吸钳制；长标题常规窗 B 在头部上方同样不触发钳制。
    let no_head = super::toc::toc_rail_layout(4, 750.0, 0.0);
    let long_head = super::toc::toc_rail_layout(41, 750.0, 213.0);
    assert!((no_head.top - long_head.top).abs() < 0.01, "锚点只由阅读区高度（及头部钳制条件）决定");
    assert!(((no_head.top + super::header_layout::READER_HEADER_H) - 156.125).abs() < 0.01);

    // 空目录按 1 条计算，不除零、不产生 NaN。
    let empty = super::toc::toc_rail_layout(0, 750.0, 0.0);
    let one = super::toc::toc_rail_layout(1, 750.0, 0.0);
    assert_eq!(empty, one);
    assert!((empty.visual_h - 10.0).abs() < 0.01);
    assert_eq!(empty.hit_h, super::toc::TOC_RAIL_MIN_HIT_H);

    // 视觉高度为 0 / 退化高度：仍返回有限且落在边界内的几何。
    let zero = super::toc::toc_rail_layout(41, 0.0, 0.0);
    assert_eq!(zero.visual_h, 0.0);
    assert_eq!(zero.top, 0.0);
    assert_eq!(zero.hit_h, 0.0);
    let negative = super::toc::toc_rail_layout(4, -50.0, -10.0);
    assert_eq!(negative.visual_h, 0.0);
    assert_eq!(negative.top, 0.0);
    assert_eq!(negative.hit_h, 0.0);

    // 展开面板/面板内滚动不改变刻度锚点，锚点纯几何计算。
    let collapsed = super::toc::toc_layout(41, 750.0, 213.0, 240.0, false);
    let expanded = super::toc::toc_layout(41, 750.0, 213.0, 240.0, true);
    assert_eq!(collapsed.rail, expanded.rail);
    assert_eq!(super::toc::toc_rail_layout(41, 750.0, 213.0), collapsed.rail);
}

#[::core::prelude::v1::test]
fn toc_expanded_panel_stays_inside_reader_area_and_zone_covers_rail_and_card() {
    for compact in [true, false] {
        let card_w = if compact { 168.0 } else { 240.0 };
        for (body_h, head_h, count) in [
            (750.0, 190.0, 17usize),
            (560.0, 300.0, 34),
            (560.0, 300.0, 60),
            (420.0, 0.0, 40),
        ] {
            let collapsed = super::toc::toc_layout(count, body_h, head_h, card_w, false);
            let expanded = super::toc::toc_layout(count, body_h, head_h, card_w, true);
            // 收起与展开的刻度条绝对位置一致，不随展开跳动。
            assert!((collapsed.rail.top - expanded.rail.top).abs() < 0.01);
            // 卡片完整落在可见阅读区上下留白内。
            assert!(expanded.card_top >= super::toc::TOC_VIEW_MARGIN - 0.01);
            assert!(
                expanded.card_top + expanded.card_h <= body_h - super::toc::TOC_VIEW_MARGIN + 0.01,
                "compact={compact} body={body_h} head={head_h} count={count} card={}..{}",
                expanded.card_top,
                expanded.card_top + expanded.card_h
            );
            // zone 是刻度与卡片的并集：指针从刻度移入卡片不会落到区外。
            let union_top = expanded.rail.top.min(expanded.card_top);
            let union_bottom = (expanded.rail.top + expanded.rail.hit_h)
                .max(expanded.card_top + expanded.card_h);
            assert!((expanded.root_top - union_top).abs() < 0.01);
            assert!((expanded.root_top + expanded.zone_h - union_bottom).abs() < 0.01);
            assert!(expanded.zone_w >= super::toc::TOC_RAIL_W);
            assert!(expanded.zone_h >= expanded.rail.hit_h);
        }
    }
}

#[::core::prelude::v1::test]
fn reader_column_pads_keep_text_centered_and_symmetric() {
    // 标题区与正文共用这对内边距（同一 reader_column_pads 调用）；
    // 两侧必须等宽，换行宽度仍等于原先居中 max_w 列减两侧侧距。
    for (pane, max_w, side_pad) in [
        (1400.0, 740.0, 28.0),
        (900.0, 620.0, 28.0),
        (1200.0, 880.0, 28.0),
        (781.0, 740.0, 28.0),
        // 窄窗（compact）只留刻度条所需的对称侧距，不再为目录预留 220px 左槽。
        (760.0, 740.0, 32.0),
        (600.0, 740.0, 32.0),
    ] {
        let (l, r) = reader_column_pads(pane, max_w, side_pad);
        assert!(
            (l - r).abs() < 0.01,
            "pane={pane} max_w={max_w} side_pad={side_pad} l={l} r={r}"
        );
        let gutter = ((pane - max_w) * 0.5).max(0.0);
        assert!((l - (gutter + side_pad)).abs() < 0.01);
        assert!((r - (gutter + side_pad)).abs() < 0.01);
        let text_w = pane - l - r;
        assert!(
            (text_w - ((max_w.min(pane)) - side_pad * 2.0)).abs() < 0.01,
            "pane={pane} max_w={max_w} side_pad={side_pad} text_w={text_w}"
        );
    }
    // 窄窗正文列居中：左右内边距完全相等，正文不再整体右移。
    let (l, r) = reader_column_pads(600.0, 740.0, 32.0);
    assert_eq!((l, r), (32.0, 32.0));
    // 面板恰好等于正文列宽：不产生负槽位。
    let (l, r) = reader_column_pads(740.0, 740.0, 28.0);
    assert_eq!((l, r), (28.0, 28.0));
}

#[::core::prelude::v1::test]
fn reader_side_pad_is_compact_32_and_regular_28_symmetric() {
    // 窄窗只留刻度条所需的对称侧距 32；常规档 28。
    assert_eq!(reader_side_pad(700.0), COMPACT_SIDE_PAD);
    assert_eq!(reader_side_pad(779.0), COMPACT_SIDE_PAD);
    assert_eq!(reader_side_pad(780.0), REGULAR_SIDE_PAD);
    assert_eq!(reader_side_pad(900.0), REGULAR_SIDE_PAD);
    // 两侧内边距完全相等，正文始终对称居中（窄窗不再整体右移）。
    for pane in [500.0, 600.0, 760.0, 900.0, 1400.0] {
        let (l, r) = reader_column_pads(pane, 740.0, reader_side_pad(pane));
        assert_eq!(l, r, "pane={pane}");
    }
    let (l, r) = reader_column_pads(500.0, 740.0, reader_side_pad(500.0));
    assert_eq!((l, r), (32.0, 32.0));
}

#[::core::prelude::v1::test]
fn quiet_margin_keeps_body_column_width_and_never_opens_side_column() {
    use super::annotations::layout::{
        margin_notes_fit, reader_column_pads_with_margin, MARGIN_NOTE_W,
    };
    // 随文边注不新开右栏：宽窗打开边注后正文版宽不变，仅把右侧留白换成边注区。
    for (pane, max_w) in [(1400.0_f32, 740.0_f32), (1800.0, 740.0), (1200.0, 880.0)] {
        let side = reader_side_pad(pane);
        assert!(margin_notes_fit(pane, max_w, side), "pane={pane}");
        let (l0, r0) = reader_column_pads(pane, max_w, side);
        let (l1, r1) = reader_column_pads_with_margin(pane, max_w, side, true);
        let w0 = pane - l0 - r0;
        let w1 = pane - l1 - r1;
        assert!((w0 - w1).abs() < 0.01, "pane={pane} 正文宽度被挤压 {w0}->{w1}");
        let card_left = pane - 16.0 - MARGIN_NOTE_W;
        let body_right = pane - r1;
        assert!(body_right <= card_left, "正文右缘 {body_right} 压到边注 {card_left}");
    }
    // 放不下边注的窄窗不移动正文、更不退化成独立右栏。
    let (l0, r0) = reader_column_pads(800.0, 740.0, 28.0);
    let (l1, r1) = reader_column_pads_with_margin(800.0, 740.0, 28.0, true);
    assert_eq!((l0, r0), (l1, r1));
    assert!(!margin_notes_fit(800.0, 740.0, 28.0));
}

#[::core::prelude::v1::test]
fn quiet_margin_narrow_pane_folds_to_drawer_or_marks() {
    use super::annotations::layout::{
        annotation_drawer_needed, annotation_fold_marks_visible, margin_notes_fit,
    };
    // 宽窗放得下边注：不需要右侧抽屉。
    assert!(!annotation_drawer_needed(
        true,
        true,
        false,
        margin_notes_fit(1800.0, 740.0, 28.0)
    ));
    // 窄窗放不下：打开时右侧抽屉承接；关闭时出现行侧折叠标记。
    let fits = margin_notes_fit(900.0, 740.0, 28.0);
    assert!(!fits);
    assert!(annotation_drawer_needed(true, true, false, fits));
    assert!(annotation_fold_marks_visible(false, fits, true));
    assert!(!annotation_fold_marks_visible(true, fits, true), "展开抽屉后不再叠行侧标记");
    assert!(!annotation_fold_marks_visible(false, true, true), "放得下时无行侧标记");
    // 快照视图不用 GPUI 抽屉（由快照页内随文边注层 / 窄窗浮层承接）。
    assert!(!annotation_drawer_needed(true, true, true, true));
    assert!(!annotation_drawer_needed(false, true, true, true));
    assert!(!annotation_drawer_needed(true, false, true, false));
}

#[::core::prelude::v1::test]
fn toc_entries_match_all_body_headings_in_document_order() {
    let md = "# 一\n\n正文\n\n## 二\n\n正文\n\n### 三\n\n正文\n\n#### 四级不收录\n\n正文\n\n## 四\n";
    let toc = extract_toc(md);
    let heading_lines: Vec<&str> = md
        .lines()
        .map(str::trim)
        .filter(|line| {
            let hashes = line.chars().take_while(|c| *c == '#').count();
            (1..=3).contains(&hashes) && line[hashes..].starts_with(' ')
        })
        .collect();
    assert_eq!(
        toc.len(),
        heading_lines.len(),
        "目录条目数必须等于正文一至三级标题数"
    );
    let toc_titles: Vec<&str> = toc.iter().map(|e| e.title.as_str()).collect();
    let body_titles: Vec<&str> = heading_lines
        .iter()
        .map(|line| line.trim_start_matches('#').trim())
        .collect();
    assert_eq!(toc_titles, body_titles, "标题文字必须逐字取自正文");
    assert_eq!(
        toc.iter().map(|e| e.level).collect::<Vec<_>>(),
        vec![1, 2, 3, 2]
    );
}

#[::core::prelude::v1::test]
fn toc_empty_or_headingless_markdown_yields_nothing() {
    assert!(extract_toc("").is_empty());
    assert!(extract_toc("只有正文，没有标题。\n\n#### 四级不收录\n").is_empty());
    assert_eq!(extract_toc("### 三级标题会被收录\n").len(), 1);
    // 代码块里的 # 不会被当成标题。
    assert!(extract_toc("```\n# not a heading\n```\n").is_empty());
}

#[::core::prelude::v1::test]
fn toc_scroll_boundary_picks_last_heading_at_or_before_top() {
    let toc = extract_toc("# A\n\n正文\n\n## B\n\n正文\n\n## C\n\n正文\n");
    assert_eq!(toc.len(), 3);
    // 与滚动回调相同的规则：块下标 <= 视口首块的最后一个标题。
    let current = |first_block: usize| {
        toc.iter()
            .rposition(|entry| entry.block_ix <= first_block)
    };
    assert_eq!(current(0), Some(0));
    assert_eq!(current(toc[1].block_ix), Some(1));
    assert_eq!(current(toc[2].block_ix + 1), Some(2));
}

// ---------- 阅读批：字体预设 / 首行缩进 / 图片居中 / 归档确认 ----------

#[::core::prelude::v1::test]
fn font_preset_resolves_installed_family_and_falls_back_silently() {
    let available: Vec<String> = ["Segoe UI", "SimSun", "KaiTi", "YouYuan"]
        .into_iter()
        .map(str::to_string)
        .collect();
    // 平台候选按优先级命中已安装字族；大小写不同也算命中，返回真实族名。
    assert_eq!(
        resolve_reader_font("serif", &available).as_deref(),
        Some("SimSun")
    );
    assert_eq!(
        resolve_reader_font("kai", &available).as_deref(),
        Some("KaiTi")
    );
    assert_eq!(
        resolve_reader_font("round", &available).as_deref(),
        Some("YouYuan")
    );
    // 系统黑体走应用默认字体，不强行指定字族。
    assert_eq!(resolve_reader_font("system", &available), None);
    // 当前平台没有任何候选字族时静默回退默认（None），选中态由设置保留。
    let none: Vec<String> = Vec::new();
    assert_eq!(resolve_reader_font("serif", &none), None);
    assert_eq!(resolve_reader_font("kai", &none), None);
    // Windows 中文系统 DirectWrite 返回本地化族名：宋体/楷体/幼圆也要命中。
    let localized: Vec<String> = ["Microsoft YaHei UI", "宋体", "楷体", "幼圆"]
        .into_iter()
        .map(str::to_string)
        .collect();
    assert_eq!(
        resolve_reader_font("serif", &localized).as_deref(),
        Some("宋体")
    );
    assert_eq!(
        resolve_reader_font("kai", &localized).as_deref(),
        Some("楷体")
    );
    assert_eq!(
        resolve_reader_font("round", &localized).as_deref(),
        Some("幼圆")
    );
}

#[::core::prelude::v1::test]
fn indent_prefixes_body_paragraphs_only() {
    let md = "# 标题\n\n第一段\n\n- 列表项\n\n![图](files/a.jpg)\n\n第二段\n";
    let (display, map) = IndentMap::build_display(md, true);
    assert!(!map.is_empty());
    assert!(display.starts_with("# 标题"), "标题不能插缩进：{display}");
    assert!(
        display.contains("\n\n　　第一段\n"),
        "正文段落段首要缩进两字：{display}"
    );
    assert!(
        display.contains("\n\n- 列表项"),
        "列表项不能插缩进：{display}"
    );
    assert!(
        display.contains("![图](files/a.jpg)"),
        "纯图片段落由居中块接管，不能插缩进：{display}"
    );
    assert!(
        display.contains("\n\n　　第二段"),
        "图片之后的正文段落照常缩进：{display}"
    );
}

#[::core::prelude::v1::test]
fn indent_map_round_trips_offsets_and_clamps_prefix_selection() {
    let md = "第一段\n\n第二段\n";
    let (display, map) = IndentMap::build_display(md, true);
    assert!(display.starts_with("　　第一段"));
    let src = md.find("第二段").unwrap();
    let disp = display.find("第二段").unwrap();
    // 正文偏移 ↔ 展示偏移来回映射不漂移。
    assert_eq!(
        map.to_display(src..src + "第二段".len()),
        disp..disp + "第二段".len()
    );
    assert_eq!(
        map.to_source(disp..disp + "第二段".len()),
        src..src + "第二段".len()
    );
    // 拖选起点落在缩进空格内部时夹回段首，不把空白写进区间。
    assert_eq!(map.to_source(2..disp + "第二段".len()).start, 0);
    // 关闭缩进：原样返回，映射表为空（旧行为）。
    let (plain, identity) = IndentMap::build_display(md, false);
    assert_eq!(plain, md);
    assert!(identity.is_empty());
    assert_eq!(identity.to_source(3..7), 3..7);
    assert_eq!(identity.to_display(3..7), 3..7);
}

#[::core::prelude::v1::test]
fn image_only_paragraphs_are_claimed_for_centering() {
    use gpui_kit::component::text::markdown_ast::Node;
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let doc = markdown::to_mdast(
        "![a](files/a.jpg \"图注\")\n\n段落文字 ![b](files/b.jpg)\n\n[![c](files/c.png)](https://example.com/c)",
        &options,
    )
    .expect("parse markdown");
    let Node::Root(root) = &doc else {
        panic!("expected root");
    };
    let sizes: HashMap<String, (f32, f32)> =
        HashMap::from([("files/a.jpg".to_string(), (700.0, 350.0))]);
    // 纯图片段落（带 markdown 标题=图注）被接管，版位来自尺寸记录。
    let first = centered_image_data(&sizes, &root.children[0]).expect("纯图片段落应居中");
    assert_eq!(first.dest, "files/a.jpg");
    assert_eq!((first.width, first.height), (Some(700.0), Some(350.0)));
    assert_eq!(first.title.as_deref(), Some("图注"));
    // 图文混排段落保持 TextView 原生内联排版，不被接管。
    assert!(centered_image_data(&sizes, &root.children[1]).is_none());
    // 链接包裹的纯图片段落也居中，链接保留用于点击。
    let linked = centered_image_data(&sizes, &root.children[2]).expect("链接图片段落应居中");
    assert_eq!(linked.dest, "files/c.png");
    assert_eq!(linked.link.as_deref(), Some("https://example.com/c"));
}

#[::core::prelude::v1::test]
fn image_caption_falls_back_to_alt_and_carriers_stay_inline() {
    use gpui_kit::component::text::markdown_ast::Node;
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let doc = markdown::to_mdast(
        "![截图说明](files/alt.jpg)\n\n![x](files/t.jpg \"真图注\")",
        &options,
    )
    .expect("parse markdown");
    let Node::Root(root) = &doc else {
        panic!("expected root");
    };
    let sizes = HashMap::new();
    // title 缺失时图注回退 alt；title 存在时 title 优先。
    let alt_only = centered_image_data(&sizes, &root.children[0]).expect("纯图片段落应接管");
    assert_eq!(alt_only.title.as_deref(), Some("截图说明"));
    let titled = centered_image_data(&sizes, &root.children[1]).expect("纯图片段落应接管");
    assert_eq!(titled.title.as_deref(), Some("真图注"));
    // sup/sub/kbd/small 的载体图片不是正文图片，居中块必须让给行内插件。
    let carrier_md = format!("![{}sup:32](#)", '\u{E000}');
    let carrier_doc = markdown::to_mdast(&carrier_md, &options).expect("parse");
    let Node::Root(carrier_root) = &carrier_doc else {
        panic!("expected root");
    };
    assert!(
        centered_image_data(&sizes, &carrier_root.children[0]).is_none(),
        "载体图片不能被居中块接管"
    );
}

#[::core::prelude::v1::test]
fn meta_carrier_keeps_body_captions_and_suppresses_compact_linked_badges() {
    use gpui_kit::component::text::markdown_ast::Node;
    let carrier = |payload: &str| {
        let hex: String = payload.bytes().map(|b| format!("{b:02x}")).collect();
        format!("\u{E001}{hex}")
    };
    let markdown = format!(
        "![{badge}](files/inline/badge.png)\n\n![{body}](files/inline/body.png)\n\n![{small}](files/inline/small.png)",
        badge = carrier(r#"{"alt":"Docs","w":80,"h":28,"l":1}"#),
        body = carrier(r#"{"alt":"架构示意图","w":700,"h":394,"l":1}"#),
        small = carrier(r#"{"alt":"细节示意","w":120,"h":80}"#),
    );
    let doc = markdown::to_mdast(&markdown, &markdown::ParseOptions::gfm()).expect("parse");
    let Node::Root(root) = &doc else {
        panic!("expected root");
    };
    let sizes: HashMap<String, (f32, f32)> = HashMap::from([
        ("files/inline/badge.png".to_string(), (80.0, 28.0)),
        ("files/inline/body.png".to_string(), (700.0, 394.0)),
        ("files/inline/small.png".to_string(), (120.0, 80.0)),
    ]);
    let badge = centered_image_data(&sizes, &root.children[0]).expect("badge centered");
    assert_eq!(badge.alt, "Docs");
    assert_eq!(badge.title, None, "紧凑外链徽章不应出现 alt 图注");
    let body = centered_image_data(&sizes, &root.children[1]).expect("body centered");
    assert_eq!(body.alt, "架构示意图");
    assert_eq!(body.title.as_deref(), Some("架构示意图"), "正文带外链大图保留原图注");
    let small = centered_image_data(&sizes, &root.children[2]).expect("small centered");
    assert_eq!(small.title.as_deref(), Some("细节示意"), "未包链接的小图保留原图注");
}

#[::core::prelude::v1::test]
fn inline_tag_rewrites_compose_with_indent_offsets() {
    let md = "第一段 m<sup>2</sup> 结束\n\n第二段\n";
    let (display, map) = IndentMap::build_display(md, true);
    assert!(display.contains("](#)"), "标签应改写为载体：{display}");
    assert!(!display.contains("<sup>"), "{display}");
    assert!(display.starts_with("　　第一段 m"), "{display}");
    // 改写 + 缩进之后，正文偏移 ↔ 展示偏移仍然对得上。
    let src = md.find("第二段").unwrap();
    let disp = display.find("第二段").unwrap();
    assert_eq!(map.to_display(src..src + 9), disp..disp + 9);
    assert_eq!(map.to_source(disp..disp + 9), src..src + 9);
    // 覆盖 <sup>…</sup> 的高亮整段映射到载体图片。
    let sup_start = md.find("<sup>").unwrap();
    let sup_end = md.find("</sup>").unwrap() + "</sup>".len();
    let mapped = map.to_display(sup_start..sup_end);
    let carrier_start = display.find("![").unwrap();
    let carrier_end = carrier_start + display[carrier_start..].find("](#)").unwrap() + 4;
    assert_eq!(mapped, carrier_start..carrier_end);
    assert_eq!(map.to_source(mapped), sup_start..sup_end);
}

#[::core::prelude::v1::test]
fn copy_strips_rendered_indent_but_keeps_user_spaces() {
    // 复制时行首成对全角空格被还原；段落中间与单个全角空格原样保留。
    assert_eq!(
        strip_render_indent("　　第一段\n\n　　第二段中间　空格"),
        "第一段\n\n第二段中间　空格"
    );
    assert_eq!(strip_render_indent("没有缩进的段落"), "没有缩进的段落");
    // 单个行首全角空格不属于缩进前缀，不动它。
    assert_eq!(strip_render_indent("　单空格"), "　单空格");
}

#[::core::prelude::v1::test]
fn reader_state_defaults_keep_indent_off_and_archive_unconfirmed() {
    let state = ClipReaderState::loading("cap_defaults".to_string());
    assert!(!state.archive_confirm_open, "归档确认气泡默认关闭");
    assert!(state.indent_map.is_empty(), "首行缩进默认关闭（空映射表）");
    assert_eq!(state.display_markdown, None);
    assert_eq!(state.pending_find, None);
}

#[::core::prelude::v1::test]
fn find_text_range_prefers_whole_query_then_tokens() {
    // 整串出现时用整串。
    assert_eq!(
        find_text_range("前文 设计系统 后文", "设计系统"),
        Some("前文 ".len().."前文 ".len() + "设计系统".len())
    );
    // 整串不在时退回逐词；ASCII 大小写不敏感。
    let hay = "Sunset over the sea";
    let range = find_text_range(hay, "missing sunset").unwrap();
    assert_eq!(&hay[range], "Sunset");
    // 中文多词、跨空格输入。
    let hay = "海边 日落 与潮汐";
    let range = find_text_range(hay, "不存在 潮汐").unwrap();
    assert_eq!(&hay[range], "潮汐");
    // 找不到或空查询。
    assert_eq!(find_text_range("正文", "ไม่มี"), None);
    assert_eq!(find_text_range("正文", "   "), None);
}

#[::core::prelude::v1::test]
fn reader_header_plan_fits_min_pane_widths_for_all_locales_and_toggles() {
    use super::header_layout::{
        plan_reader_header, AnnotationToggleMode, ReaderHeaderInput, ViewToggleMode,
    };
    let zh_tools_full = ["rp:find", "rp:typo", "rp:translate", "rp:annotations", "rp:archive", "rp:more", "rp:inspector"];
    let zh_tools_none = ["rp:find", "rp:typo", "rp:translate", "rp:archive", "rp:more", "rp:inspector"];
    let snapshot_tools = ["rp:typo", "rp:translate", "rp:annotations", "rp:archive", "rp:more", "rp:inspector"];
    let labels = [
        ("标注 (12)", "纯净阅读", "网页快照"),
        ("Highlights (12)", "Clean", "Snapshot"),
        ("Highlights (128)", "Clean", "Web Snapshot"),
    ];
    // 真实几何：信息栏展开 300（面板贴右缘，无窗口控制区避让）；信息栏收起 360+
    // （Windows 贴右缘需避让 124）；另有宽窗中英文与 mac 专注交通灯避让。
    let geometries = [
        (300.0_f32, 0.0_f32, true),  // mac 专注最小宽
        (360.0, 124.0, false),       // win 信息栏收起最小宽
        (360.0, 0.0, true),          // mac 专注 360
        (520.0, 124.0, false),
        (900.0, 124.0, false),
        (1600.0, 0.0, false),
    ];
    for (label, clean, snapshot) in labels {
        for tools in [&zh_tools_full[..], &zh_tools_none[..], &snapshot_tools[..]] {
            for show_view_toggle in [false, true] {
                for has_update_badge in [false, true] {
                    for (pane_w, controls_avoid, focus_mac) in geometries {
                        let plan = plan_reader_header(&ReaderHeaderInput {
                            pane_w,
                            focus_mac,
                            controls_avoid,
                            tools,
                            annotations_label: label,
                            translate_label: None,
                            clean_label: clean,
                            snapshot_label: snapshot,
                            show_view_toggle,
                            has_update_badge,
                        });
                        assert!(
                            plan.total_w <= pane_w + 0.01,
                            "顶栏溢出 pane={pane_w} avoid={controls_avoid} mac={focus_mac}                              toggle={show_view_toggle} badge={has_update_badge}                              label={label} tools={tools:?}: total={} plan={plan:?}",
                            plan.total_w
                        );
                        assert!(plan.btn_w >= 22.0 && plan.gap >= 2.0 && plan.pad_l >= 6.0);
                        if plan.annotation_mode == AnnotationToggleMode::Text {
                            assert!(plan.annotation_w > plan.btn_w);
                        }
                        if show_view_toggle && plan.view_toggle == ViewToggleMode::Hidden {
                            // 只有在连最窄图标档都放不下时才允许隐藏分段控件。
                            assert!(pane_w <= 360.0 || controls_avoid > 0.0);
                        }
                    }
                }
            }
        }
    }
    // 宽窗宽裕档：中文/英文都保留完整文字胶囊与分段文字，且圆徽不被牺牲。
    let wide_zh = plan_reader_header(&ReaderHeaderInput {
        pane_w: 900.0,
        focus_mac: false,
        controls_avoid: 0.0,
        tools: &zh_tools_full,
        annotations_label: "标注 (12)",
        clean_label: "纯净阅读",
        snapshot_label: "网页快照",
        translate_label: None,
        show_view_toggle: true,
        has_update_badge: true,
    });
    assert_eq!(wide_zh.annotation_mode, AnnotationToggleMode::Text);
    assert_eq!(wide_zh.view_toggle, ViewToggleMode::Full);
    assert!(wide_zh.show_update_badge);
    let wide_en = plan_reader_header(&ReaderHeaderInput {
        pane_w: 900.0,
        focus_mac: false,
        controls_avoid: 0.0,
        tools: &zh_tools_full,
        annotations_label: "Highlights (12)",
        clean_label: "Clean",
        snapshot_label: "Snapshot",
        translate_label: None,
        show_view_toggle: true,
        has_update_badge: true,
    });
    assert_eq!(wide_en.annotation_mode, AnnotationToggleMode::Text);
    assert!(wide_en.total_w <= 900.0);
}

#[::core::prelude::v1::test]
fn head_block_include_and_deck_index_are_single_source_of_truth() {
    use super::head_block::{deck_block_index, include_reader_head};
    let mut item = bare_item("head-deck");
    assert!(include_reader_head(&item), "纯文章在 TextView 首块插头部");
    item.kind = ItemKind::Image;
    assert!(!include_reader_head(&item), "非文章/视频不插头部占位块");
    assert_eq!(deck_block_index(true), 1, "有头部块时图集是块 1");
    assert_eq!(deck_block_index(false), 0, "无头部块时图集就是块 0");
}

#[::core::prelude::v1::test]
fn annotation_click_keeps_body_in_place_and_delete_restores_exact_legacy_mark() {
    use super::annotations::layout::reader_column_pads_with_margin;
    for (width, open) in [(283., false), (1100., true), (1800., false)] {
        let mut clip = ClipReaderState::loading("article".into());
        let mut item = bare_item("article");
        let mut mark = hl("a");
        mark.style = HighlightStyle::Wavy;
        mark.note = "旧批注".into();
        item.highlights = vec![mark.clone(), hl("b")];
        let saved = item.highlights.clone();
        clip.item = Some(item);
        clip.annotations_open = open;
        clip.peek_hl_id = Some(mark.id.clone());
        clip.advance_annotation_hover_wait(AnnotationHoverWait::ShowPeek(mark.id.clone()));
        let pads = |c: &ClipReaderState| reader_column_pads_with_margin(width, 740., 28., c.annotations_open);
        let before = pads(&clip);
        clip.open_annotation_toolbar(&mark.id);
        assert_eq!(clip.annotations_open, open);
        assert_eq!(before, pads(&clip));
        assert!(clip.active_hl_pill_open);
        assert!(clip.peek_hl_id.is_none());
        assert_eq!(clip.hover_wait, AnnotationHoverWait::Idle);
        assert_eq!(clip.active_hl_style, HighlightStyle::Wavy);
        let (id, remaining, step) = clip.delete_annotation(&mark.id).unwrap();
        assert_eq!(id, "article");
        assert_eq!(remaining, vec![hl("b")]);
        assert!(clip.delete_annotation(&mark.id).is_none());
        assert_eq!(clip.hl_history.top_undo_step(), step);
        assert!(!clip.active_hl_pill_open);
        assert_eq!(clip.hl_history.undo(&remaining), Some(saved.clone()));
        assert_eq!(clip.hl_history.redo(&saved), Some(remaining));
        clip.delete_annotation("b").unwrap();
        assert!(clip.item.as_ref().unwrap().highlights.is_empty());
        assert_eq!(before, pads(&clip), "删除最后一条也不能挤动正文");
    }
}

#[derive(Debug, PartialEq)]
struct ChromeSnapshot {
    header: super::header_layout::ReaderHeaderPlan,
    tools: Vec<(String, f32, f32, f32, f32)>,
    margin_panel: Option<super::header_layout::MarginPanelPlan>,
    margin_notes_visible: bool,
}

/// 通过生产入口 `ReaderChromeInput::from_reader_state` + `plan_reader_chrome`
/// 从真实 `ClipReaderState` 计算顶栏与面板几何（与 pane.rs 渲染同一调用链）。
fn production_chrome_snapshot(
    clip: &ClipReaderState,
    pane_w: f32,
    controls_avoid: f32,
) -> ChromeSnapshot {
    use super::header_layout::{plan_reader_chrome, ReaderChromeInput, ReaderHeaderInput};
    static TOOLS: [&str; 7] = [
        "rp:find",
        "rp:typo",
        "rp:translate",
        "rp:annotations",
        "rp:archive",
        "rp:more",
        "rp:inspector",
    ];
    let input = ReaderChromeInput::from_reader_state(
        ReaderHeaderInput {
            pane_w,
            focus_mac: false,
            controls_avoid,
            tools: &TOOLS,
            annotations_label: "标注 (1)",
            clean_label: "纯净阅读",
            snapshot_label: "网页快照",
            translate_label: None,
            show_view_toggle: false,
            has_update_badge: false,
        },
        Some(clip),
        true,
        740.0,
        900.0,
    );
    let plan = plan_reader_chrome(&input);
    ChromeSnapshot {
        header: plan.header,
        tools: plan
            .right_tools
            .into_iter()
            .map(|r| (r.key.to_string(), r.x, r.y, r.w, r.h))
            .collect(),
        margin_panel: plan.margin_panel,
        margin_notes_visible: plan.margin_notes_visible,
    }
}

fn clean_article_clip(annotations_open: bool) -> ClipReaderState {
    let mut clip = ClipReaderState::loading("article".into());
    let mut item = bare_item("article");
    item.highlights = vec![hl("h1")];
    clip.item = Some(item);
    clip.view_mode = ReaderViewMode::Clean;
    clip.annotations_open = annotations_open;
    clip
}

#[::core::prelude::v1::test]
fn reader_header_rects_stay_fixed_when_annotation_panel_toggles_across_widths_and_themes() {
    use super::annotations::layout::{MARGIN_NOTE_W, MARGIN_PANEL_PAD_L, MARGIN_SAFE_Y, SCROLLBAR_GUTTER};
    use super::header_layout::READER_HEADER_H;
    use crate::ui::metrics::TOOLBAR_PILL_BTN_H;

    let tools = ["rp:find", "rp:typo", "rp:translate", "rp:annotations", "rp:archive", "rp:more", "rp:inspector"];
    assert_eq!(visible_reader_tools(true, true, true), tools.to_vec());
    let cases = [
        // (pane_w, controls_avoid, wide margin notes fit)
        (1392.0_f32, 0.0_f32, true),
        (1200.0, 0.0, true),
        (1036.0, 0.0, true),
        (900.0, 0.0, false),
        (360.0, 124.0, false),
        (300.0, 0.0, false),
    ];
    for (pane_w, controls_avoid, wide_fits) in cases {
        assert_eq!(
            super::annotations::layout::margin_notes_fit(pane_w, 740.0, reader_side_pad(pane_w)),
            wide_fits,
            "pane={pane_w} 应走对应的宽屏边注/窄窗抽屉形态"
        );
        let mut panel_geometries = Vec::new();
        for _theme in 0..2 {
            let closed_clip = clean_article_clip(false);
            let open_clip = clean_article_clip(true);
            let closed = production_chrome_snapshot(&closed_clip, pane_w, controls_avoid);
            let open = production_chrome_snapshot(&open_clip, pane_w, controls_avoid);

            // 同一生产入口在 annotations_open=false/true 两态：顶栏计划与 rp:* 按钮几何逐项零位移。
            assert_eq!(closed.header, open.header, "开关标注栏不得改变顶栏档位/内边距/槽宽");
            assert_eq!(closed.tools, open.tools, "开关标注栏后 rp:* 按钮 X/Y/宽高必须零位移");
            assert!(open.header.total_w <= pane_w + 0.01);
            assert_eq!(open.tools.len(), tools.len());
            for (ix, (key, x, y, w, h)) in open.tools.iter().enumerate() {
                assert_eq!(key, tools[ix]);
                assert!((*y - (READER_HEADER_H - TOOLBAR_PILL_BTN_H) * 0.5).abs() < 0.01);
                assert!((*h - TOOLBAR_PILL_BTN_H).abs() < 0.01);
                assert!(*x >= 0.0 && *x + *w <= pane_w + 0.01, "{key} 越界");
            }
            let last = open.tools.last().unwrap();
            assert!((last.1 + last.3 - (pane_w - open.header.pad_r_base - controls_avoid)).abs() < 0.01);

            // 面板几何只在「展开 + 宽屏 fit」时由生产函数给出；关闭/窄窗恒为 None。
            assert!(closed.margin_panel.is_none());
            assert!(!closed.margin_notes_visible);
            if wide_fits {
                let panel = open.margin_panel.expect("宽屏展开应绘制边注面板");
                assert!(open.margin_notes_visible);
                let rect = panel.geometry.rect;
                assert_eq!(rect.y, READER_HEADER_H, "面板顶边必须落在顶栏底线");
                assert!(rect.y >= READER_HEADER_H, "面板不得与顶栏 band 相交");
                assert_eq!(
                    panel.geometry.cards_top,
                    READER_HEADER_H + MARGIN_SAFE_Y,
                    "无子顶条占位，卡片/提示从顶栏下安全线起始"
                );
                assert!(rect.h > 0.0 && rect.w > 0.0);
                // 面板右缘不得进入原生滚动条槽；卡片左缘仍与 margin_card_left 同源。
                assert!(rect.right() <= pane_w - SCROLLBAR_GUTTER + 0.01);
                assert!(
                    (rect.x + MARGIN_PANEL_PAD_L - (pane_w - SCROLLBAR_GUTTER - MARGIN_NOTE_W)).abs()
                        < 0.01
                );
                panel_geometries.push(panel.geometry);
            } else {
                assert!(open.margin_panel.is_none(), "窄窗不得渲染宽屏面板");
                assert!(!open.margin_notes_visible);
            }

            // 查找条打开时面板让位，但顶栏仍零位移。
            let mut find_clip = clean_article_clip(true);
            find_clip.find.open = true;
            let hidden = production_chrome_snapshot(&find_clip, pane_w, controls_avoid);
            assert!(hidden.margin_panel.is_none());
            assert_eq!(hidden.header, open.header);
            assert_eq!(hidden.tools, open.tools);
        }
        if wide_fits {
            assert_eq!(panel_geometries.len(), 2);
            assert_eq!(panel_geometries[0], panel_geometries[1], "几何结果稳定一致");
        }
    }
}

#[::core::prelude::v1::test]
fn inspector_toggle_translates_toolbar_with_pane_and_annotation_close_adds_no_shift() {
    use crate::overlay_pos::pane_width;

    let vw = 2000.0_f32;
    let sidebar = 224.0_f32;
    let feed = 336.0_f32;
    let inspector = 308.0_f32;
    let panel_closed = pane_width(vw, sidebar, feed, 0.0);
    let panel_open = pane_width(vw, sidebar, feed, inspector);
    assert!(panel_open < panel_closed);
    assert!(super::annotations::layout::margin_notes_fit(panel_closed, 740.0, 28.0));
    assert!(super::annotations::layout::margin_notes_fit(panel_open, 740.0, 28.0));

    let clip_open = clean_article_clip(true);
    let clip_closed = clean_article_clip(false);
    let closed = production_chrome_snapshot(&clip_closed, panel_closed, 0.0);
    let open_before_close = production_chrome_snapshot(&clip_open, panel_open, 0.0);
    let open_after_close = production_chrome_snapshot(&clip_closed, panel_open, 0.0);

    // 信息栏并排展开：阅读区净宽按全局布局减少 inspector 宽，右簇仍贴阅读区右缘。
    let closed_right = {
        let t = closed.tools.last().unwrap();
        t.1 + t.3
    };
    let open_right = {
        let t = open_before_close.tools.last().unwrap();
        t.1 + t.3
    };
    assert!((closed_right - (panel_closed - closed.header.pad_r_base)).abs() < 0.01);
    assert!((open_right - (panel_open - open_before_close.header.pad_r_base)).abs() < 0.01);
    assert!(((closed_right - open_right) - inspector).abs() < 0.01);

    // 展开信息栏会顺带收起标注面板：面板由 Some→None，但同净宽下顶栏与按钮仍零位移。
    assert!(open_before_close.margin_panel.is_some());
    assert!(open_after_close.margin_panel.is_none());
    assert_eq!(open_before_close.header, open_after_close.header);
    assert_eq!(open_before_close.tools, open_after_close.tools);

    // Windows 贴右缘窗口键避让随信息栏展开归零：右簇与阅读区右缘始终同源。
    let controls_closed = crate::WINDOW_CONTROLS_W;
    let controls_open = (crate::WINDOW_CONTROLS_W - inspector).max(0.0);
    let win_closed = production_chrome_snapshot(&clip_closed, panel_closed, controls_closed);
    let win_open = production_chrome_snapshot(&clip_open, panel_open, controls_open);
    let wc = {
        let t = win_closed.tools.last().unwrap();
        t.1 + t.3
    };
    let wo = {
        let t = win_open.tools.last().unwrap();
        t.1 + t.3
    };
    assert!((wc - (panel_closed - win_closed.header.pad_r_base - controls_closed)).abs() < 0.01);
    assert!((wo - (panel_open - win_open.header.pad_r_base - controls_open)).abs() < 0.01);
    assert!(
        ((wc - wo) - (panel_closed - panel_open - controls_closed + controls_open)).abs() < 0.01
    );
}


#[::core::prelude::v1::test]
fn wide_zero_highlights_uses_transparent_margin_panel_and_narrow_keeps_drawer() {
    use super::annotations::layout::{annotation_drawer_needed, MARGIN_SAFE_Y, SCROLLBAR_GUTTER};
    use super::header_layout::READER_HEADER_H;

    // 宽屏 0 标注与 N 标注共用透明留白面板：不弹抽屉遮罩，右缘止于 pane_w-16，无子顶条占位。
    let mut zero = clean_article_clip(true);
    zero.item.as_mut().unwrap().highlights.clear();
    for pane_w in [1392.0_f32, 1200.0] {
        let snap = production_chrome_snapshot(&zero, pane_w, 0.0);
        assert!(snap.margin_notes_visible, "宽屏 0 标注展开态仍走边注面板");
        let panel = snap.margin_panel.expect("宽屏 0 标注应绘制透明留白面板");
        assert_eq!(panel.geometry.rect.y, READER_HEADER_H);
        assert_eq!(panel.geometry.cards_top, READER_HEADER_H + MARGIN_SAFE_Y);
        assert!((panel.geometry.rect.right() - (pane_w - SCROLLBAR_GUTTER)).abs() < 0.01);
        assert!(
            !annotation_drawer_needed(true, true, false, snap.margin_notes_visible),
            "宽屏 0 标注不得渲染抽屉/灰暗遮罩"
        );
    }
    // 关闭标注层时宽屏同样不绘制面板。
    let mut closed = clean_article_clip(false);
    closed.item.as_mut().unwrap().highlights.clear();
    let closed_snap = production_chrome_snapshot(&closed, 1392.0, 0.0);
    assert!(closed_snap.margin_panel.is_none());
    assert!(!closed_snap.margin_notes_visible);

    // 窄屏真实放不下时仍由抽屉承接（0 标注同样）。
    let narrow = production_chrome_snapshot(&zero, 800.0, 0.0);
    assert!(!narrow.margin_notes_visible);
    assert!(narrow.margin_panel.is_none());
    assert!(annotation_drawer_needed(true, true, false, narrow.margin_notes_visible));
}

#[::core::prelude::v1::test]
fn chat_reader_display_uses_soft_question_surface_and_shared_popout_path() {
    use fullfold_core::chat::{ChatArchive, ChatBlock, ChatRound};
    let rounds = vec![ChatRound {
        index: 0,
        question: "第一问".into(),
        answer: vec![
            ChatBlock {
                kind: "thinking".into(),
                text: "先推导".into(),
                lang: None,
                collapsed: Some(true),
                url: None,
                local_path: None,
                prompt: None,
                alt: None,
                width: None,
                height: None,
                title: None,
            },
            ChatBlock {
                kind: "paragraph".into(),
                text: "独特回答".into(),
                lang: None,
                collapsed: None,
                url: None,
                local_path: None,
                prompt: None,
                alt: None,
                width: None,
                height: None,
                title: None,
            },
            ChatBlock {
                kind: "code".into(),
                text: "fn main() {}".into(),
                lang: Some("rust".into()),
                collapsed: None,
                url: None,
                local_path: None,
                prompt: None,
                alt: None,
                width: None,
                height: None,
                title: None,
            },
        ],
    }];
    let archive = ChatArchive {
        platform: "deepseek".into(),
        platform_label: "DeepSeek".into(),
        model: Some("deepseek-chat".into()),
        title: "示例对话".into(),
        source_url: "https://chat.deepseek.com/a/chat/s/demo".into(),
        scope: "whole".into(),
        rounds,
        clip: None,
        captured_at: "2026-12-25T00:00:00Z".into(),
        updated_at: String::new(),
    };
    let md = fullfold_core::chat::render_markdown(&archive);
    let mut item = bare_item("chat_item");
    item.title = "示例对话".into();
    item.kind = ItemKind::Article;
    item.source_url = Some("https://chat.deepseek.com/a/chat/s/demo".into());
    item.chat = Some(archive);
    let (display, map, _) = crate::AppView::build_reader_display(Some(&item), &md, false);
    assert!(display.contains("> [!FFASK]\n> 第一问"), "{display}");
    assert!(!display.contains("**我的提问**"), "{display}");
    assert!(!display.contains("**AI 回答**"), "{display}");
    assert!(display.contains("```rust\nfn main() {}\n```"), "{display}");
    assert!(display.contains("<details><summary>思考过程 · 点击展开</summary>"), "{display}");
    let answer = "独特回答";
    let d_start = display.find(answer).unwrap();
    let src = map.to_source(d_start..d_start + answer.len());
    assert_eq!(&md[src], answer);
    // 独立阅读窗直接调用同一 render_reader_pane / build_reader_display，同一 Item 产出完全一致。
    let (popout_display, _, _) = crate::AppView::build_reader_display(Some(&item), &md, false);
    assert_eq!(display, popout_display);
    // 非 chat 剪藏回归：不出现对话块标记，文本偏移照旧。
    let plain = bare_item("plain_article");
    let plain_md = "# 普通文章\n\n正文段落。";
    let (plain_display, plain_map, _) =
        crate::AppView::build_reader_display(Some(&plain), plain_md, false);
    assert!(!plain_display.contains("[!FFASK]"));
    assert!(plain_display.contains("正文段落。"));
    let p_start = plain_md.find("正文段落。").unwrap();
    let p_disp = plain_display.find("正文段落。").unwrap();
    assert_eq!(plain_map.to_source(p_disp..p_disp + "正文段落。".len()), p_start..p_start + "正文段落。".len());
}
