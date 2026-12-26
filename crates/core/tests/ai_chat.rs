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
