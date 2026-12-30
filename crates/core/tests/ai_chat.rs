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
            private_url: None,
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
            ..CaptureArticle::default()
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
            ..CaptureArticle::default()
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


/// x.com Grok 会话归档：同一会话标识必须保留，不同会话不能合并。
fn grok_archive(conversation_query: &str, rounds: Vec<ChatRound>) -> ChatArchive {
    ChatArchive {
        platform: "grok".to_string(),
        platform_label: "Grok".to_string(),
        model: Some("Grok 4.1".to_string()),
        title: "Grok 会话".to_string(),
        source_url: format!("https://x.com/i/grok?conversation={conversation_query}"),
        scope: "whole".to_string(),
        rounds,
        clip: None,
        captured_at: "2026-12-25T13:00:00.000Z".to_string(),
        updated_at: "2026-12-25T13:00:00.000Z".to_string(),
    }
}

fn text_round(index: u32, question: &str, answer: &str) -> ChatRound {
    ChatRound {
        index,
        question: question.to_string(),
        answer: vec![ChatBlock {
            kind: "paragraph".to_string(),
            text: answer.to_string(),
            ..Default::default()
        }],
    }
}

#[test]
fn streaming_partial_first_save_is_completed_by_resume() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();

    // 1) 流式首存：第 2 轮只有提问，回答为空（模拟流式中点「立即保存」）。
    let mut partial = archive(vec![round_two(), round_second()], "whole", None);
    partial.rounds[1].answer.clear();
    let first = backend
        .save_capture(&payload_for(partial, true), &mut |_| {})
        .unwrap();
    let id = first.items[0].clone();
    let dir = item_dir(&root, &id);
    let old_md = std::fs::read_to_string(dir.join("files").join("content.md")).unwrap();
    assert!(!old_md.contains("```python"), "半截首存不应有代码块");
    let stored = backend.item_chat(&id).unwrap().unwrap();
    assert!(stored.rounds[1].answer.is_empty());

    // 2) 回答生成完成后整场续存（带查询串的 URL 仍命中同一对话）：必须补全回答并更新 Markdown。
    let mut complete = archive(vec![round_two(), round_second()], "whole", None);
    complete.source_url = format!("{CONV_URL}?model=deepseek-v3#bottom");
    let second = backend
        .save_capture(&payload_for(complete.clone(), true), &mut |_| {})
        .unwrap();
    assert_eq!(second.accepted, 1, "补全半截回答应原地更新，不是重复");
    assert_eq!(second.duplicates, 0);
    assert_eq!(second.items, vec![id.clone()]);
    assert_eq!(article_count(&backend), 1, "不得产生重复条目");

    let after = backend.item_chat(&id).unwrap().unwrap();
    assert_eq!(after.rounds.len(), 2);
    assert_eq!(after.rounds[1].answer.len(), 3, "最终回答必须完整入库");
    assert_eq!(after.rounds[1].answer[1].lang.as_deref(), Some("python"));
    assert_eq!(after.source_url, CONV_URL, "chat.source_url 必须规范化");
    let item = backend.item(&id).unwrap();
    assert_eq!(item.source_url.as_deref(), Some(CONV_URL), "item.source_url 必须规范化");
    let new_md = std::fs::read_to_string(dir.join("files").join("content.md")).unwrap();
    assert!(new_md.starts_with(&old_md), "旧轮次 Markdown 保持前缀不变");
    assert!(new_md.contains("```python\nfrom math import radians, tan"));
    assert!(new_md.contains("| 时间 | 光线 | 画面重点 |"));

    // 3) 半截块（少后两个块）不回退完整答案；重复完整保存幂等。
    let mut half = archive(vec![round_two(), round_second()], "whole", None);
    half.rounds[1].answer.truncate(1);
    let third = backend
        .save_capture(&payload_for(half, true), &mut |_| {})
        .unwrap();
    assert_eq!(third.duplicates, 1);
    assert_eq!(backend.item_chat(&id).unwrap().unwrap().rounds[1].answer.len(), 3);
    let again = backend
        .save_capture(&payload_for(complete, true), &mut |_| {})
        .unwrap();
    assert_eq!(again.duplicates, 1);
    assert_eq!(article_count(&backend), 1);
}

#[test]
fn streaming_partial_paragraph_first_save_is_completed_on_resume() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("library")).unwrap();
    let mut partial = archive(vec![round_two()], "whole", None);
    partial.rounds[0].answer = vec![ChatBlock {
        kind: "paragraph".to_string(),
        text: "左侧用一棵柏树".to_string(),
        ..Default::default()
    }];
    let first = backend
        .save_capture(&payload_for(partial, false), &mut |_| {})
        .unwrap();
    let id = first.items[0].clone();
    let old_md = std::fs::read_to_string(
        item_dir(&tmp.path().join("library"), &id).join("files").join("content.md"),
    )
    .unwrap();
    assert!(old_md.contains("左侧用一棵柏树\n") || old_md.ends_with("左侧用一棵柏树"));

    let complete = archive(vec![round_two()], "whole", None);
    let second = backend
        .save_capture(&payload_for(complete, false), &mut |_| {})
        .unwrap();
    assert_eq!(second.accepted, 1);
    assert_eq!(second.items, vec![id.clone()]);
    let chat = backend.item_chat(&id).unwrap().unwrap();
    assert_eq!(chat.rounds[0].answer.len(), 3);
    let new_md = std::fs::read_to_string(
        item_dir(&tmp.path().join("library"), &id).join("files").join("content.md"),
    )
    .unwrap();
    assert!(new_md.contains("左侧用一棵柏树作尺度参照，远山逐层淡入天光。"));
    assert_eq!(article_count(&backend), 1);
}

#[test]
fn x_com_grok_conversations_do_not_merge_across_different_ids() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("library")).unwrap();

    let a = backend
        .save_capture(
            &payload_for(
                grok_archive("conv-alpha", vec![text_round(0, "会话 A 的问题", "会话 A 的回答")]),
                false,
            ),
            &mut |_| {},
        )
        .unwrap();
    let id_a = a.items[0].clone();
    let chat_a = backend.item_chat(&id_a).unwrap().unwrap();
    assert_eq!(chat_a.source_url, "https://x.com/i/grok/conv-alpha");
    let item_a = backend.item(&id_a).unwrap();
    assert_eq!(item_a.source_url.as_deref(), Some("https://x.com/i/grok/conv-alpha"));

    let b = backend
        .save_capture(
            &payload_for(
                grok_archive("conv-beta", vec![text_round(0, "会话 B 的问题", "会话 B 的回答")]),
                false,
            ),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(b.accepted, 1);
    assert_ne!(b.items[0], id_a, "不同 Grok 会话必须是不同条目");
    assert_eq!(article_count(&backend), 2);
    let chat_b = backend.item_chat(&b.items[0]).unwrap().unwrap();
    assert_eq!(chat_b.rounds.len(), 1);
    assert_eq!(chat_b.rounds[0].question, "会话 B 的问题");
    assert_eq!(chat_b.source_url, "https://x.com/i/grok/conv-beta");
    // 会话 A 内容未被 B 吞并或覆盖。
    let chat_a_after = backend.item_chat(&id_a).unwrap().unwrap();
    assert_eq!(chat_a_after.rounds.len(), 1);
    assert_eq!(chat_a_after.rounds[0].question, "会话 A 的问题");

    // 同一会话 A 以路径写法 + 新轮次续存：只更新 A，不影响 B。
    let mut updated_a = grok_archive(
        "conv-alpha",
        vec![
            text_round(0, "会话 A 的问题", "会话 A 的回答"),
            text_round(1, "会话 A 的追问", "会话 A 的补充回答"),
        ],
    );
    updated_a.source_url = "https://x.com/i/grok/conv-alpha?ref=share".to_string();
    let a2 = backend
        .save_capture(&payload_for(updated_a, false), &mut |_| {})
        .unwrap();
    assert_eq!(a2.accepted, 1);
    assert_eq!(a2.items, vec![id_a.clone()]);
    assert_eq!(article_count(&backend), 2);
    let chat_a2 = backend.item_chat(&id_a).unwrap().unwrap();
    assert_eq!(chat_a2.rounds.len(), 2);
    assert_eq!(chat_a2.rounds[1].question, "会话 A 的追问");
    assert_eq!(chat_a2.source_url, "https://x.com/i/grok/conv-alpha");
    assert_eq!(backend.item_chat(&b.items[0]).unwrap().unwrap().rounds.len(), 1);
}

#[test]
fn continuation_localizes_new_images_including_data_urls() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();
    let new_image = "https://images.example.test/chat/new-image.png";

    let first = backend
        .save_capture(
            &payload_for(archive(vec![round_two(), round_second()], "whole", None), true),
            &mut |_| {},
        )
        .unwrap();
    let id = first.items[0].clone();

    // 新轮次带普通 http 图 + 内联 data 图；两者都必须在续存时本地落盘并回填 local_path。
    let data_round = ChatRound {
        index: 2,
        question: "再来一张图和一张内联图。".to_string(),
        answer: vec![
            ChatBlock {
                kind: "image".to_string(),
                url: Some(new_image.to_string()),
                alt: Some("新生成图".to_string()),
                prompt: Some("新图 Prompt".to_string()),
                ..Default::default()
            },
            ChatBlock {
                kind: "image".to_string(),
                url: Some(PNG_DATA_URL.to_string()),
                alt: Some("内联图".to_string()),
                ..Default::default()
            },
        ],
    };
    let mut payload = payload_for(
        archive(vec![round_two(), round_second(), data_round], "whole", None),
        true,
    );
    payload.images.push(CaptureImage {
        url: new_image.to_string(),
        alt: "新生成图".to_string(),
        role: "inline".to_string(),
        data_base64: Some(PNG_DATA_URL.to_string()),
        ..Default::default()
    });
    payload.images.push(CaptureImage {
        url: PNG_DATA_URL.to_string(),
        alt: "内联图".to_string(),
        role: "inline".to_string(),
        data_base64: Some(PNG_DATA_URL.to_string()),
        ..Default::default()
    });
    let second = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(second.accepted, 1);
    assert_eq!(second.items, vec![id.clone()]);
    assert_eq!(article_count(&backend), 1);

    let dir = item_dir(&root, &id);
    let chat = backend.item_chat(&id).unwrap().unwrap();
    assert_eq!(chat.rounds.len(), 3);
    let images: Vec<&ChatBlock> = chat.rounds[2]
        .answer
        .iter()
        .filter(|block| block.kind == "image")
        .collect();
    assert_eq!(images.len(), 2);
    for block in &images {
        let local = block.local_path.as_deref().expect("续存新图必须本地落盘");
        assert!(local.starts_with("files/inline/"), "本地路径：{local}");
        assert!(dir.join(local).is_file(), "本地文件应存在：{local}");
    }
    assert_eq!(images[0].prompt.as_deref(), Some("新图 Prompt"));
    let item = backend.item(&id).unwrap();
    for block in &images {
        assert!(
            item.inline_images.iter().any(|saved| saved.path == block.local_path.as_deref().unwrap()),
            "inline_images 应包含续存新增图片"
        );
    }
    let markdown = std::fs::read_to_string(dir.join("files").join("content.md")).unwrap();
    assert!(markdown.contains(&format!("![新生成图]({})", images[0].local_path.as_deref().unwrap())));
    assert!(!markdown.contains(&format!("]({new_image})")), "正文不应继续指向远程新图");
    assert!(!markdown.contains("](data:image/"), "data 图也应回填本地路径");
    assert!(markdown.matches("files/inline/").count() >= 3);
}

#[test]
fn continuation_drops_failed_data_image_and_records_failed_remote_image() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();
    let first = backend
        .save_capture(
            &payload_for(archive(vec![round_two()], "whole", None), true),
            &mut |_| {},
        )
        .unwrap();
    let id = first.items[0].clone();

    let bad_data = "data:image/png;base64,@@not-valid-base64@@";
    // 第二轮同时带一个无网络可达的非法 http 地址（Url::parse 立即失败，不触发真实联网）。
    let bad_url = "http://";
    let bad_round = ChatRound {
        index: 1,
        question: "坏图测试".to_string(),
        answer: vec![
            ChatBlock {
                kind: "image".to_string(),
                url: Some(bad_data.to_string()),
                alt: Some("坏图".to_string()),
                ..Default::default()
            },
            ChatBlock {
                kind: "image".to_string(),
                url: Some(bad_url.to_string()),
                alt: Some("坏外链图".to_string()),
                ..Default::default()
            },
        ],
    };
    let mut payload = payload_for(
        archive(vec![round_two(), bad_round], "whole", None),
        true,
    );
    payload.images.push(CaptureImage {
        url: bad_data.to_string(),
        alt: "坏图".to_string(),
        role: "inline".to_string(),
        data_base64: Some(bad_data.to_string()),
        ..Default::default()
    });
    payload.images.push(CaptureImage {
        url: bad_url.to_string(),
        alt: "坏外链图".to_string(),
        role: "inline".to_string(),
        data_base64: Some(bad_data.to_string()),
        ..Default::default()
    });
    let second = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(second.accepted, 1);
    assert_eq!(article_count(&backend), 1);
    assert!(
        second.failed.iter().any(|(url, _)| url == bad_url),
        "报告应包含失败外链图：{:?}",
        second.failed
    );

    let item = backend.item(&id).unwrap();
    assert!(
        item.failed_images.iter().any(|url| url == bad_url),
        "续存失败的外链图应合入 item.failed_images：{:?}",
        item.failed_images
    );
    assert!(
        !item.failed_images.iter().any(|url| url.starts_with("data:")),
        "data 图不进入 failed_images（沿用 unique_failed_image_urls 口径）"
    );
    assert!(!item.failed_images_dismissed, "新增失败项后应重新允许提示");
    let dir = item_dir(&root, &id);
    let markdown = std::fs::read_to_string(dir.join("files").join("content.md")).unwrap();
    assert!(!markdown.contains("@@not-valid-base64@@"), "无效 data URL 不应写回正文");
    let chat = backend.item_chat(&id).unwrap().unwrap();
    assert!(
        chat.rounds[1].answer.iter().all(|block| block.url.as_deref() != Some(bad_data)),
        "失败且无远程回退的 data 图块应被移除"
    );
    assert!(
        chat.rounds[1].answer.iter().any(|block| block.url.as_deref() == Some(bad_url)),
        "失败的普通外链图保留原地址供后续重试"
    );
}

// ---------------------------------------------------------------------------
// 盲审阻断回归：同文字不同图片的提问身份、虚拟列表索引重用、带括号 URL、历史失败图重试
// ---------------------------------------------------------------------------

/// 与 PNG_DATA_URL 不同的合法合成 PNG（8×8 蓝色），与 A 图内容哈希不同。
const PNG_A_DATA_URL: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAFElEQVR4nGM8UWHDgA0wYRUdtBIALYsBjOsoCe8AAAAASUVORK5CYII=";
const PNG_B_DATA_URL: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAFElEQVR4nGPUqDjBgA0wYRUdtBIAHOcBeDC+JtEAAAAASUVORK5CYII=";

fn image_question_round(index: u32, url: &str, alt: &str, answer_text: &str) -> ChatRound {
    ChatRound {
        index,
        question: format!("看图回答。\n![{alt}]({url})"),
        answer: if answer_text.is_empty() {
            Vec::new()
        } else {
            vec![ChatBlock {
                kind: "paragraph".to_string(),
                text: answer_text.to_string(),
                ..Default::default()
            }]
        },
    }
}

fn payload_with_images(source_url: &str, rounds: Vec<ChatRound>, images: &[(&str, &str)]) -> CapturePayload {
    let mut archive = archive(rounds, "whole", None);
    archive.source_url = source_url.to_string();
    let markdown = render_markdown(&archive);
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: source_url.to_string(),
            title: archive.title.clone(),
            site: "chatgpt.com".to_string(),
            author: None,
            published_at: None,
            excerpt: None,
            private_url: None,
        },
        images: images
            .iter()
            .map(|(url, data_url)| CaptureImage {
                url: (*url).to_string(),
                alt: "参考图".to_string(),
                role: "inline".to_string(),
                data_base64: Some((*data_url).to_string()),
                ..Default::default()
            })
            .collect(),
        article: Some(CaptureArticle {
            markdown,
            html: String::new(),
            text: String::new(),
            reading_min: 1,
            template: None,
            chat: Some(archive),
            ..CaptureArticle::default()
        }),
        ..Default::default()
    }
}

fn question_has_local_path(question: &str) -> bool {
    question.contains("](files/inline/")
}

fn assert_conflicting_image_with_reused_index_keeps_both_rounds(old_answer: &str, incoming_answer: &str) {
    let url_a = "https://images.example.test/chat/img-a.png";
    let url_b = "https://images.example.test/chat/img-b.png";
    let conv = "https://chatgpt.com/share/identity-conflict";
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();

    let first = backend
        .save_capture(
            &payload_with_images(conv, vec![image_question_round(0, url_a, "参考图", old_answer)], &[(url_a, PNG_A_DATA_URL)]),
            &mut |_| {},
        )
        .unwrap();
    let id = first.items[0].clone();
    let before = backend.item_chat(&id).unwrap().unwrap();
    assert!(question_has_local_path(&before.rounds[0].question), "旧轮次提问图应先本地化：{}", before.rounds[0].question);

    // 虚拟长列表索引重用：新渲染的同一 index 复用位上是同文字、不同图片的另一轮。
    let second = backend
        .save_capture(
            &payload_with_images(conv, vec![image_question_round(0, url_b, "参考图", incoming_answer)], &[(url_b, PNG_B_DATA_URL)]),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(second.accepted, 1);
    assert_eq!(article_count(&backend), 1, "同会话仍是一条");
    let after = backend.item_chat(&id).unwrap().unwrap();
    assert_eq!(after.rounds.len(), 2, "图片身份冲突必须保留两轮，不得串答或漏轮：{:?}", after.rounds);
    assert_eq!(after.rounds[0], before.rounds[0], "旧轮次提问、回答与本地图必须原样保留");
    assert_eq!(after.rounds[1].index, 1, "冲突轮次应分配新 index 保留");
    assert_eq!(after.rounds[1].answer[0].text, incoming_answer);
    assert!(after.rounds[1].question.contains("files/inline/ad03defc.png"), "新轮次应保留自己的本地图：{}", after.rounds[1].question);
    assert!(after.rounds[0].question.contains("files/inline/792e9714.png"));
}

#[test]
fn reused_index_same_text_different_image_old_answer_empty_no_cross_answer() {
    assert_conflicting_image_with_reused_index_keeps_both_rounds("", "新图片的完整回答。");
}

#[test]
fn reused_index_same_text_different_image_old_answer_prefix_no_cross_answer() {
    assert_conflicting_image_with_reused_index_keeps_both_rounds("旧图回答开头", "旧图回答开头，继续写完。");
}

#[test]
fn reused_index_same_text_different_image_old_answer_complete_no_dropped_round() {
    assert_conflicting_image_with_reused_index_keeps_both_rounds("旧图的完整回答。", "新图片的完整回答。");
}

#[test]
fn repeated_whole_save_with_question_image_keeps_single_round_and_old_local_image() {
    let url_a = "https://images.example.test/chat/img-a.png";
    let conv = "https://chatgpt.com/share/repeat-same-image";
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();
    let first = backend
        .save_capture(
            &payload_with_images(conv, vec![image_question_round(0, url_a, "参考图", "第一轮回答。")], &[(url_a, PNG_A_DATA_URL)]),
            &mut |_| {},
        )
        .unwrap();
    let id = first.items[0].clone();
    let before = backend.item_chat(&id).unwrap().unwrap();
    let mut rounds = vec![
        image_question_round(0, url_a, "参考图", "第一轮回答。"),
        ChatRound {
            index: 1,
            question: "追加的新一轮。".to_string(),
            answer: vec![ChatBlock {
                kind: "paragraph".to_string(),
                text: "新回答。".to_string(),
                ..Default::default()
            }],
        },
    ];
    let second = backend
        .save_capture(&payload_with_images(conv, rounds.clone(), &[(url_a, PNG_A_DATA_URL)]), &mut |_| {})
        .unwrap();
    assert_eq!(second.accepted, 1);
    assert_eq!(article_count(&backend), 1);
    let after = backend.item_chat(&id).unwrap().unwrap();
    assert_eq!(after.rounds.len(), 2);
    assert_eq!(after.rounds[0], before.rounds[0], "重复保存只保留一轮，旧本地图与回答原样保留");
    assert!(after.rounds[0].question.contains("files/inline/792e9714.png"));
    // 幂等再存一次：仍 2 轮。
    rounds.push(ChatRound {
        index: 2,
        question: "第三轮。".to_string(),
        answer: vec![ChatBlock { kind: "paragraph".to_string(), text: "第三答。".to_string(), ..Default::default() }],
    });
    let again = backend
        .save_capture(&payload_with_images(conv, rounds, &[(url_a, PNG_A_DATA_URL)]), &mut |_| {})
        .unwrap();
    assert_eq!(again.accepted, 1);
    let after2 = backend.item_chat(&id).unwrap().unwrap();
    assert_eq!(after2.rounds.len(), 3);
    assert_eq!(after2.rounds.iter().filter(|r| r.question.contains("看图回答")).count(), 1);
}

#[test]
fn different_share_url_same_text_and_image_stays_isolated() {
    let url_a = "https://images.example.test/chat/img-a.png";
    let conv_a = "https://chatgpt.com/share/iso-a";
    let conv_b = "https://chatgpt.com/share/iso-b";
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();
    let a = backend
        .save_capture(
            &payload_with_images(conv_a, vec![image_question_round(0, url_a, "参考图", "A 回答。")], &[(url_a, PNG_A_DATA_URL)]),
            &mut |_| {},
        )
        .unwrap();
    let b = backend
        .save_capture(
            &payload_with_images(conv_b, vec![image_question_round(0, url_a, "参考图", "B 回答。")], &[(url_a, PNG_A_DATA_URL)]),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(article_count(&backend), 2, "不同分享 ID 不得合并");
    assert_ne!(a.items[0], b.items[0]);
    assert_eq!(backend.item_chat(&a.items[0]).unwrap().unwrap().rounds[0].answer[0].text, "A 回答。");
    assert_eq!(backend.item_chat(&b.items[0]).unwrap().unwrap().rounds[0].answer[0].text, "B 回答。");
}

#[test]
fn question_image_url_with_parentheses_localizes_and_dedupes() {
    let url = "https://images.example.test/chat/ref(1).png";
    let conv = "https://chatgpt.com/share/paren-image";
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();
    let first = backend
        .save_capture(
            &payload_with_images(conv, vec![image_question_round(0, url, "带括号图", "第一轮回答。")], &[(url, PNG_A_DATA_URL)]),
            &mut |_| {},
        )
        .unwrap();
    let id = first.items[0].clone();
    let before = backend.item_chat(&id).unwrap().unwrap();
    assert!(
        question_has_local_path(&before.rounds[0].question),
        "带括号图片 URL 必须能正常本地化：{}",
        before.rounds[0].question
    );
    let dir = item_dir(&root, &id);
    assert!(dir.join("files/inline/792e9714.png").is_file());

    let second = backend
        .save_capture(
            &payload_with_images(
                conv,
                vec![
                    image_question_round(0, url, "带括号图", "第一轮回答。"),
                    ChatRound {
                        index: 1,
                        question: "括号图后的追问。".to_string(),
                        answer: vec![ChatBlock { kind: "paragraph".to_string(), text: "追问回答。".to_string(), ..Default::default() }],
                    },
                ],
                &[(url, PNG_A_DATA_URL)],
            ),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(second.accepted, 1);
    let after = backend.item_chat(&id).unwrap().unwrap();
    assert_eq!(after.rounds.len(), 2, "带括号 URL 重复保存不得重复追加：{:?}", after.rounds);
    assert_eq!(after.rounds[0], before.rounds[0]);
    let markdown = std::fs::read_to_string(dir.join("files/content.md")).unwrap();
    assert!(markdown.contains("files/inline/792e9714.png"));
    assert!(!markdown.contains("ref(1).png"), "正文应改指本地路径：{markdown}");
}

#[test]
fn failed_history_image_retry_keeps_failed_record_and_no_duplicate_round() {
    let conv = "https://chatgpt.com/share/failed-retry";
    let bad_url = "http://";
    let bad_data = "data:image/png;base64,@@not-valid-base64@@";
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();
    let first = backend
        .save_capture(
            &payload_with_images(conv, vec![image_question_round(0, bad_url, "坏图", "旧回答开头")], &[(bad_url, bad_data)]),
            &mut |_| {},
        )
        .unwrap();
    let id = first.items[0].clone();
    assert!(backend.item(&id).unwrap().failed_images.iter().any(|u| u == bad_url));
    assert!(!question_has_local_path(&backend.item_chat(&id).unwrap().unwrap().rounds[0].question));

    let second = backend
        .save_capture(
            &payload_with_images(
                conv,
                vec![
                    image_question_round(0, bad_url, "坏图", "旧回答开头，补完。"),
                    ChatRound {
                        index: 1,
                        question: "第二轮。".to_string(),
                        answer: vec![ChatBlock { kind: "paragraph".to_string(), text: "二答。".to_string(), ..Default::default() }],
                    },
                ],
                &[(bad_url, bad_data)],
            ),
            &mut |_| {},
        )
        .unwrap();
    assert!(second.failed.iter().any(|(u, _)| u == bad_url));
    let item = backend.item(&id).unwrap();
    assert!(item.failed_images.iter().any(|u| u == bad_url), "历史失败记录不得丢失");
    assert!(!item.failed_images_dismissed);
    let chat = backend.item_chat(&id).unwrap().unwrap();
    assert_eq!(chat.rounds.len(), 2, "同一失败图重试仍按同一提问补齐，不重复追加：{:?}", chat.rounds);
    assert_eq!(chat.rounds[0].answer[0].text, "旧回答开头，补完。");
}

#[test]
fn unresolved_retry_image_conflict_keeps_old_local_round_and_failed_record() {
    let url_a = "https://images.example.test/chat/img-a.png";
    let bad_url = "http://";
    let bad_data = "data:image/png;base64,@@not-valid-base64@@";
    let conv = "https://chatgpt.com/share/failed-conflict";
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();
    let first = backend
        .save_capture(
            &payload_with_images(conv, vec![image_question_round(0, url_a, "参考图", "旧图的完整回答。")], &[(url_a, PNG_A_DATA_URL)]),
            &mut |_| {},
        )
        .unwrap();
    let id = first.items[0].clone();
    let before = backend.item_chat(&id).unwrap().unwrap();

    // 同文字、不同图片的远端重试失败：无法证明与旧本地图对应，必须保留两轮并记录失败。
    let second = backend
        .save_capture(
            &payload_with_images(conv, vec![image_question_round(0, bad_url, "参考图", "坏图新回答。")], &[(bad_url, bad_data)]),
            &mut |_| {},
        )
        .unwrap();
    assert!(second.failed.iter().any(|(u, _)| u == bad_url));
    let item = backend.item(&id).unwrap();
    assert!(item.failed_images.iter().any(|u| u == bad_url), "重试失败图应进入 failed_images：{:?}", item.failed_images);
    let after = backend.item_chat(&id).unwrap().unwrap();
    assert_eq!(after.rounds.len(), 2, "无法可靠对应时保留两轮：{:?}", after.rounds);
    assert_eq!(after.rounds[0], before.rounds[0], "旧本地图轮次原样保留");
    assert_eq!(after.rounds[1].answer[0].text, "坏图新回答。");
    assert!(after.rounds[1].question.contains(bad_url), "失败外链地址保留供重试：{}", after.rounds[1].question);
}

#[test]
fn renumbered_round_completed_under_reused_index_keeps_old_index_and_stable() {
    let conv = "https://chatgpt.com/share/renumbered-index-reuse";
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();

    // 旧库：A 稳定在 idx0；B 经虚拟列表重新编号后落在 idx1，且回答尚为空（流式半截）。
    let round_a = ChatRound {
        index: 0,
        question: "A 旧轮次提问。".to_string(),
        answer: vec![ChatBlock {
            kind: "paragraph".to_string(),
            text: "A 旧轮次回答。".to_string(),
            ..Default::default()
        }],
    };
    let round_b_empty = ChatRound {
        index: 1,
        question: "B 重新编号轮次。".to_string(),
        answer: Vec::new(),
    };
    let first = backend
        .save_capture(
            &payload_with_images(conv, vec![round_a.clone(), round_b_empty.clone()], &[]),
            &mut |_| {},
        )
        .unwrap();
    let id = first.items[0].clone();
    let before = backend.item_chat(&id).unwrap().unwrap();
    assert_eq!(before.rounds.iter().map(|r| r.index).collect::<Vec<_>>(), vec![0, 1]);

    // 续存：页面虚拟列表复用 idx0 渲染 B，并补全 B 的回答。
    let round_b_complete = ChatRound {
        index: 0,
        question: "B 重新编号轮次。".to_string(),
        answer: vec![ChatBlock {
            kind: "paragraph".to_string(),
            text: "B 完整回答。".to_string(),
            ..Default::default()
        }],
    };
    let second = backend
        .save_capture(
            &payload_with_images(conv, vec![round_b_complete.clone()], &[]),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(second.accepted, 1);
    assert_eq!(article_count(&backend), 1, "同会话仍是一条");
    let after = backend.item_chat(&id).unwrap().unwrap();
    assert_eq!(after.rounds.len(), 2, "A 与 B 都必须保留：{:?}", after.rounds);
    assert_eq!(
        after.rounds.iter().map(|r| r.index).collect::<Vec<_>>(),
        vec![0, 1],
        "索引不得重复，B 必须保持原 idx1：{:?}",
        after.rounds
    );
    assert_eq!(after.rounds[0], before.rounds[0], "A 轮次必须原样保留");
    assert_eq!(after.rounds[1].question, "B 重新编号轮次。");
    assert_eq!(after.rounds[1].answer[0].text, "B 完整回答。");
    assert_eq!(after.rounds[1].index, 1, "B 不得被 incoming.index 改回 idx0");

    let dir = item_dir(&root, &id);
    let markdown = std::fs::read_to_string(dir.join("files/content.md")).unwrap();
    assert_eq!(markdown.matches("## 第 1 轮").count(), 1, "正文轮次标题不得重复：{markdown}");
    assert_eq!(markdown.matches("## 第 2 轮").count(), 1, "正文轮次标题不得重复：{markdown}");
    let pos_a = markdown.find("A 旧轮次提问。").unwrap();
    let pos_b = markdown.find("B 重新编号轮次。").unwrap();
    assert!(pos_a < pos_b, "正文顺序应保持 A 在前、B 在后：{markdown}");
    assert!(markdown.contains("A 旧轮次回答。"));
    assert!(markdown.contains("B 完整回答。"));

    // 后续同样以 idx0 重存 B：索引、轮次与正文必须稳定。
    let third = backend
        .save_capture(
            &payload_with_images(conv, vec![round_b_complete], &[]),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(third.duplicates, 1, "后续同样内容重存应判定为已是最新");
    assert_eq!(third.items, vec![id.clone()]);
    let after_again = backend.item_chat(&id).unwrap().unwrap();
    assert_eq!(after_again.rounds, after.rounds, "后续重存轮次必须稳定");
    assert_eq!(
        after_again.rounds.iter().map(|r| r.index).collect::<Vec<_>>(),
        vec![0, 1]
    );
    let markdown_again = std::fs::read_to_string(dir.join("files/content.md")).unwrap();
    assert_eq!(markdown_again, markdown, "后续重存正文必须逐字稳定");
}

#[test]
fn failed_current_image_with_historical_same_url_keeps_two_rounds_and_failed_record() {
    let url_a = "https://images.example.test/chat/img-a.png";
    let bad_data = "data:image/png;base64,@@not-valid-base64@@";
    let conv = "https://chatgpt.com/share/history-same-url-failed-now";
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();

    // 首存：旧回答图片块与旧提问图片均已本地化，且回答块记录同 URL 的旧本地路径。
    let old_round = ChatRound {
        index: 0,
        question: format!("看图回答。\n![参考图]({url_a})"),
        answer: vec![
            ChatBlock {
                kind: "paragraph".to_string(),
                text: "旧图完整回答。".to_string(),
                ..Default::default()
            },
            ChatBlock {
                kind: "image".to_string(),
                url: Some(url_a.to_string()),
                alt: Some("参考图".to_string()),
                ..Default::default()
            },
        ],
    };
    let first = backend
        .save_capture(
            &payload_with_images(conv, vec![old_round], &[(url_a, PNG_A_DATA_URL)]),
            &mut |_| {},
        )
        .unwrap();
    let id = first.items[0].clone();
    let before = backend.item_chat(&id).unwrap().unwrap();
    let old_local = before.rounds[0]
        .answer
        .iter()
        .find(|b| b.kind == "image")
        .and_then(|b| b.local_path.clone())
        .expect("旧回答图片块应已记录本地路径");
    assert!(old_local.starts_with("files/inline/"));
    assert!(before.rounds[0].question.contains(&old_local), "旧提问图应指向旧本地路径");

    // 本次同一 URL 显式下载失败：不得借用历史回答块同 URL 的旧路径冒认为当前图。
    let second = backend
        .save_capture(
            &payload_with_images(
                conv,
                vec![image_question_round(0, url_a, "参考图", "本次失败图的新回答。")],
                &[(url_a, bad_data)],
            ),
            &mut |_| {},
        )
        .unwrap();
    assert!(
        second.failed.iter().any(|(url, _)| url == url_a),
        "当前显式解析失败必须进入报告：{:?}",
        second.failed
    );
    let item = backend.item(&id).unwrap();
    assert!(
        item.failed_images.iter().any(|url| url == url_a),
        "同 URL 历史已本地化但本次失败，仍须记录失败：{:?}",
        item.failed_images
    );
    assert!(!item.failed_images_dismissed);
    let after = backend.item_chat(&id).unwrap().unwrap();
    assert_eq!(after.rounds.len(), 2, "无法证明当前图对应旧本地图，必须保留两轮：{:?}", after.rounds);
    assert_eq!(after.rounds[0], before.rounds[0], "旧本地图轮次必须原样保留");
    assert_eq!(after.rounds[1].index, 1);
    assert_eq!(after.rounds[1].answer[0].text, "本次失败图的新回答。");
    assert!(
        after.rounds[1].question.contains(url_a),
        "失败外链地址应保留供后续重试：{}",
        after.rounds[1].question
    );
    let dir = item_dir(&root, &id);
    let markdown = std::fs::read_to_string(dir.join("files/content.md")).unwrap();
    assert!(markdown.contains(&format!("![参考图]({old_local})")), "旧本地图引用保留：{markdown}");
    assert!(markdown.contains(url_a), "新失败轮次保留原始外链：{markdown}");
}

#[test]
fn same_url_changed_image_bytes_localizes_new_round_without_rewriting_old() {
    let url_a = "https://images.example.test/chat/img-a.png";
    let conv = "https://chatgpt.com/share/same-url-changed-bytes";
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();

    // 首存：旧轮提问图与回答图片块均已本地化，同 URL 记录旧本地路径与旧字节。
    let old_round = ChatRound {
        index: 0,
        question: format!("看图回答。\n![参考图]({url_a})"),
        answer: vec![
            ChatBlock {
                kind: "paragraph".to_string(),
                text: "旧图完整回答。".to_string(),
                ..Default::default()
            },
            ChatBlock {
                kind: "image".to_string(),
                url: Some(url_a.to_string()),
                alt: Some("旧参考图".to_string()),
                ..Default::default()
            },
        ],
    };
    let first = backend
        .save_capture(
            &payload_with_images(conv, vec![old_round], &[(url_a, PNG_A_DATA_URL)]),
            &mut |_| {},
        )
        .unwrap();
    let id = first.items[0].clone();
    let dir = item_dir(&root, &id);
    let before = backend.item_chat(&id).unwrap().unwrap();
    let old_local = before.rounds[0]
        .answer
        .iter()
        .find(|b| b.kind == "image")
        .and_then(|b| b.local_path.clone())
        .expect("旧回答图片块应已记录本地路径");
    assert_eq!(old_local, "files/inline/792e9714.png");
    assert!(before.rounds[0].question.contains(&old_local));
    let old_bytes_before = std::fs::read(dir.join(&old_local)).unwrap();

    // 续存：同 URL 本次下载成功但字节已变（PNG_B），虚拟列表复用 idx0 提交新轮次。
    let new_round = ChatRound {
        index: 0,
        question: format!("看图回答。\n![参考图]({url_a})"),
        answer: vec![
            ChatBlock {
                kind: "paragraph".to_string(),
                text: "新图完整回答。".to_string(),
                ..Default::default()
            },
            ChatBlock {
                kind: "image".to_string(),
                url: Some(url_a.to_string()),
                alt: Some("新参考图".to_string()),
                ..Default::default()
            },
        ],
    };
    let second_payload = payload_with_images(conv, vec![new_round.clone()], &[(url_a, PNG_B_DATA_URL)]);
    let second = backend.save_capture(&second_payload, &mut |_| {}).unwrap();
    assert_eq!(second.accepted, 1);
    assert!(second.failed.is_empty(), "新图应成功解析而非失败：{:?}", second.failed);
    assert_eq!(article_count(&backend), 1, "同会话仍是一条");

    let after = backend.item_chat(&id).unwrap().unwrap();
    assert_eq!(after.rounds.len(), 2, "旧轮与同 URL 新图轮次都要保留：{:?}", after.rounds);
    assert_eq!(after.rounds[0], before.rounds[0], "旧轮提问、回答、本地路径必须原样保留");
    assert_eq!(after.rounds[0].question, before.rounds[0].question);
    assert_eq!(
        after.rounds[0]
            .answer
            .iter()
            .find(|b| b.kind == "image")
            .and_then(|b| b.local_path.as_deref()),
        Some(old_local.as_str()),
        "旧轮回答图片本地路径不得被全归档 mapping 回写成新图路径"
    );
    assert_eq!(
        std::fs::read(dir.join(&old_local)).unwrap(),
        old_bytes_before,
        "旧本地图文件字节必须原样保留"
    );

    let new_local = after.rounds[1]
        .answer
        .iter()
        .find(|b| b.kind == "image")
        .and_then(|b| b.local_path.clone())
        .expect("新轮回答图片应本地落盘");
    assert_eq!(new_local, "files/inline/ad03defc.png", "新图应按自身内容哈希落不同文件");
    assert_ne!(new_local, old_local);
    assert!(dir.join(&new_local).is_file(), "新轮本地文件必须真实存在：{new_local}");
    let new_file_bytes = std::fs::read(dir.join(&new_local)).unwrap();
    assert_ne!(new_file_bytes, old_bytes_before, "新本地文件字节应与旧文件不同");
    assert!(
        after.rounds[1].question.contains(&new_local),
        "新轮提问应指向新本地路径而非外链：{}",
        after.rounds[1].question
    );
    assert!(!after.rounds[1].question.contains(url_a), "新轮提问不得残留外链：{}", after.rounds[1].question);
    assert_eq!(after.rounds[1].index, 1);

    let item = backend.item(&id).unwrap();
    assert!(item.inline_images.iter().any(|img| img.path == old_local));
    assert!(item.inline_images.iter().any(|img| img.path == new_local));
    let markdown = std::fs::read_to_string(dir.join("files/content.md")).unwrap();
    assert!(markdown.contains(&format!("![旧参考图]({old_local})")), "旧轮正文应保留旧本地图：{markdown}");
    assert!(markdown.contains(&format!("![新参考图]({new_local})")), "新轮正文应指向新本地图：{markdown}");
    assert!(!markdown.contains(&format!("]({url_a})")), "正文不得残留该外链：{markdown}");
    assert_eq!(markdown.matches("## 第 1 轮").count(), 1);
    assert_eq!(markdown.matches("## 第 2 轮").count(), 1);
    let round0_md = markdown.split("## 第 2 轮").next().unwrap();
    assert!(round0_md.contains(&format!("![旧参考图]({old_local})")));
    assert!(!round0_md.contains(&new_local), "旧轮正文不得被映射到新本地图：{round0_md}");

    // 重复保存同 payload：轮次、旧/新本地图与正文必须稳定，且判定已是最新。
    let third = backend.save_capture(&second_payload, &mut |_| {}).unwrap();
    assert_eq!(third.duplicates, 1, "重复保存应判定为已是最新");
    assert_eq!(third.items, vec![id.clone()]);
    let after_again = backend.item_chat(&id).unwrap().unwrap();
    assert_eq!(after_again.rounds, after.rounds, "重复保存轮次必须稳定");
    assert_eq!(std::fs::read(dir.join(&old_local)).unwrap(), old_bytes_before);
    assert_eq!(std::fs::read(dir.join(&new_local)).unwrap(), new_file_bytes);
    let markdown_again = std::fs::read_to_string(dir.join("files/content.md")).unwrap();
    assert_eq!(markdown_again, markdown, "重复保存正文必须逐字稳定");
}

#[test]
fn scoped_chat_ranges_save_independently_and_dedupe_only_within_same_scope() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();

    let rounds = vec![
        text_round(0, "第一问：怎么画拱廊？", "第一答：先定海平线和消失点。"),
        text_round(1, "第二问：影子怎么算？", "第二答：用太阳高度角计算投影长度。"),
    ];
    let whole_archive = archive(rounds.clone(), "whole", None);
    let first = backend
        .save_capture(&payload_for(whole_archive.clone(), false), &mut |_| {})
        .unwrap();
    assert_eq!(first.accepted, 1);
    let whole_id = first.items[0].clone();
    let whole_dir = item_dir(&root, &whole_id);
    let whole_md_before = std::fs::read_to_string(whole_dir.join("files/content.md")).unwrap();
    let whole_chat_before = backend.item_chat(&whole_id).unwrap().unwrap();

    // 整场正文上已有高亮/批注：任何范围保存都不得碰它。
    let quote = "第一答：先定海平线和消失点。";
    let start = whole_md_before.find(quote).expect("整场正文应包含第一答");
    let highlight = Highlight {
        id: "hl_chat_scope_whole".to_string(),
        start,
        end: start + quote.len(),
        quote: quote.to_string(),
        color: "yellow".to_string(),
        note: "整场对话的旧批注".to_string(),
        created_at: 1_700_000_000_000,
        ..Default::default()
    };
    backend
        .patch(
            &whole_id,
            &Patch {
                highlights: Some(vec![highlight.clone()]),
                ..Default::default()
            },
        )
        .unwrap();
    let whole_item_before = backend.item(&whole_id).unwrap();
    assert_eq!(whole_item_before.highlights, vec![highlight.clone()]);

    // 1) 仅存 AI 回答（question 清空，scope=answer）：独立条目，带来源与范围。
    let mut answer_round = rounds[0].clone();
    answer_round.question.clear();
    let answer_archive = archive(vec![answer_round], "answer", None);
    let answer_payload = payload_for(answer_archive.clone(), false);
    let answer = backend.save_capture(&answer_payload, &mut |_| {}).unwrap();
    assert_eq!(answer.accepted, 1, "单答应独立入库，不得误判重复或重抓");
    assert_eq!(answer.duplicates, 0);
    let answer_id = answer.items[0].clone();
    assert_ne!(answer_id, whole_id);
    assert_eq!(article_count(&backend), 2);
    let answer_chat = backend.item_chat(&answer_id).unwrap().unwrap();
    assert_eq!(answer_chat.scope, "answer");
    assert_eq!(answer_chat.platform, "deepseek");
    assert_eq!(answer_chat.source_url, CONV_URL);
    assert_eq!(answer_chat.rounds.len(), 1);
    assert_eq!(answer_chat.rounds[0].index, 0);
    assert_eq!(answer_chat.rounds[0].question, "");
    let answer_item = backend.item(&answer_id).unwrap();
    assert_eq!(answer_item.source_url.as_deref(), Some(CONV_URL));
    assert_eq!(answer_item.title, whole_item_before.title);
    let answer_dir = item_dir(&root, &answer_id);
    let answer_md = std::fs::read_to_string(answer_dir.join("files/content.md")).unwrap();
    assert_eq!(answer_md, render_markdown(&answer_archive));

    // 2) 存这一轮（问+答，scope=round）：独立条目，不与单答或整场合并。
    let round_archive = archive(vec![rounds[1].clone()], "round", None);
    let round_report = backend
        .save_capture(&payload_for(round_archive.clone(), false), &mut |_| {})
        .unwrap();
    assert_eq!(round_report.accepted, 1);
    let round_id = round_report.items[0].clone();
    assert_ne!(round_id, whole_id);
    assert_ne!(round_id, answer_id);
    assert_eq!(article_count(&backend), 3);
    let round_chat = backend.item_chat(&round_id).unwrap().unwrap();
    assert_eq!(round_chat.scope, "round");
    assert_eq!(round_chat.rounds.len(), 1);
    assert_eq!(round_chat.rounds[0].index, 1);
    assert_eq!(round_chat.rounds[0].question, rounds[1].question);
    let round_dir = item_dir(&root, &round_id);
    assert_eq!(
        std::fs::read_to_string(round_dir.join("files/content.md")).unwrap(),
        render_markdown(&round_archive)
    );

    // 3) 勾选全部轮次（scope=selected）：正文与整场逐字相同，但范围不同必须独立保存。
    let selected_archive = archive(rounds.clone(), "selected", None);
    let selected_report = backend
        .save_capture(&payload_for(selected_archive.clone(), false), &mut |_| {})
        .unwrap();
    assert_eq!(selected_report.accepted, 1, "选轮范围不得被整场条目跨范围去重");
    assert_eq!(selected_report.duplicates, 0);
    let selected_id = selected_report.items[0].clone();
    assert_ne!(selected_id, whole_id);
    assert_ne!(selected_id, answer_id);
    assert_ne!(selected_id, round_id);
    assert_eq!(article_count(&backend), 4);
    let selected_chat = backend.item_chat(&selected_id).unwrap().unwrap();
    assert_eq!(selected_chat.scope, "selected");
    assert_eq!(selected_chat.rounds.len(), 2);
    let selected_dir = item_dir(&root, &selected_id);
    assert_eq!(
        std::fs::read_to_string(selected_dir.join("files/content.md")).unwrap(),
        whole_md_before,
        "选轮全部轮次时正文与整场相同，但仍是独立条目"
    );

    // 4) 划选片段（scope=clip）：独立条目，带来源与片段引用。
    let mut clip_archive = archive(
        vec![ChatRound {
            index: 1,
            question: String::new(),
            answer: vec![ChatBlock {
                kind: "paragraph".to_string(),
                text: "第二答：用太阳高度角计算投影长度。".to_string(),
                ..Default::default()
            }],
        }],
        "clip",
        None,
    );
    clip_archive.clip = Some("用太阳高度角计算投影长度".to_string());
    let clip_report = backend
        .save_capture(&payload_for(clip_archive.clone(), false), &mut |_| {})
        .unwrap();
    assert_eq!(clip_report.accepted, 1);
    let clip_id = clip_report.items[0].clone();
    assert_ne!(clip_id, whole_id);
    assert_ne!(clip_id, answer_id);
    assert_ne!(clip_id, round_id);
    assert_ne!(clip_id, selected_id);
    assert_eq!(article_count(&backend), 5);
    let clip_chat = backend.item_chat(&clip_id).unwrap().unwrap();
    assert_eq!(clip_chat.scope, "clip");
    assert_eq!(clip_chat.source_url, CONV_URL);
    let clip_dir = item_dir(&root, &clip_id);
    let clip_md = std::fs::read_to_string(clip_dir.join("files/content.md")).unwrap();
    assert_eq!(clip_md, render_markdown(&clip_archive));
    assert!(clip_md.contains("> 用太阳高度角计算投影长度"));
    assert_eq!(
        backend.item(&clip_id).unwrap().source_url.as_deref(),
        Some(CONV_URL)
    );

    // 5) 同范围重复保存沿用既有契约：返回 duplicates=1 指向本范围条目，不新增、不串到其他范围。
    let answer_again = backend
        .save_capture(&payload_for(answer_archive.clone(), false), &mut |_| {})
        .unwrap();
    assert_eq!(answer_again.duplicates, 1);
    assert_eq!(answer_again.items, vec![answer_id.clone()]);
    let round_again = backend
        .save_capture(&payload_for(round_archive.clone(), false), &mut |_| {})
        .unwrap();
    assert_eq!(round_again.duplicates, 1);
    assert_eq!(round_again.items, vec![round_id.clone()]);
    let selected_again = backend
        .save_capture(&payload_for(selected_archive.clone(), false), &mut |_| {})
        .unwrap();
    assert_eq!(selected_again.duplicates, 1);
    assert_eq!(selected_again.items, vec![selected_id.clone()]);
    let clip_again = backend
        .save_capture(&payload_for(clip_archive.clone(), false), &mut |_| {})
        .unwrap();
    assert_eq!(clip_again.duplicates, 1);
    assert_eq!(clip_again.items, vec![clip_id.clone()]);
    assert_eq!(article_count(&backend), 5, "同范围去重不得新增条目");

    // 6) 同范围不同内容独立保存（另一个单答），不替换已有单答。
    let mut third_answer_round = round_second();
    third_answer_round.question.clear();
    let third_archive = archive(vec![third_answer_round], "answer", None);
    let third = backend
        .save_capture(&payload_for(third_archive.clone(), false), &mut |_| {})
        .unwrap();
    assert_eq!(third.accepted, 1);
    let third_id = third.items[0].clone();
    assert_ne!(third_id, answer_id);
    assert_ne!(third_id, whole_id);
    assert_eq!(article_count(&backend), 6);
    assert_eq!(
        backend.item_chat(&third_id).unwrap().unwrap().scope,
        "answer"
    );
    assert_eq!(
        std::fs::read_to_string(item_dir(&root, &answer_id).join("files/content.md")).unwrap(),
        answer_md,
        "旧单答原文必须保持不变"
    );

    // 7) 整场条目全程未被替换/改正文/改 chat/动批注。
    let whole_after = backend.item(&whole_id).unwrap();
    assert_eq!(whole_after.highlights, vec![highlight]);
    assert_eq!(whole_after.sha256, whole_item_before.sha256);
    assert_eq!(whole_after.bytes, whole_item_before.bytes);
    assert_eq!(
        std::fs::read_to_string(whole_dir.join("files/content.md")).unwrap(),
        whole_md_before
    );
    assert_eq!(backend.item_chat(&whole_id).unwrap().unwrap(), whole_chat_before);
    assert_eq!(article_count(&backend), 6);
}

#[test]
fn whole_saved_after_scoped_items_creates_and_continues_whole_only() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();
    let rounds = vec![
        text_round(0, "第一问", "第一答"),
        text_round(1, "第二问", "第二答"),
    ];

    // 反向顺序：先存勾选全部轮次（与整场正文逐字相同），再存整场。
    let selected_archive = archive(rounds.clone(), "selected", None);
    let selected = backend
        .save_capture(&payload_for(selected_archive.clone(), false), &mut |_| {})
        .unwrap();
    assert_eq!(selected.accepted, 1);
    let selected_id = selected.items[0].clone();
    let selected_dir = item_dir(&root, &selected_id);
    let selected_md_before =
        std::fs::read_to_string(selected_dir.join("files/content.md")).unwrap();
    let selected_chat_before = backend.item_chat(&selected_id).unwrap().unwrap();

    let whole_archive = archive(rounds.clone(), "whole", None);
    let whole = backend
        .save_capture(&payload_for(whole_archive.clone(), false), &mut |_| {})
        .unwrap();
    assert_eq!(whole.accepted, 1, "反向顺序下整场必须独立新建整场条目");
    assert_eq!(whole.duplicates, 0);
    let whole_id = whole.items[0].clone();
    assert_ne!(whole_id, selected_id);
    assert_eq!(article_count(&backend), 2);
    let whole_chat = backend.item_chat(&whole_id).unwrap().unwrap();
    assert_eq!(whole_chat.scope, "whole");
    assert_eq!(whole_chat.rounds.len(), 2);
    assert_eq!(
        std::fs::read_to_string(item_dir(&root, &whole_id).join("files/content.md")).unwrap(),
        selected_md_before
    );

    // 整场续存只更新整场条目，选轮条目保持原样。
    let mut continued = rounds.clone();
    continued.push(text_round(2, "第三问", "第三答"));
    let continuation = backend
        .save_capture(
            &payload_for(archive(continued, "whole", None), false),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(continuation.accepted, 1);
    assert_eq!(continuation.items, vec![whole_id.clone()]);
    assert_eq!(article_count(&backend), 2, "整场续存不得新增或替换选轮条目");
    let whole_after = backend.item_chat(&whole_id).unwrap().unwrap();
    assert_eq!(whole_after.rounds.len(), 3);
    assert_eq!(whole_after.scope, "whole");
    assert_eq!(backend.item_chat(&selected_id).unwrap().unwrap(), selected_chat_before);
    assert_eq!(
        std::fs::read_to_string(selected_dir.join("files/content.md")).unwrap(),
        selected_md_before
    );
}

#[test]
fn scoped_chat_duplicate_with_localized_image_dedupes_and_keeps_ranges_isolated() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();

    // 先存带回答生成图的整场对话。
    let whole = backend
        .save_capture(
            &payload_for(archive(vec![round_two(), round_second()], "whole", None), true),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(whole.accepted, 1);
    let whole_id = whole.items[0].clone();
    let whole_dir = item_dir(&root, &whole_id);
    let whole_md_before = std::fs::read_to_string(whole_dir.join("files/content.md")).unwrap();
    let whole_chat_before = backend.item_chat(&whole_id).unwrap().unwrap();
    let whole_local = whole_chat_before.rounds[0].answer[2]
        .local_path
        .clone()
        .expect("整场回答图片应本地落盘");
    assert!(whole_md_before.contains(&whole_local));

    // 仅存包含同一张本地化生成图的 AI 回答：独立条目，图片落盘到自己的条目目录。
    let mut answer_round = round_two();
    answer_round.question.clear();
    let answer_archive = archive(vec![answer_round], "answer", None);
    let answer_payload = payload_for(answer_archive.clone(), true);
    let answer = backend.save_capture(&answer_payload, &mut |_| {}).unwrap();
    assert_eq!(answer.accepted, 1);
    let answer_id = answer.items[0].clone();
    assert_ne!(answer_id, whole_id);
    assert_eq!(article_count(&backend), 2);
    let answer_dir = item_dir(&root, &answer_id);
    let answer_md = std::fs::read_to_string(answer_dir.join("files/content.md")).unwrap();
    let answer_chat = backend.item_chat(&answer_id).unwrap().unwrap();
    assert_eq!(answer_chat.scope, "answer");
    let answer_local = answer_chat.rounds[0].answer[2]
        .local_path
        .clone()
        .expect("单答图片也应本地落盘");
    assert!(answer_local.starts_with("files/inline/"));
    assert!(answer_dir.join(&answer_local).is_file());
    assert!(!answer_md.contains(IMAGE_URL), "单答正文应指向本地图片");
    assert_eq!(answer_chat.rounds[0].answer[2].url.as_deref(), Some(IMAGE_URL));
    assert_eq!(answer_chat.rounds[0].answer[2].prompt.as_deref(), Some(PROMPT));

    // 同范围同内容重复保存（图片已本地化，存储哈希含本地路径）仍按既有契约去重。
    let repeat = backend.save_capture(&answer_payload, &mut |_| {}).unwrap();
    assert_eq!(repeat.duplicates, 1, "带本地化图片的同范围重存应判重复");
    assert_eq!(repeat.items, vec![answer_id.clone()]);
    assert_eq!(article_count(&backend), 2);
    assert_eq!(
        std::fs::read_to_string(answer_dir.join("files/content.md")).unwrap(),
        answer_md
    );

    // 整场原文、图片路径与归档保持原样。
    assert_eq!(
        std::fs::read_to_string(whole_dir.join("files/content.md")).unwrap(),
        whole_md_before
    );
    assert_eq!(backend.item_chat(&whole_id).unwrap().unwrap(), whole_chat_before);
    assert!(whole_dir.join(&whole_local).is_file());
}

#[test]
fn chat_payload_refresh_or_recapture_overwrite_never_replaces_whole_article() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();

    let whole = backend
        .save_capture(
            &payload_for(
                archive(vec![text_round(0, "整场问", "整场答")], "whole", None),
                false,
            ),
            &mut |_| {},
        )
        .unwrap();
    let whole_id = whole.items[0].clone();
    let whole_dir = item_dir(&root, &whole_id);
    let whole_md_before = std::fs::read_to_string(whole_dir.join("files/content.md")).unwrap();
    let whole_chat_before = backend.item_chat(&whole_id).unwrap().unwrap();

    // 即使载荷携带 refresh=true，单答也只能独立保存，绝不覆盖已存整场。
    let mut answer_payload = payload_for(
        archive(vec![text_round(0, "", "单答回答")], "answer", None),
        false,
    );
    answer_payload.refresh = true;
    let answer = backend.save_capture(&answer_payload, &mut |_| {}).unwrap();
    assert_eq!(answer.accepted, 1);
    let answer_id = answer.items[0].clone();
    assert_ne!(answer_id, whole_id);
    assert_eq!(article_count(&backend), 2);
    assert_eq!(
        std::fs::read_to_string(whole_dir.join("files/content.md")).unwrap(),
        whole_md_before
    );
    assert_eq!(backend.item_chat(&whole_id).unwrap().unwrap(), whole_chat_before);

    // 普通文章重抓覆盖 API 直接命中 AI 对话条目时也必须拒绝，不得出现正文与 chat 撕裂。
    let overwrite_payload = payload_for(
        archive(vec![text_round(0, "", "试图覆盖整场")], "answer", None),
        false,
    );
    let result = backend.apply_article_recapture(
        &whole_id,
        &overwrite_payload,
        fullfold_core::recapture::RecaptureChoice::Overwrite,
        &mut |_| {},
    );
    assert!(result.is_err(), "AI 对话不得按普通文章重抓覆盖");
    assert_eq!(
        std::fs::read_to_string(whole_dir.join("files/content.md")).unwrap(),
        whole_md_before,
        "拒绝后整场原文必须保持原样"
    );
    assert_eq!(backend.item_chat(&whole_id).unwrap().unwrap(), whole_chat_before);
    assert_eq!(article_count(&backend), 2);
    assert_eq!(
        backend.item_chat(&answer_id).unwrap().unwrap().scope,
        "answer"
    );
}


fn plain_payload_for(url: &str, title: &str, markdown: &str) -> CapturePayload {
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: url.to_string(),
            title: title.to_string(),
            site: "example.test".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: String::new(),
            text: markdown.to_string(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    }
}

#[test]
fn plain_article_refresh_or_recapture_never_overwrites_existing_chat_item() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();

    let chat = backend
        .save_capture(
            &payload_for(
                archive(vec![text_round(0, "对话提问", "对话回答"), text_round(1, "第二问", "第二答")], "whole", None),
                false,
            ),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(chat.accepted, 1);
    let chat_id = chat.items[0].clone();
    let chat_dir = item_dir(&root, &chat_id);
    let chat_md_before = std::fs::read_to_string(chat_dir.join("files/content.md")).unwrap();
    let chat_before = backend.item_chat(&chat_id).unwrap().unwrap();
    let chat_item_before = backend.item(&chat_id).unwrap();

    // 反方向：已存整场对话，再剪同 URL 的普通网页并强制 refresh，必须独立新建普通条目。
    let plain = plain_payload_for(CONV_URL, "普通网页标题", "# 普通网页标题\n\n普通网页正文第一段。");
    let mut plain_refresh = plain.clone();
    plain_refresh.refresh = true;
    let saved = backend
        .save_capture(&plain_refresh, &mut |_| {})
        .unwrap();
    assert_eq!(saved.accepted, 1, "普通网页强制重抓不得把 AI 对话条目当普通网页覆盖");
    assert_eq!(saved.duplicates, 0);
    let plain_id = saved.items[0].clone();
    assert_ne!(plain_id, chat_id, "同 URL 普通条目与 AI 对话必须独立并存");
    assert_eq!(article_count(&backend), 2);
    assert!(backend.item_chat(&plain_id).unwrap().is_none());
    assert!(backend.item_chat(&chat_id).unwrap().unwrap() == chat_before);
    assert_eq!(
        std::fs::read_to_string(chat_dir.join("files/content.md")).unwrap(),
        chat_md_before,
        "普通网页强制重抓后对话正文必须保持原样"
    );
    let chat_item_after = backend.item(&chat_id).unwrap();
    assert_eq!(chat_item_after.sha256, chat_item_before.sha256);
    assert_eq!(chat_item_after.bytes, chat_item_before.bytes);
    assert_eq!(chat_item_after.title, chat_item_before.title);
    assert_eq!(chat_item_after.source_url, chat_item_before.source_url);

    // 普通网页之间仍保留强制重抓与高亮语义：只更新普通条目，不碰同 URL 的对话条目。
    let plain_dir = item_dir(&root, &plain_id);
    let plain_md_before = std::fs::read_to_string(plain_dir.join("files/content.md")).unwrap();
    let quote = "普通网页正文第一段。";
    let start = plain_md_before.find(quote).expect("普通正文应存在");
    let highlight = Highlight {
        id: "hl_plain_same_url".to_string(),
        start,
        end: start + quote.len(),
        quote: quote.to_string(),
        color: "yellow".to_string(),
        note: "普通网页批注".to_string(),
        prefix: String::new(),
        suffix: String::new(),
        created_at: 1_700_000_000_000,
        ..Default::default()
    };
    backend
        .patch(
            &plain_id,
            &Patch {
                highlights: Some(vec![highlight.clone()]),
                ..Default::default()
            },
        )
        .unwrap();
    let changed_markdown = "# 普通网页标题\n\n普通网页正文第一段。\n\n更新补充。";
    let mut changed = plain_payload_for(CONV_URL, "普通网页标题（更新）", changed_markdown);
    let preview = backend
        .preview_article_recapture(&plain_id, &changed)
        .unwrap();
    assert!(preview.has_any_changes());
    changed.refresh = true;
    let refreshed = backend.save_capture(&changed, &mut |_| {}).unwrap();
    assert_eq!(refreshed.items, vec![plain_id.clone()]);
    assert_eq!(article_count(&backend), 2);
    assert_eq!(
        std::fs::read_to_string(plain_dir.join("files/content.md")).unwrap(),
        changed_markdown
    );
    let plain_after = backend.item(&plain_id).unwrap();
    assert_eq!(plain_after.title, "普通网页标题（更新）");
    assert_eq!(plain_after.highlights.len(), 1, "普通网页重抓必须保留批注");
    let kept = &plain_after.highlights[0];
    assert_eq!(kept.id, highlight.id);
    assert_eq!(kept.quote, highlight.quote);
    assert_eq!(kept.start, highlight.start);
    assert_eq!(kept.end, highlight.end);
    assert_eq!(kept.note, highlight.note);
    assert_eq!(kept.color, highlight.color);
    assert_eq!(
        std::fs::read_to_string(chat_dir.join("files/content.md")).unwrap(),
        chat_md_before
    );
    assert_eq!(backend.item_chat(&chat_id).unwrap().unwrap(), chat_before);
}

#[test]
fn recapture_preview_and_apply_reject_cross_type_plain_and_ai_chat() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();
    let chat_payload = payload_for(
        archive(vec![text_round(0, "对话问", "对话答")], "whole", None),
        false,
    );
    let chat = backend.save_capture(&chat_payload, &mut |_| {}).unwrap();
    let chat_id = chat.items[0].clone();
    let chat_dir = item_dir(&root, &chat_id);
    let chat_md_before = std::fs::read_to_string(chat_dir.join("files/content.md")).unwrap();
    let chat_before = backend.item_chat(&chat_id).unwrap().unwrap();

    let plain = plain_payload_for(CONV_URL, "普通网页", "# 普通网页\n\n另一段普通正文。");
    assert!(
        backend.preview_article_recapture(&chat_id, &plain).is_err(),
        "普通网页不得以 AI 对话条目做重抓预演"
    );
    for choice in [
        fullfold_core::recapture::RecaptureChoice::Overwrite,
        fullfold_core::recapture::RecaptureChoice::CreateNew,
    ] {
        assert!(
            backend
                .apply_article_recapture(&chat_id, &plain, choice, &mut |_| {})
                .is_err(),
            "普通网页重抓应用不得指向 AI 对话条目"
        );
        assert_eq!(article_count(&backend), 1);
        assert_eq!(
            std::fs::read_to_string(chat_dir.join("files/content.md")).unwrap(),
            chat_md_before
        );
        assert_eq!(backend.item_chat(&chat_id).unwrap().unwrap(), chat_before);
    }

    // 反方向：先有普通条目，再拿同 URL AI 对话载荷做预演/重抓也必须拒绝，普通条目保持原样。
    let tmp2 = tempfile::tempdir().unwrap();
    let root2 = tmp2.path().join("library");
    let backend2 = Fullfold::open(&root2).unwrap();
    let plain_first = backend2.save_capture(&plain, &mut |_| {}).unwrap();
    let plain_id = plain_first.items[0].clone();
    let plain_dir = item_dir(&root2, &plain_id);
    let plain_md_before = std::fs::read_to_string(plain_dir.join("files/content.md")).unwrap();
    let plain_item_before = backend2.item(&plain_id).unwrap();
    assert!(
        backend2
            .preview_article_recapture(&plain_id, &chat_payload)
            .is_err(),
        "AI 对话载荷不得以普通条目做重抓预演"
    );
    for choice in [
        fullfold_core::recapture::RecaptureChoice::Overwrite,
        fullfold_core::recapture::RecaptureChoice::CreateNew,
    ] {
        assert!(
            backend2
                .apply_article_recapture(&plain_id, &chat_payload, choice, &mut |_| {})
                .is_err(),
            "AI 对话载荷不得走普通文章重抓落盘"
        );
        assert_eq!(article_count(&backend2), 1);
        assert_eq!(
            std::fs::read_to_string(plain_dir.join("files/content.md")).unwrap(),
            plain_md_before
        );
        let after = backend2.item(&plain_id).unwrap();
        assert_eq!(after.sha256, plain_item_before.sha256);
        assert_eq!(after.bytes, plain_item_before.bytes);
    }
}

#[test]
fn plain_and_chat_coexist_at_same_url_and_plain_refresh_targets_plain_only() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend = Fullfold::open(&root).unwrap();
    let plain = plain_payload_for(CONV_URL, "普通网页", "# 普通网页\n\n普通网页正文。");
    let plain_first = backend.save_capture(&plain, &mut |_| {}).unwrap();
    assert_eq!(plain_first.accepted, 1);
    let plain_id = plain_first.items[0].clone();
    let plain_dir = item_dir(&root, &plain_id);
    let plain_md_before = std::fs::read_to_string(plain_dir.join("files/content.md")).unwrap();

    // 同 URL 再存整场 AI 对话：独立新建，普通条目原样保留。
    let chat_payload = payload_for(
        archive(vec![text_round(0, "对话问", "对话答")], "whole", None),
        false,
    );
    let chat = backend.save_capture(&chat_payload, &mut |_| {}).unwrap();
    assert_eq!(chat.accepted, 1);
    let chat_id = chat.items[0].clone();
    assert_ne!(chat_id, plain_id);
    assert_eq!(article_count(&backend), 2);
    assert_eq!(
        std::fs::read_to_string(plain_dir.join("files/content.md")).unwrap(),
        plain_md_before
    );
    let chat_before = backend.item_chat(&chat_id).unwrap().unwrap();
    let chat_dir = item_dir(&root, &chat_id);
    let chat_md_before = std::fs::read_to_string(chat_dir.join("files/content.md")).unwrap();

    // 并存时普通网页强制重抓必须命中普通条目，而非同 URL 较新的 AI 对话条目。
    let mut changed = plain_payload_for(CONV_URL, "普通网页（更新）", "# 普通网页\n\n改写后的普通正文。");
    changed.refresh = true;
    let refreshed = backend.save_capture(&changed, &mut |_| {}).unwrap();
    assert_eq!(refreshed.items, vec![plain_id.clone()]);
    assert_eq!(article_count(&backend), 2);
    assert_eq!(
        std::fs::read_to_string(plain_dir.join("files/content.md")).unwrap(),
        "# 普通网页\n\n改写后的普通正文。"
    );
    assert_eq!(
        std::fs::read_to_string(chat_dir.join("files/content.md")).unwrap(),
        chat_md_before
    );
    assert_eq!(backend.item_chat(&chat_id).unwrap().unwrap(), chat_before);

    // 同 URL 再存相同普通网页（当前普通条目正文）命中普通条目去重，而不是对话条目。
    changed.refresh = false;
    let plain_again = backend.save_capture(&changed, &mut |_| {}).unwrap();
    assert_eq!(plain_again.accepted, 0);
    assert_eq!(plain_again.duplicates, 1);
    assert_eq!(plain_again.items, vec![plain_id.clone()]);
    assert_eq!(backend.item_chat(&chat_id).unwrap().unwrap(), chat_before);
    assert_eq!(article_count(&backend), 2);
}

#[test]
fn trashed_chat_items_never_block_or_echo_as_live_duplicates() {
    let cases: Vec<(&str, ChatArchive)> = vec![
        (
            "whole",
            archive(
                vec![text_round(0, "整场问", "整场答"), text_round(1, "第二问", "第二答")],
                "whole",
                None,
            ),
        ),
        (
            "answer",
            archive(vec![text_round(0, "", "单答回答")], "answer", None),
        ),
        (
            "selected",
            archive(
                vec![text_round(0, "选轮一问", "选轮一答"), text_round(1, "选轮二问", "选轮二答")],
                "selected",
                None,
            ),
        ),
    ];
    for (label, archive_value) in cases {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let backend = Fullfold::open(&root).unwrap();
        let payload = payload_for(archive_value, false);
        let first = backend.save_capture(&payload, &mut |_| {}).unwrap();
        assert_eq!(first.accepted, 1, "{label} 首存应成功");
        let trash_id = first.items[0].clone();
        let trash_dir = root.join(".fullfold").join("trash").join(&trash_id);
        let expected_dir = item_dir(&root, &trash_id);
        let md_before = std::fs::read_to_string(expected_dir.join("files/content.md")).unwrap();
        let chat_before = backend.item_chat(&trash_id).unwrap().unwrap();

        backend.trash(std::slice::from_ref(&trash_id)).unwrap();
        let deleted_at = backend.item(&trash_id).unwrap().deleted_at;
        assert!(deleted_at.is_some(), "{label} 应已移入回收站");
        assert_eq!(backend.counts().unwrap().all, 0);
        assert_eq!(backend.counts().unwrap().trashed, 1);
        assert!(trash_dir.join("item.json").is_file());
        let trash_item_raw_before = std::fs::read_to_string(trash_dir.join("item.json")).unwrap();
        let trash_md_before = std::fs::read_to_string(trash_dir.join("files/content.md")).unwrap();
        assert_eq!(trash_md_before, md_before);

        // 同载荷再存：不得把不可见的回收站条目当重复，也不得恢复/改写它；应新建可见条目。
        let second = backend.save_capture(&payload, &mut |_| {}).unwrap();
        assert_eq!(second.accepted, 1, "{label} 回收站后的同载荷重存应新建可见条目");
        assert_eq!(second.duplicates, 0, "{label} 不得把回收站条目报成已存在");
        let live_id = second.items[0].clone();
        assert_ne!(live_id, trash_id, "{label} 新存必须得到新条目 ID");
        assert_eq!(article_count(&backend), 1, "{label} 新条目必须可见");
        assert_eq!(backend.counts().unwrap().all, 1);
        assert_eq!(backend.counts().unwrap().trashed, 1, "{label} 不得清理或恢复回收站条目");
        assert!(backend.item(&live_id).unwrap().deleted_at.is_none());
        assert_eq!(
            backend.item(&trash_id).unwrap().deleted_at,
            deleted_at,
            "{label} 回收站条目的删除时间不得被改写"
        );
        assert_eq!(
            std::fs::read_to_string(trash_dir.join("item.json")).unwrap(),
            trash_item_raw_before,
            "{label} 回收站条目元数据必须保持原样"
        );
        assert_eq!(
            std::fs::read_to_string(trash_dir.join("files/content.md")).unwrap(),
            trash_md_before,
            "{label} 回收站条目正文必须保持原样"
        );
        assert_eq!(backend.item_chat(&trash_id).unwrap().unwrap(), chat_before);

        let visible = backend
            .query(&Filter::default(), Sort::AddedDesc, 0, 50)
            .unwrap();
        assert_eq!(visible.items.len(), 1, "{label} 列表只应看到新存的可见条目");
        assert_eq!(visible.items[0].id, live_id);

        // 再次保存应去重到新存的可见条目，而非回收站条目。
        let third = backend.save_capture(&payload, &mut |_| {}).unwrap();
        assert_eq!(third.accepted, 0, "{label} 再次保存应判重复");
        assert_eq!(third.duplicates, 1);
        assert_eq!(third.items, vec![live_id.clone()], "{label} 重复提示应指向可见新条目");
        assert_eq!(article_count(&backend), 1);
        assert_eq!(backend.counts().unwrap().all, 1);
        assert_eq!(backend.counts().unwrap().trashed, 1);
        assert_eq!(
            std::fs::read_to_string(trash_dir.join("item.json")).unwrap(),
            trash_item_raw_before
        );
        assert_eq!(
            std::fs::read_to_string(trash_dir.join("files/content.md")).unwrap(),
            trash_md_before
        );
        assert_eq!(backend.item(&trash_id).unwrap().deleted_at, deleted_at);
    }
}
