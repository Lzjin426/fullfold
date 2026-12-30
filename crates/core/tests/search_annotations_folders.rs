//! 全局搜索的批注与文件夹真实命中：真实高亮/批注文本、所属条目、文件夹路径，
//! 以及空词浏览用的全量批注/文件夹列表与作用域过滤。

use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Filter, Fullfold,
    Highlight, Patch, ScopeFilter, Sort,
};

fn capture_article(backend: &Fullfold, title: &str, url: &str, markdown: &str) -> String {
    let payload = CapturePayload {
        video: None,
        videos: Vec::new(),
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: url.to_string(),
            title: title.to_string(),
            site: "example.com".to_string(),
            author: Some("作者".to_string()),
            published_at: None,
            excerpt: None,
            private_url: None,
        },
        images: Vec::new(),
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: String::new(),
            text: String::new(),
            reading_min: 3,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        tags: Vec::new(),
        folders: Vec::new(),
        note: String::new(),
        site_icon: None,
        author_avatar: None,
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1, "文章应入库成功");
    report.items[0].clone()
}

#[test]
fn search_groups_returns_real_annotation_and_folder_hits() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let article = capture_article(
        &backend,
        "传动系统维护手册",
        "https://example.com/gearbox",
        "# 传动系统维护手册\n\n本文只讲装配流程，不重复批注里的句子。",
    );
    backend
        .patch(
            &article,
            &Patch {
                highlights: Some(vec![
                    Highlight {
                        id: "hl_lube".into(),
                        start: 0,
                        end: 7,
                        quote: "齿轮箱维护周期".into(),
                        color: "yellow".into(),
                        note: "每季度检查润滑油".into(),
                        created_at: 100,
                        ..Default::default()
                    },
                    Highlight {
                        id: "hl_plain".into(),
                        start: 0,
                        end: 3,
                        quote: "空批注引文".into(),
                        color: "blue".into(),
                        note: String::new(),
                        created_at: 50,
                        ..Default::default()
                    },
                ]),
                ..Default::default()
            },
        )
        .unwrap();

    let parent = backend
        .create_folder_in("项目资料", None, ScopeFilter::Clips)
        .unwrap();
    let child = backend
        .create_folder_in("行星齿轮", Some(&parent.id), ScopeFilter::Clips)
        .unwrap();
    backend
        .patch(
            &article,
            &Patch {
                add_folders: vec![child.id.clone()],
                ..Default::default()
            },
        )
        .unwrap();

    // 批注：只按真实引文/批注文本命中，返回所属文章与高亮 ID。
    let groups = backend.search_groups("润滑油", None, 10).unwrap();
    assert_eq!(groups.annotation_total, 1);
    assert_eq!(groups.annotation_hits.len(), 1);
    let ann = &groups.annotation_hits[0];
    assert_eq!(ann.item_id, article);
    assert_eq!(ann.item_title, "传动系统维护手册");
    assert_eq!(ann.highlight_id, "hl_lube");
    assert_eq!(ann.quote, "齿轮箱维护周期");
    assert_eq!(ann.note, "每季度检查润滑油");
    assert_eq!(groups.title_total, 0, "批注词不冒充标题命中");
    assert_eq!(groups.body_total, 0, "批注词不冒充正文命中");

    // 多词跨引文与批注同时满足。
    let cross = backend.search_groups("齿轮箱 润滑油", None, 10).unwrap();
    assert_eq!(cross.annotation_total, 1);
    assert_eq!(cross.annotation_hits[0].highlight_id, "hl_lube");
    let miss = backend.search_groups("齿轮箱 不存在词", None, 10).unwrap();
    assert_eq!(miss.annotation_total, 0);

    // 文件夹：按真实名称与祖先路径匹配，返回路径与计数。
    let by_name = backend.search_groups("行星", None, 10).unwrap();
    assert_eq!(by_name.folder_total, 1);
    assert_eq!(by_name.folder_hits[0].id, child.id);
    assert_eq!(by_name.folder_hits[0].name, "行星齿轮");
    assert_eq!(by_name.folder_hits[0].path, "项目资料");
    assert_eq!(by_name.folder_hits[0].item_count, 1);
    assert_eq!(by_name.folder_hits[0].scope, ScopeFilter::Clips);

    let by_path = backend.search_groups("项目", None, 10).unwrap();
    assert_eq!(by_path.folder_total, 2, "父文件夹与子文件夹路径都应命中");
    let child_hit = by_path
        .folder_hits
        .iter()
        .find(|f| f.id == child.id)
        .expect("子文件夹应命中祖先路径");
    assert_eq!(child_hit.path, "项目资料");

    // scope 过滤：剪藏范围可看批注/剪藏文件夹；图库范围不混入剪藏内容。
    let clips = backend
        .search_groups("润滑油", Some(ScopeFilter::Clips), 10)
        .unwrap();
    assert_eq!(clips.annotation_total, 1);
    let gallery = backend
        .search_groups("润滑油", Some(ScopeFilter::Gallery), 10)
        .unwrap();
    assert_eq!(gallery.annotation_total, 0);
    let clips_folders = backend.all_folders(Some(ScopeFilter::Clips), 10).unwrap();
    assert_eq!(clips_folders.1, 2);
    let gallery_folders = backend.all_folders(Some(ScopeFilter::Gallery), 10).unwrap();
    assert_eq!(gallery_folders.1, 0);

    // per_group 限制返回条数，但总数保持真实。
    let capped = backend.search_groups("项目", None, 1).unwrap();
    assert_eq!(capped.folder_hits.len(), 1);
    assert_eq!(capped.folder_total, 2);
}

#[test]
fn all_annotations_and_folders_support_empty_query_browse() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let article = capture_article(
        &backend,
        "读书笔记",
        "https://example.com/notes",
        "# 读书笔记\n\n正文内容。",
    );
    backend
        .patch(
            &article,
            &Patch {
                highlights: Some(vec![
                    Highlight {
                        id: "hl_new".into(),
                        start: 0,
                        end: 2,
                        quote: "新引文".into(),
                        color: "green".into(),
                        note: "新批注".into(),
                        created_at: 200,
                        ..Default::default()
                    },
                    Highlight {
                        id: "hl_old".into(),
                        start: 2,
                        end: 4,
                        quote: "旧引文".into(),
                        color: "red".into(),
                        note: String::new(),
                        created_at: 100,
                        ..Default::default()
                    },
                ]),
                ..Default::default()
            },
        )
        .unwrap();
    let folder = backend
        .create_folder_in("资料夹", None, ScopeFilter::Gallery)
        .unwrap();

    let (all, total) = backend.all_annotations(None, 10).unwrap();
    assert_eq!(total, 2);
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].highlight_id, "hl_new", "批注按时间倒序");
    assert_eq!(all[1].highlight_id, "hl_old");

    let (limited, limited_total) = backend.all_annotations(None, 1).unwrap();
    assert_eq!(limited_total, 2);
    assert_eq!(limited.len(), 1);

    let (folders, folder_total) = backend.all_folders(None, 10).unwrap();
    assert_eq!(folder_total, 1);
    assert_eq!(folders[0].id, folder.id);
    assert_eq!(folders[0].name, "资料夹");
    assert_eq!(folders[0].path, "");
    assert_eq!(folders[0].item_count, 0);

    // 供空词浏览查询真实全库摘要：真实 query 分页同样可达全部条目。
    let page = backend
        .query(
            &Filter {
                scope: Some(ScopeFilter::Clips),
                ..Default::default()
            },
            Sort::AddedDesc,
            0,
            500,
        )
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].id, article);
}

#[test]
fn folder_hits_are_sorted_by_name_across_scopes_before_truncation() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(&tmp.path().join("library")).unwrap();
    let zulu = backend
        .create_folder_in("zulu folder", None, ScopeFilter::Gallery)
        .unwrap();
    let _mike = backend
        .create_folder_in("mike folder", None, ScopeFilter::Clips)
        .unwrap();
    let alpha = backend
        .create_folder_in("alpha folder", None, ScopeFilter::Clips)
        .unwrap();

    let all = backend.all_folders(None, 10).unwrap();
    let names: Vec<&str> = all.0.iter().map(|hit| hit.name.as_str()).collect();
    assert_eq!(names, vec!["alpha folder", "mike folder", "zulu folder"]);

    let capped = backend.search_groups("folder", None, 2).unwrap();
    assert_eq!(capped.folder_total, 3);
    let capped_names: Vec<&str> = capped.folder_hits.iter().map(|hit| hit.name.as_str()).collect();
    assert_eq!(capped_names, vec!["alpha folder", "mike folder"]);
    assert!(capped.folder_hits.iter().any(|hit| hit.id == alpha.id));
    assert!(all.0.iter().any(|hit| hit.id == zulu.id));
}
