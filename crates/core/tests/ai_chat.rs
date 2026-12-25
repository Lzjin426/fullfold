//! AI 对话归档核心回归：结构化持久化、图片本地化与 Prompt、同 URL 增量续存保留高亮/批注。

use fullfold_core::chat::{render_markdown, ChatArchive, ChatBlock, ChatRound};
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource,
    Filter, Fullfold, Highlight, ItemStatus, Patch, Sort,
};

const CONV_URL: &str = "https://chat.deepseek.com/a/chat/s/4f5e82c1-9b8a-4f62-b36b-927e8e15f4b1";
const IMAGE_URL: &str = "https://images.example.test/chat/arcade.png";
const PROMPT: &str = "海岸拱廊，晚霞下的暖砂岩、远山与柏树。低机位，长阴影横穿台阶。";
/// 1×1 合法 PNG（合成样本，不含真实用户数据）。
const PNG_DATA_URL: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

fn round_two() -> ChatRound {
    ChatRound {
        index: 0,
        question: "画一座海边拱廊，保留落日、海面和长长的影子。".to_string(),
        answer: vec![
            ChatBlock {
                kind: "thinking".to_string(),
                text: "先确定海平线和消失点，再让拱顶的弧线与落日呼应。".to_string(),
                collapsed: Some(true),
                ..Default::default()
            },
            ChatBlock {
                kind: "paragraph".to_string(),
                text: "左侧用一棵柏树作尺度参照，远山逐层淡入天光。".to_string(),
                ..Default::default()
            },
            ChatBlock {
                kind: "image".to_string(),
                url: Some(IMAGE_URL.to_string()),
                alt: Some("夕阳下海边拱廊与柏树".to_string()),
                prompt: Some(PROMPT.to_string()),
                width: Some(1200),
                height: Some(525),
                ..Default::default()
            },
        ],
    }
}

fn round_second() -> ChatRound {
    ChatRound {
        index: 1,
        question: "怎么根据太阳高度角计算柱子的投影？用 Python 举例。".to_string(),
        answer: vec![
            ChatBlock {
                kind: "formula".to_string(),
                text: "L = \\frac{h}{\\tan\\alpha}".to_string(),
                ..Default::default()
            },
            ChatBlock {
                kind: "code".to_string(),
                text: "from math import radians, tan\nshadow = 4 / tan(radians(20))\nprint(round(shadow, 2))".to_string(),
                lang: Some("python".to_string()),
                ..Default::default()
            },
            ChatBlock {
                kind: "table".to_string(),
                text: "| 时间 | 光线 | 画面重点 |\n| --- | --- | --- |\n| 黄昏 | 暖逆光 | 石阶投影 |".to_string(),
                ..Default::default()
            },
        ],
    }
}

fn round_third() -> ChatRound {
    ChatRound {
        index: 2,
        question: "用 Rust 写一个计算影长的函数。".to_string(),
        answer: vec![ChatBlock {
            kind: "code".to_string(),
            text: "fn shadow_len(h: f64, deg: f64) -> f64 {\n    h / deg.to_radians().tan()\n}".to_string(),
            lang: Some("rust".to_string()),
            ..Default::default()
        }],
    }
}

fn archive(rounds: Vec<ChatRound>, scope: &str, markdown: Option<String>) -> ChatArchive {
    let mut archive = ChatArchive {
        platform: "deepseek".to_string(),
        platform_label: "DeepSeek".to_string(),
        model: Some("DeepSeek V3".to_string()),
        title: "海岸拱廊的光影与构图".to_string(),
        source_url: CONV_URL.to_string(),
        scope: scope.to_string(),
        rounds,
        clip: None,
        captured_at: "2026-12-25T13:00:00.000Z".to_string(),
        updated_at: "2026-12-25T13:00:00.000Z".to_string(),
    };
    if let Some(markdown) = markdown {
        // 扩展侧提交的 Markdown 只作兜底；核心以结构化归档重渲染为准。
        let _ = markdown;
    }
    archive.updated_at = "2026-12-25T13:00:00.000Z".to_string();
    archive
}

fn payload_for(archive: ChatArchive, with_image: bool) -> CapturePayload {
    let markdown = render_markdown(&archive);
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: archive.source_url.clone(),
            title: archive.title.clone(),
            site: "chat.deepseek.com".to_string(),
            author: None,
            published_at: None,
            excerpt: None,
        },
        images: if with_image {
            vec![CaptureImage {
                url: IMAGE_URL.to_string(),
                alt: "夕阳下海边拱廊与柏树".to_string(),
                caption: format!("Prompt：{PROMPT}"),
                width: 1200,
                height: 525,
                role: "inline".to_string(),
                data_base64: Some(PNG_DATA_URL.to_string()),
                ..Default::default()
            }]
        } else {
            Vec::new()
        },
        article: Some(CaptureArticle {
            markdown,
            html: String::new(),
            text: String::new(),
            reading_min: 1,
            template: None,
            chat: Some(archive),
        }),
        ..Default::default()
    }
}

fn item_dir(root: &std::path::Path, id: &str) -> std::path::PathBuf {
    for year in std::fs::read_dir(root).unwrap().flatten() {
        if !year.path().is_dir() {
            continue;
        }
        for month in std::fs::read_dir(year.path()).unwrap().flatten() {
            let candidate = month.path().join(id);
            if candidate.join("item.json").is_file() {
                return candidate;
            }
        }
    }
    panic!("找不到条目目录 {id}");
}

fn article_count(backend: &Fullfold) -> usize {
    backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 50)
        .unwrap()
        .items
        .len()
}

#[test]
fn whole_chat_persists_structure_images_prompt_and_continues_in_place() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();

    // 1) 首存 2 轮（含思考块/公式/Python 代码/表格/带 Prompt 的生成图）。
    let first_payload = payload_for(archive(vec![round_two(), round_second()], "whole", None), true);
    let first = backend.save_capture(&first_payload, &mut |_| {}).unwrap();
    assert_eq!(first.accepted, 1);
    assert_eq!(first.items.len(), 1);
    let id = first.items[0].clone();
    let dir = item_dir(&root, &id);

    // 结构化归档落盘到 item.json，并可从 Backend::item_chat 读回。
    let stored: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("item.json")).unwrap()).unwrap();
    assert_eq!(stored["chat"]["platform"], "deepseek");
    assert_eq!(stored["chat"]["rounds"].as_array().unwrap().len(), 2);
    assert_eq!(stored["chat"]["rounds"][0]["answer"][0]["kind"], "thinking");
    assert_eq!(stored["chat"]["rounds"][0]["answer"][0]["collapsed"], true);
    let chat = backend.item_chat(&id).unwrap().expect("应能读回对话归档");
    assert_eq!(chat.rounds.len(), 2);
    let image_block = &chat.rounds[0].answer[2];
    assert_eq!(image_block.kind, "image");
    assert_eq!(image_block.prompt.as_deref(), Some(PROMPT));
    let local_path = image_block.local_path.clone().expect("图片应已本地落盘");
    assert!(local_path.starts_with("files/inline/"), "本地路径：{local_path}");
    assert!(dir.join(&local_path).is_file(), "本地图片文件应存在：{local_path}");

    // Markdown 由核心统一渲染：思考折叠、代码语言、公式、表格、本地图片路径。
    let old_md = std::fs::read_to_string(dir.join("files").join("content.md")).unwrap();
    assert!(old_md.contains("<summary>思考过程 · 点击展开</summary>"));
    assert!(old_md.contains("```python\nfrom math import radians, tan"));
    assert!(old_md.contains("$$\nL = \\frac{h}{\\tan\\alpha}\n$$"));
    assert!(old_md.contains("| 时间 | 光线 | 画面重点 |"));
    assert!(old_md.contains(&format!("![夕阳下海边拱廊与柏树]({local_path})")));
    assert!(old_md.contains(&format!("> 生成 Prompt：{PROMPT}")));
    assert!(!old_md.contains(IMAGE_URL), "正文应指向本地图片而非远程地址");

    // 用户在第 1 轮回答正文上做高亮 + Quiet 批注。
    let quote = "左侧用一棵柏树作尺度参照，远山逐层淡入天光。";
    let start = old_md.find(quote).expect("第 1 轮正文应在 Markdown 中");
    let highlight = Highlight {
        id: "hl_chat_1".to_string(),
        start,
        end: start + quote.len(),
        quote: quote.to_string(),
        color: "yellow".to_string(),
        note: "用户旧轮次的 Quiet 批注".to_string(),
        prefix: "".to_string(),
        suffix: "\n\n".to_string(),
        created_at: 1_700_000_000_000,
        ..Default::default()
    };
    backend
        .patch(
            &id,
            &Patch {
                highlights: Some(vec![highlight.clone()]),
                ..Default::default()
            },
        )
        .unwrap();
    let before = backend.item(&id).unwrap();
    assert_eq!(before.highlights, vec![highlight.clone()]);

    // 2) 同一对话 URL 追加第 3 轮（带查询串的 URL 仍归一为同一对话）。
    let mut incoming = archive(vec![round_two(), round_second(), round_third()], "whole", None);
    incoming.source_url = format!("{CONV_URL}?model=deepseek-v3#bottom");
    let second = backend
        .save_capture(&payload_for(incoming, true), &mut |_| {})
        .unwrap();
    assert_eq!(second.accepted, 1, "续存应计为原地更新");
    assert_eq!(second.duplicates, 0);
    assert_eq!(second.items, vec![id.clone()]);
    assert_eq!(article_count(&backend), 1, "同对话续存绝不产生重复条目");

    let after = backend.item(&id).unwrap();
    assert_eq!(after.highlights.len(), 1);
    assert_eq!(after.highlights[0], highlight, "旧高亮位置、原文与 Quiet 批注必须 100% 保留");
    let after_chat = backend.item_chat(&id).unwrap().unwrap();
    assert_eq!(after_chat.rounds.len(), 3);
    assert_eq!(
        after_chat.rounds.iter().map(|r| r.index).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    assert_eq!(after_chat.rounds[0].answer[2].local_path.as_deref(), Some(local_path.as_str()));

    let new_md = std::fs::read_to_string(dir.join("files").join("content.md")).unwrap();
    assert!(new_md.starts_with(&old_md), "旧两轮 Markdown 逐字保留，锚点不移动");
    assert!(new_md.contains("## 第 3 轮"));
    assert!(new_md.contains("```rust\nfn shadow_len(h: f64, deg: f64) -> f64"));
    let new_highlights: Vec<&Highlight> = after.highlights.iter().collect();
    let hl = new_highlights[0];
    assert_eq!(&new_md[hl.start..hl.end], quote);

    // 3) 幂等：同样 3 轮再保存不追加、不重复、不丢批注。
    let repeat = backend
        .save_capture(
            &payload_for(archive(vec![round_two(), round_second(), round_third()], "whole", None), true),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(repeat.duplicates, 1);
    assert_eq!(repeat.items, vec![id.clone()]);
    assert_eq!(article_count(&backend), 1);
    assert_eq!(backend.item(&id).unwrap().highlights[0], highlight);

    // 4) 同 URL 的「仅回答」是独立条目；整场续存仍只更新整场条目（3 轮）。
    let answer_only = backend
        .save_capture(
            &payload_for(archive(vec![round_third()], "answer", None), false),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(answer_only.accepted, 1);
    assert_ne!(answer_only.items[0], id);
    assert_eq!(article_count(&backend), 2);
    let answer_chat = backend.item_chat(&answer_only.items[0]).unwrap().unwrap();
    assert_eq!(answer_chat.scope, "answer");
    assert_eq!(answer_chat.rounds.len(), 1);

    let again = backend
        .save_capture(
            &payload_for(archive(vec![round_two(), round_second(), round_third()], "whole", None), true),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(again.duplicates, 1);
    assert_eq!(again.items, vec![id.clone()]);
    assert_eq!(backend.item_chat(&id).unwrap().unwrap().rounds.len(), 3);
    assert_eq!(article_count(&backend), 2);
}

#[test]
fn normal_article_has_no_chat_and_item_status_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("library")).unwrap();
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.test/blog/plain".to_string(),
            title: "普通文章".to_string(),
            site: "example.test".to_string(),
            ..Default::default()
        },
        images: Vec::new(),
        article: Some(CaptureArticle {
            markdown: "# 普通文章\n\n正文段落。".to_string(),
            html: String::new(),
            text: "正文段落。".to_string(),
            reading_min: 1,
            template: None,
            chat: None,
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    assert!(backend.item_chat(&id).unwrap().is_none());
    let item = backend.item(&id).unwrap();
    assert_eq!(item.status, ItemStatus::Inbox);
    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(item_dir(&tmp.path().join("library"), &id).join("item.json")).unwrap()).unwrap();
    assert!(raw.get("chat").is_none(), "普通条目不应写出 chat 字段");
}
