//! 产品真实链路回归：真实后台 Worker + 真实 Fullfold 核心库，
//! 验证 AI 对话整场续存/各范围独立保存不会误触普通文章重抓弹窗，普通网页重抓保持原逻辑。

use std::sync::Arc;
use std::time::Duration;

use crate::bg::{Bg, Job, Msg, SharedBackend, library_stamp_parts};
use fullfold_core::chat::{ChatArchive, ChatBlock, ChatRound, render_markdown};
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureReport, CaptureSource, Filter,
    Fullfold, Sort,
};

const CONV_URL: &str = "https://chat.deepseek.com/share/synthetic-ai-chat-gate";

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

fn chat_archive(rounds: Vec<ChatRound>, scope: &str, clip: Option<&str>) -> ChatArchive {
    ChatArchive {
        platform: "deepseek".to_string(),
        platform_label: "DeepSeek".to_string(),
        model: Some("DeepSeek V4".to_string()),
        title: "合成五轮对话".to_string(),
        source_url: CONV_URL.to_string(),
        scope: scope.to_string(),
        rounds,
        clip: clip.map(str::to_string),
        captured_at: "2026-12-26T12:00:00.000Z".to_string(),
        updated_at: "2026-12-26T12:00:00.000Z".to_string(),
    }
}

fn chat_payload(archive: ChatArchive) -> CapturePayload {
    let markdown = render_markdown(&archive);
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: archive.source_url.clone(),
            title: archive.title.clone(),
            site: "chat.deepseek.com".to_string(),
            ..Default::default()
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

fn plain_article(url: &str, title: &str, markdown: &str) -> CapturePayload {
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

fn send_save(
    bg: &Bg,
    stamp: &str,
    payload: CapturePayload,
) -> (Result<CaptureReport, String>, Vec<Msg>) {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    bg.send(Job::SaveCapture {
        library_stamp: stamp.to_string(),
        payload,
        reply: tx,
    });
    let reply = rx.recv_timeout(Duration::from_secs(15)).expect("后台保存必须回包");
    let mut msgs = Vec::new();
    while let Ok(msg) = bg.rx.try_recv() {
        msgs.push(msg);
    }
    (reply, msgs)
}

fn assert_no_recapture_prompt(msgs: &[Msg], context: &str) {
    for msg in msgs {
        assert!(
            !matches!(msg, Msg::RecapturePrompt { .. }),
            "{context} 不得误触普通文章重抓询问弹窗"
        );
    }
}

fn item_count(backend: &SharedBackend) -> usize {
    backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 100)
        .unwrap()
        .items
        .len()
}

#[test]
fn ai_chat_scoped_and_whole_saves_never_trigger_ordinary_recapture_gate() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend: SharedBackend = Arc::new(Fullfold::open(&root).unwrap());
    let info = backend.info();
    let stamp = library_stamp_parts(&info.id, &info.root);
    let bg = Bg::start_with_backend(backend.clone());

    let rounds: Vec<ChatRound> = (0..5)
        .map(|i| {
            text_round(
                i,
                &format!("第 {} 问：合成提问", i + 1),
                &format!("第 {} 答：合成回答内容。", i + 1),
            )
        })
        .collect();

    // 1) 首存整场 5 轮：正常新建，不弹重抓。
    let (first, msgs) = send_save(&bg, &stamp, chat_payload(chat_archive(rounds.clone(), "whole", None)));
    let first = first.expect("首存整场应成功");
    assert_eq!(first.accepted, 1);
    assert_eq!(first.duplicates, 0);
    assert_no_recapture_prompt(&msgs, "首存整场");
    let whole_id = first.items[0].clone();
    let whole_md_before = backend
        .article_markdown_for_export(&whole_id, false, "")
        .unwrap()
        .unwrap();
    let whole_item_before = backend.item(&whole_id).unwrap();
    assert_eq!(item_count(&backend), 1);

    // 2) 整场续存追加第 6 轮：只更新整场，不弹普通重抓。
    let mut six = rounds.clone();
    six.push(text_round(5, "第 6 问：新增轮次", "第 6 答：追加回答。"));
    let (continued, msgs) = send_save(&bg, &stamp, chat_payload(chat_archive(six.clone(), "whole", None)));
    let continued = continued.expect("整场续存应成功");
    assert_eq!(continued.accepted, 1, "整场续存应原地更新整场条目");
    assert_eq!(continued.duplicates, 0);
    assert_eq!(continued.items, vec![whole_id.clone()]);
    assert_no_recapture_prompt(&msgs, "整场续存");
    assert_eq!(item_count(&backend), 1);
    let whole_chat_after_continue = backend.item_chat(&whole_id).unwrap().unwrap();
    assert_eq!(whole_chat_after_continue.rounds.len(), 6);
    let whole_md_after_continue = backend
        .article_markdown_for_export(&whole_id, false, "")
        .unwrap()
        .unwrap();
    assert!(whole_md_after_continue.starts_with(&whole_md_before));

    // 记录整场续存后的基线，后续任何范围保存都不得改动它。
    let whole_baseline_md = whole_md_after_continue;
    let whole_baseline_item = backend.item(&whole_id).unwrap();

    // 3) 仅存这条 AI 回答（第 2 轮，question 清空，scope=answer）。
    let mut answer_round = rounds[1].clone();
    answer_round.question.clear();
    let answer_archive = chat_archive(vec![answer_round], "answer", None);
    let (answer, msgs) = send_save(&bg, &stamp, chat_payload(answer_archive.clone()));
    let answer = answer.expect("单保存应成功");
    assert_eq!(answer.accepted, 1, "单答必须独立新建，不得触发重抓或误判重复");
    assert_eq!(answer.duplicates, 0);
    let answer_id = answer.items[0].clone();
    assert_ne!(answer_id, whole_id);
    assert_no_recapture_prompt(&msgs, "仅存 AI 回答");
    assert_eq!(item_count(&backend), 2);
    assert_eq!(backend.item_chat(&answer_id).unwrap().unwrap().scope, "answer");
    assert_eq!(backend.item(&answer_id).unwrap().source_url.as_deref(), Some(CONV_URL));

    // 4) 存这一轮（问 + 答，第 3 轮，scope=round）。
    let round_archive = chat_archive(vec![rounds[2].clone()], "round", None);
    let (round_report, msgs) = send_save(&bg, &stamp, chat_payload(round_archive));
    let round_report = round_report.expect("单轮问答保存应成功");
    assert_eq!(round_report.accepted, 1);
    let round_id = round_report.items[0].clone();
    assert_ne!(round_id, whole_id);
    assert_ne!(round_id, answer_id);
    assert_no_recapture_prompt(&msgs, "存这一轮");
    assert_eq!(item_count(&backend), 3);
    assert_eq!(backend.item_chat(&round_id).unwrap().unwrap().scope, "round");

    // 5) 勾选多轮（scope=selected）。
    let selected_archive = chat_archive(vec![rounds[0].clone(), rounds[3].clone()], "selected", None);
    let (selected, msgs) = send_save(&bg, &stamp, chat_payload(selected_archive));
    let selected = selected.expect("选轮保存应成功");
    assert_eq!(selected.accepted, 1);
    let selected_id = selected.items[0].clone();
    assert_ne!(selected_id, whole_id);
    assert_ne!(selected_id, answer_id);
    assert_ne!(selected_id, round_id);
    assert_no_recapture_prompt(&msgs, "选轮保存");
    assert_eq!(item_count(&backend), 4);
    assert_eq!(backend.item_chat(&selected_id).unwrap().unwrap().scope, "selected");

    // 6) 划选片段（scope=clip）。
    let clip_archive = chat_archive(
        vec![ChatRound {
            index: 4,
            question: String::new(),
            answer: vec![ChatBlock {
                kind: "paragraph".to_string(),
                text: "第 5 答中的划选片段".to_string(),
                ..Default::default()
            }],
        }],
        "clip",
        Some("第 5 答中的划选片段"),
    );
    let (clip, msgs) = send_save(&bg, &stamp, chat_payload(clip_archive));
    let clip = clip.expect("划选片段保存应成功");
    assert_eq!(clip.accepted, 1);
    let clip_id = clip.items[0].clone();
    assert_ne!(clip_id, whole_id);
    assert_ne!(clip_id, answer_id);
    assert_no_recapture_prompt(&msgs, "划选片段保存");
    assert_eq!(item_count(&backend), 5);
    assert_eq!(backend.item_chat(&clip_id).unwrap().unwrap().scope, "clip");

    // 7) 同范围重复保存：返回 duplicates=1 指向原单答条目，不新增、不误触重抓。
    let (again, msgs) = send_save(&bg, &stamp, chat_payload(answer_archive));
    let again = again.expect("同范围重存应成功回包");
    assert_eq!(again.accepted, 0);
    assert_eq!(again.duplicates, 1);
    assert_eq!(again.items, vec![answer_id.clone()]);
    assert_no_recapture_prompt(&msgs, "同范围重复保存");
    assert_eq!(item_count(&backend), 5);

    // 8) 整场条目全文、哈希、大小与 chat 结构全程未被任何范围保存替换。
    let whole_after = backend.item(&whole_id).unwrap();
    assert_eq!(
        backend.article_markdown_for_export(&whole_id, false, "").unwrap().unwrap(),
        whole_baseline_md
    );
    assert_eq!(whole_after.sha256, whole_baseline_item.sha256);
    assert_eq!(whole_after.bytes, whole_baseline_item.bytes);
    let whole_chat_final = backend.item_chat(&whole_id).unwrap().unwrap();
    assert_eq!(whole_chat_final.scope, "whole");
    assert_eq!(whole_chat_final.rounds.len(), 6);
    assert_eq!(
        whole_after.source_url.as_deref(),
        Some(CONV_URL),
        "整场来源地址不得被范围保存改写"
    );

    // 9) 普通网页重抓仍保留原逻辑：同来源新内容必须继续弹出 RecapturePrompt 并回重复报告。
    let article_url = "https://example.test/blog/plain-recapture";
    let (plain_first, msgs) =
        send_save(&bg, &stamp, plain_article(article_url, "普通文章", "# 原始正文\n\n旧段落。"));
    let plain_first = plain_first.expect("普通文章首存应成功");
    assert_eq!(plain_first.accepted, 1);
    assert_no_recapture_prompt(&msgs, "普通文章首存");
    let plain_id = plain_first.items[0].clone();
    let (plain_changed, msgs) = send_save(
        &bg,
        &stamp,
        plain_article(article_url, "普通文章（更新）", "# 更新正文\n\n新段落和补充内容。"),
    );
    let plain_changed = plain_changed.expect("普通文章重抓分支应回包");
    assert_eq!(plain_changed.duplicates, 1, "普通网页重抓仍应返回非阻塞重复报告");
    assert_eq!(plain_changed.items, vec![plain_id.clone()]);
    let mut saw_prompt = false;
    for msg in &msgs {
        if let Msg::RecapturePrompt { item_id, payload, preview, .. } = msg {
            saw_prompt = true;
            assert_eq!(item_id, &plain_id);
            assert!(preview.has_any_changes());
            assert!(payload.article.as_ref().is_some_and(|article| article.chat.is_none()));
        }
    }
    assert!(saw_prompt, "普通网页同来源内容变化必须仍弹出重抓询问弹窗");
    assert_eq!(item_count(&backend), 6);

    drop(bg);
    drop(backend);
    std::thread::sleep(Duration::from_millis(50));
}


#[test]
fn plain_gate_after_chat_same_url_creates_independent_plain_and_recaptures_plain_only() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend: SharedBackend = Arc::new(Fullfold::open(&root).unwrap());
    let info = backend.info();
    let stamp = library_stamp_parts(&info.id, &info.root);
    let bg = Bg::start_with_backend(backend.clone());

    let rounds = vec![
        text_round(0, "合成对话问一", "合成对话答一"),
        text_round(1, "合成对话问二", "合成对话答二"),
    ];
    let (chat_first, msgs) = send_save(
        &bg,
        &stamp,
        chat_payload(chat_archive(rounds.clone(), "whole", None)),
    );
    let chat_first = chat_first.expect("AI 对话首存应成功");
    assert_eq!(chat_first.accepted, 1);
    assert_no_recapture_prompt(&msgs, "AI 对话首存");
    let chat_id = chat_first.items[0].clone();
    let chat_md_before = backend
        .article_markdown_for_export(&chat_id, false, "")
        .unwrap()
        .unwrap();
    let chat_before = backend.item_chat(&chat_id).unwrap().unwrap();
    assert_eq!(item_count(&backend), 1);

    // 已存 AI 对话后，同 URL 再剪普通网页：必须独立新建普通条目，不得误命中对话条目弹重抓。
    let (plain_first, msgs) = send_save(
        &bg,
        &stamp,
        plain_article(CONV_URL, "普通网页", "# 普通网页\n\n普通正文第一版。"),
    );
    let plain_first = plain_first.expect("同 URL 普通网页保存应正常回包");
    assert_eq!(plain_first.accepted, 1, "同 URL 普通网页不得被 AI 对话条目吞并");
    assert_eq!(plain_first.duplicates, 0);
    let plain_id = plain_first.items[0].clone();
    assert_ne!(plain_id, chat_id, "普通条目与 AI 对话条目必须独立并存");
    assert_no_recapture_prompt(&msgs, "同 URL 普通网页首存");
    assert_eq!(item_count(&backend), 2);
    assert_eq!(
        backend.article_markdown_for_export(&chat_id, false, "").unwrap().unwrap(),
        chat_md_before
    );
    assert_eq!(backend.item_chat(&chat_id).unwrap().unwrap(), chat_before);

    // 同 URL 普通网页内容更新：重抓询问必须锚定普通条目，而不是 AI 对话条目。
    let (plain_changed, msgs) = send_save(
        &bg,
        &stamp,
        plain_article(CONV_URL, "普通网页（更新）", "# 普通网页\n\n普通正文第二版，内容变化。"),
    );
    let plain_changed = plain_changed.expect("普通网页变化重抓分支应回包");
    assert_eq!(plain_changed.duplicates, 1);
    assert_eq!(plain_changed.items, vec![plain_id.clone()]);
    let mut saw_prompt = false;
    for msg in &msgs {
        if let Msg::RecapturePrompt { item_id, payload, preview, .. } = msg {
            saw_prompt = true;
            assert_eq!(item_id, &plain_id, "重抓询问必须指向同 URL 的普通条目");
            assert!(preview.has_any_changes());
            assert!(payload.article.as_ref().is_some_and(|article| article.chat.is_none()));
        }
    }
    assert!(saw_prompt, "普通网页内容变化仍应弹出重抓询问");
    assert_eq!(item_count(&backend), 2);
    assert_eq!(
        backend.article_markdown_for_export(&chat_id, false, "").unwrap().unwrap(),
        chat_md_before
    );
    assert_eq!(backend.item_chat(&chat_id).unwrap().unwrap(), chat_before);

    // 并存状态下整场续存仍只更新整场对话，普通条目不变。
    let mut continued = rounds;
    continued.push(text_round(2, "合成对话问三", "合成对话答三"));
    let plain_md_before = backend
        .article_markdown_for_export(&plain_id, false, "")
        .unwrap()
        .unwrap();
    let (chat_continued, msgs) = send_save(
        &bg,
        &stamp,
        chat_payload(chat_archive(continued, "whole", None)),
    );
    let chat_continued = chat_continued.expect("并存时整场续存应成功");
    assert_eq!(chat_continued.accepted, 1);
    assert_eq!(chat_continued.items, vec![chat_id.clone()]);
    assert_no_recapture_prompt(&msgs, "并存时整场续存");
    assert_eq!(item_count(&backend), 2);
    assert_eq!(
        backend.article_markdown_for_export(&plain_id, false, "").unwrap().unwrap(),
        plain_md_before
    );

    drop(bg);
    drop(backend);
    std::thread::sleep(Duration::from_millis(50));
}

#[test]
fn plain_first_then_chat_same_url_keeps_chat_independent_and_recapture_targets_plain() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let backend: SharedBackend = Arc::new(Fullfold::open(&root).unwrap());
    let info = backend.info();
    let stamp = library_stamp_parts(&info.id, &info.root);
    let bg = Bg::start_with_backend(backend.clone());

    let (plain_first, msgs) = send_save(
        &bg,
        &stamp,
        plain_article(CONV_URL, "普通网页", "# 普通网页\n\n普通正文第一版。"),
    );
    let plain_first = plain_first.expect("普通网页首存应成功");
    assert_eq!(plain_first.accepted, 1);
    assert_no_recapture_prompt(&msgs, "普通网页首存");
    let plain_id = plain_first.items[0].clone();
    let plain_md_before = backend
        .article_markdown_for_export(&plain_id, false, "")
        .unwrap()
        .unwrap();

    // 同 URL 再存 AI 对话：独立新建，不弹普通重抓，不替换普通条目。
    let (chat_first, msgs) = send_save(
        &bg,
        &stamp,
        chat_payload(chat_archive(
            vec![text_round(0, "对话问", "对话答")],
            "whole",
            None,
        )),
    );
    let chat_first = chat_first.expect("同 URL AI 对话保存应成功");
    assert_eq!(chat_first.accepted, 1);
    let chat_id = chat_first.items[0].clone();
    assert_ne!(chat_id, plain_id);
    assert_no_recapture_prompt(&msgs, "同 URL AI 对话保存");
    assert_eq!(item_count(&backend), 2);
    assert_eq!(
        backend.article_markdown_for_export(&plain_id, false, "").unwrap().unwrap(),
        plain_md_before
    );
    let chat_md_before = backend
        .article_markdown_for_export(&chat_id, false, "")
        .unwrap()
        .unwrap();
    let chat_before = backend.item_chat(&chat_id).unwrap().unwrap();

    // 普通网页变化重抓必须命中普通条目，不能被同 URL 较新的 AI 对话条目截走。
    let (plain_changed, msgs) = send_save(
        &bg,
        &stamp,
        plain_article(CONV_URL, "普通网页（更新）", "# 普通网页\n\n普通正文第二版，内容变化。"),
    );
    let plain_changed = plain_changed.expect("普通网页变化重抓分支应回包");
    assert_eq!(plain_changed.duplicates, 1);
    assert_eq!(plain_changed.items, vec![plain_id.clone()]);
    let mut saw_prompt = false;
    for msg in &msgs {
        if let Msg::RecapturePrompt { item_id, payload, preview, .. } = msg {
            saw_prompt = true;
            assert_eq!(item_id, &plain_id, "重抓询问必须命中普通条目而非同 URL 对话条目");
            assert!(preview.has_any_changes());
            assert!(payload.article.as_ref().is_some_and(|article| article.chat.is_none()));
        }
    }
    assert!(saw_prompt, "普通网页内容变化仍应弹出重抓询问");
    assert_eq!(item_count(&backend), 2);
    assert_eq!(
        backend.article_markdown_for_export(&chat_id, false, "").unwrap().unwrap(),
        chat_md_before
    );
    assert_eq!(backend.item_chat(&chat_id).unwrap().unwrap(), chat_before);

    drop(bg);
    drop(backend);
    std::thread::sleep(Duration::from_millis(50));
}
