//! 事项 296 复工：旧剪藏公开内容有界解析 + fail-closed 隔离 + 重新剪藏提示回归。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use fullfold_core::library_export::LibraryExportOptions;
use fullfold_core::{
    project_public_snapshot_html, project_public_text, Backend, CaptureArticle, CaptureKind,
    CapturePayload, CaptureSource, Filter, Fullfold, ItemId, PublicText, Sort,
    QUARANTINE_NOTICE_TITLE,
};
use sha2::{Digest, Sha256};

const NOTE_ID: &str = "6b2a736d000000000902d745";

fn clean_url() -> String {
    format!("https://www.xiaohongshu.com/explore/{NOTE_ID}")
}

fn deep_encode(value: &str, layers: usize) -> String {
    let bytes = value.as_bytes();
    let mut out = String::new();
    for &byte in bytes {
        out.push('%');
        for _ in 1..layers {
            out.push_str("25");
        }
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02X}");
    }
    out
}

fn sha256_bytes(bytes: &[u8]) -> String {
    hex_lower(&Sha256::digest(bytes))
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn sha256_file(path: &Path) -> String {
    sha256_bytes(&fs::read(path).unwrap())
}

fn item_dir_of(root: &Path, id: &str) -> PathBuf {
    for year in fs::read_dir(root).unwrap().flatten() {
        if !year.file_type().unwrap().is_dir() {
            continue;
        }
        for month in fs::read_dir(year.path()).unwrap().flatten() {
            if !month.file_type().unwrap().is_dir() {
                continue;
            }
            for entry in fs::read_dir(month.path()).unwrap().flatten() {
                if entry.path().join("item.json").is_file() {
                    let json: serde_json::Value =
                        serde_json::from_slice(&fs::read(entry.path().join("item.json")).unwrap())
                            .unwrap();
                    if json["id"].as_str() == Some(id) {
                        return entry.path();
                    }
                }
            }
        }
    }
    panic!("找不到条目目录 {id}");
}

fn capture_payload(url: &str, title: &str, markdown: &str, html: &str) -> CapturePayload {
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: url.to_string(),
            title: title.to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: html.to_string(),
            text: markdown.to_string(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn walk_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            for entry in fs::read_dir(&path).into_iter().flatten().flatten() {
                stack.push(entry.path());
            }
        } else if meta.is_file() {
            out.push(path);
        }
    }
    out.sort();
    out
}

fn assert_tree_has_no_secret(root: &Path, secrets: &[&str]) {
    for path in walk_files(root) {
        let bytes = fs::read(&path).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        for secret in secrets {
            assert!(
                !text.contains(secret),
                "泄漏 {secret} 于 {}",
                path.display()
            );
            let utf16le: Vec<u8> = secret.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
            let utf16be: Vec<u8> = secret.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
            assert!(
                !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
                "字节泄漏 {secret} 于 {}",
                path.display()
            );
            assert!(
                !bytes.windows(utf16le.len()).any(|w| w == utf16le),
                "UTF16LE 泄漏 {secret} 于 {}",
                path.display()
            );
            assert!(
                !bytes.windows(utf16be.len()).any(|w| w == utf16be),
                "UTF16BE 泄漏 {secret} 于 {}",
                path.display()
            );
        }
    }
}

fn assert_projection_never_leaks(input: &str, secrets: &[&str], label: &str) {
    let projection = project_public_text(input);
    let debug = format!("{projection:?}");
    for secret in secrets {
        assert!(!debug.contains(secret), "{label}: 隔离结果携带原文 {secret}: {debug}");
    }
    if let PublicText::Safe(out) = projection {
        for secret in secrets {
            assert!(!out.contains(secret), "{label}: 清洗结果泄漏 {secret}: {out}");
        }
        let mut peeled = out.clone();
        for _ in 0..96 {
            let next = percent_decode_once(&peeled);
            if next == peeled {
                break;
            }
            peeled = next;
        }
        for secret in secrets {
            assert!(!peeled.contains(secret), "{label}: 多层解码泄漏 {secret}: {peeled}");
        }
    }
}

fn percent_decode_once(input: &str) -> String {
    let bytes = input.as_bytes();
    let hex = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
fn public_text_projection_cleans_ordinary_but_quarantines_unprovable_content() {
    let clean = clean_url();
    let ordinary = format!(
        "# 普通旧正文\n\n正文 {clean}?xsec_token=SECRET_ORD_TOKEN&foo=1 结束。\n价格 100% &amp; 说明 https://example.com/a?q=%E4%B8%AD%E6%96%87",
    );
    match project_public_text(&ordinary) {
        PublicText::Safe(text) => {
            assert!(text.contains("# 普通旧正文"));
            assert!(text.contains("foo=1"));
            assert!(!text.contains("SECRET_ORD_TOKEN"));
            assert!(text.contains("100%"));
        }
        PublicText::Quarantined(reason) => {
            panic!("普通可解析文本不应隔离：{reason:?}");
        }
    }

    // 超过固定解码层数的深层编码：必须隔离，结果不含任何原文/secret。
    let deep_variants = [
        (
            "pct33",
            deep_encode(&format!("{clean}?xsec_token=SECRET_Q_DEEP33&foo=1"), 33),
        ),
        (
            "pct64",
            deep_encode(&format!("{clean}?xsec_token=SECRET_Q_DEEP64&foo=1"), 64),
        ),
        (
            "pct_new_variant",
            deep_encode(
                &format!("{clean}?a=1&xsec_source=SECRET_Q_NEWVARIANT&b=2"),
                48,
            ),
        ),
        (
            "lit_deep_new_variant",
            format!(
                "{}SECRET_Q_LIT_DEEP",
                deep_encode(&format!("{clean}?xsec_token="), 80)
            ),
        ),
        (
            "fw_deep",
            format!(
                "{}",
                deep_encode(
                    &format!("{clean}?foo=1&注意xsec_token＝SECRET_Q_FW_DEEP"),
                    40
                )
            ),
        ),
    ];
    for (label, input) in deep_variants {
        let projection = project_public_text(&input);
        assert!(
            matches!(projection, PublicText::Quarantined(_)),
            "{label} 应隔离，实际 {projection:?}"
        );
        assert_projection_never_leaks(
            &input,
            &[
                "SECRET_Q_DEEP33",
                "SECRET_Q_DEEP64",
                "SECRET_Q_NEWVARIANT",
                "SECRET_Q_LIT_DEEP",
                "SECRET_Q_FW_DEEP",
            ],
            label,
        );
    }

    // 16 层前缀 + 字面 secret：允许可证安全清洗或隔离，但绝不保留 secret。
    let lit16 = format!(
        "{}SECRET_Q_LIT_DEEP",
        deep_encode(&format!("{clean}?xsec_token="), 16)
    );
    assert_projection_never_leaks(&lit16, &["SECRET_Q_LIT_DEEP"], "lit16");
    if let PublicText::Safe(out) = project_public_text(&lit16) {
        let mut peeled = out.clone();
        for _ in 0..40 {
            let next = percent_decode_once(&peeled);
            if next == peeled {
                break;
            }
            peeled = next;
        }
        assert!(!peeled.contains("xsec_token="), "{peeled}");
    }

    // 可疑/歧义敏感结构：能证明安全清洗则保留清洗结果，否则隔离；任何情况下不泄漏。
    for input in [
        format!("{clean}?foo=1。xsec_token=SECRET_Q_PUNCT"),
        format!("{clean}?foo=1！xsec_source=SECRET_Q_PUNCT2"),
        format!("{clean}。test?xsec_token=SECRET_Q_WORD"),
        format!("{clean}?foo=1。请看example.com?xsec_token=SECRET_Q_CN"),
        format!(
            "{clean}?foo=1&xsec_token=SECRET_Q_B32769&bar=1{}",
            "a".repeat(4096)
        ),
    ] {
        assert_projection_never_leaks(
            &input,
            &[
                "SECRET_Q_PUNCT",
                "SECRET_Q_PUNCT2",
                "SECRET_Q_WORD",
                "SECRET_Q_CN",
                "SECRET_Q_B32769",
            ],
            "unresolved/ambiguous",
        );
    }

    // 旧快照同样走同一公开边界。
    let old_snapshot = format!(
        "<!doctype html><html><body><p>正文保留</p><a href=\"{clean}?xsec_token=SECRET_Q_SNAP_ORD\">a</a></body></html>"
    );
    match project_public_snapshot_html(&old_snapshot) {
        PublicText::Safe(text) => {
            assert!(text.contains("正文保留"));
            assert!(!text.contains("SECRET_Q_SNAP_ORD"));
        }
        PublicText::Quarantined(reason) => panic!("普通旧快照不应隔离：{reason:?}"),
    }
    let deep_snapshot = format!(
        "<!doctype html><html><body><pre>{}</pre></body></html>",
        deep_encode(&format!("{clean}?xsec_token=SECRET_Q_SNAP_DEEP"), 48)
    );
    let projection = project_public_snapshot_html(&deep_snapshot);
    assert!(matches!(projection, PublicText::Quarantined(_)));
    assert_projection_never_leaks(&deep_snapshot, &["SECRET_Q_SNAP_DEEP"], "deep snapshot");
}

#[test]
fn legacy_record_quarantine_across_public_surfaces_and_bytes_unchanged() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let baseline = lib
        .save_capture(
            &capture_payload(
                "https://example.com/legacy-quarantine",
                "旧记录原始标题",
                "# 原始正文\n\n安全正文",
                "<!doctype html><html><body><p>原始快照</p></body></html>",
            ),
            &mut |_| {},
        )
        .unwrap();
    let id: ItemId = baseline.items[0].clone();
    let item_dir = item_dir_of(&root, &id);
    let clean = clean_url();
    let secrets = [
        "SECRET_Q_OLD_BODY",
        "SECRET_Q_OLD_SNAP",
        "SECRET_Q_OLD_NOTE",
        "SECRET_Q_OLD_EXCERPT",
        "SECRET_Q_OLD_TAG",
        "SECRET_Q_OLD_VERSION",
    ];
    // 模拟旧版本落盘的不可安全解析记录：直接写原始文件，不改写任何契约。
    let old_body = format!(
        "# 旧剪藏原始正文\n\n正常段落仍在本地。\n\n{}{}",
        deep_encode(&format!("{clean}?xsec_token=SECRET_Q_OLD_BODY&foo=1"), 48),
        ""
    );
    let old_snapshot = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>旧快照</title></head><body><p>旧快照正文</p><pre>{}</pre></body></html>",
        deep_encode(&format!("{clean}?xsec_token=SECRET_Q_OLD_SNAP"), 48)
    );
    fs::write(item_dir.join("files/content.md"), old_body.as_bytes()).unwrap();
    fs::write(item_dir.join("files/snapshot.html"), old_snapshot.as_bytes()).unwrap();
    let versions = item_dir.join("versions");
    fs::create_dir_all(&versions).unwrap();
    let old_version = format!(
        "# legacy\n\n{}",
        deep_encode(&format!("{clean}?xsec_token=SECRET_Q_OLD_VERSION"), 48)
    );
    fs::write(versions.join("legacy.md"), old_version.as_bytes()).unwrap();

    let mut old_json: serde_json::Value =
        serde_json::from_slice(&fs::read(item_dir.join("item.json")).unwrap()).unwrap();
    old_json["title"] = serde_json::Value::String("旧剪藏标题".to_string());
    old_json["note"] = serde_json::Value::String(format!(
        "旧备注 {}",
        deep_encode(&format!("{clean}?xsec_token=SECRET_Q_OLD_NOTE"), 48)
    ));
    old_json["excerpt"] = serde_json::Value::String(format!(
        "旧摘要 {}",
        deep_encode(&format!("{clean}?xsec_token=SECRET_Q_OLD_EXCERPT"), 48)
    ));
    old_json["tags"] = serde_json::json!([
        "旧标签",
        format!(
            "{}",
            deep_encode(&format!("{clean}?xsec_token=SECRET_Q_OLD_TAG"), 48)
        )
    ]);
    fs::write(
        item_dir.join("item.json"),
        serde_json::to_vec_pretty(&old_json).unwrap(),
    )
    .unwrap();

    let tracked = [
        item_dir.join("item.json"),
        item_dir.join("files/content.md"),
        item_dir.join("files/snapshot.html"),
        versions.join("legacy.md"),
    ];
    let before: Vec<(PathBuf, String)> = tracked
        .iter()
        .map(|path| (path.clone(), sha256_file(path)))
        .collect();
    // 模拟打开旧库时重建派生索引：本地旧文件不改写，索引内容只来自公开投影。
    lib.rescan(&mut |_| {}).unwrap();
    // 再模拟旧版本已落盘的旧索引仍含 raw 正文：公开搜索/查询投影必须过滤掉它。
    let raw_index_secret = "SECRET_Q_OLD_INDEX_RAW";
    let raw_index_body = format!(
        "旧索引正文 {}",
        deep_encode(&format!("{clean}?xsec_token={raw_index_secret}&foo=1"), 48)
    );
    {
        let conn = rusqlite::Connection::open(root.join(".fullfold/index.db")).unwrap();
        conn.execute(
            "UPDATE items SET article_text=?2, search=?3 WHERE id=?1",
            rusqlite::params![&id, &raw_index_body, format!("旧剪藏标题 {raw_index_body}")],
        )
        .unwrap();
        conn.execute(
            "UPDATE items_fts_body SET body=?2 WHERE id=?1",
            rusqlite::params![&id, &raw_index_body],
        )
        .unwrap();
    }

    // 1) 阅读器/正文/快照公开投影：隔离 + 提示 + 不泄漏。
    let doc = lib.article(&id).unwrap();
    assert!(matches!(doc.quarantine, Some(_)), "article 应返回隔离原因");
    assert!(doc.text.contains("重新剪藏"), "{}", doc.text);
    assert!(doc.text.contains("原件仍保留"), "{}", doc.text);
    assert!(doc.html_path.is_none(), "隔离快照不得暴露可直开路径");
    for secret in secrets {
        assert!(!doc.text.contains(secret));
    }
    let reading = lib.article_reading(&id).unwrap();
    assert!(matches!(reading.quarantine, Some(_)), "article_reading 应返回隔离原因");
    assert!(reading.markdown.is_none(), "隔离正文不得返回原文/提示外内容");
    assert!(reading.snapshot.is_none(), "隔离快照不得暴露可直开路径");
    let md = lib.article_markdown(&id).unwrap();
    assert!(md.contains("重新剪藏"), "{md}");
    assert!(md.contains(QUARANTINE_NOTICE_TITLE), "{md}");
    assert!(!md.contains("SECRET_Q_OLD_"), "{md}");
    let export_md = lib
        .article_markdown_for_export(&id, false, "zh-CN")
        .unwrap()
        .unwrap();
    assert!(export_md.contains("重新剪藏"), "{export_md}");
    assert!(!export_md.contains("SECRET_Q_OLD_"), "{export_md}");
    let export_md_bi = lib
        .article_markdown_for_export(&id, true, "zh-CN")
        .unwrap()
        .unwrap();
    assert!(!export_md_bi.contains("SECRET_Q_OLD_"), "{export_md_bi}");

    // 2) 元数据公开投影：安全标题可用，隔离字段为空，不含 raw。
    let item = lib.item(&id).unwrap();
    assert_eq!(item.title, "旧剪藏标题");
    assert!(item.note.is_empty(), "隔离备注不得保留 raw: {}", item.note);
    assert!(
        item.excerpt.as_deref().unwrap_or("").is_empty(),
        "隔离摘要不得保留 raw: {:?}",
        item.excerpt
    );
    for tag in &item.tags {
        assert!(!tag.contains("SECRET_Q_OLD_"), "{tag}");
    }
    let item_debug = format!("{item:?}");
    assert!(!item_debug.contains("SECRET_Q_OLD_"), "{item_debug}");

    // 3) Quiet 导出：隔离并给出重新剪藏提示。
    let quiet_md = lib.export_quiet_markdown(&id, false).unwrap();
    assert!(quiet_md.quarantine.is_some());
    assert!(quiet_md.markdown.contains("重新剪藏"), "{}", quiet_md.markdown);
    assert!(!quiet_md.markdown.contains("SECRET_Q_OLD_"));
    let quiet_xml = lib.export_quiet_docxml(&id, false).unwrap();
    assert!(quiet_xml.quarantine.is_some());
    assert!(quiet_xml.xml.contains("重新剪藏"), "{}", quiet_xml.xml);
    assert!(!quiet_xml.xml.contains("SECRET_Q_OLD_"));
    let quiet_plain = lib.export_quiet(&id).unwrap();
    assert!(quiet_plain.quarantine.is_some());
    assert!(!quiet_plain.xml.contains("SECRET_Q_OLD_"));

    // 4) 查询/搜索/API：隔离内容不进入摘要/正文，安全标题仍可检索。
    let query = format!(
        "{:?}",
        lib.query(&Filter::default(), Sort::AddedDesc, 0, 50).unwrap()
    );
    assert!(!query.contains("SECRET_Q_OLD_"), "{query}");
    let search_bad = format!(
        "{:?}",
        lib.search_groups("SECRET_Q_OLD_BODY", None, 50).unwrap()
    );
    assert!(!search_bad.contains("SECRET_Q_OLD_"), "{search_bad}");
    let search_old_index = format!(
        "{:?}",
        lib.search_groups(raw_index_secret, None, 50).unwrap()
    );
    assert!(
        !search_old_index.contains(raw_index_secret),
        "旧索引 raw 内容不得进入搜索摘要: {search_old_index}"
    );
    let search_old_index_short = format!(
        "{:?}",
        lib.search_groups("旧索引正文", None, 50).unwrap()
    );
    assert!(!search_old_index_short.contains(raw_index_secret), "{search_old_index_short}");
    let search_title = lib.search_groups("旧剪藏标题", None, 50).unwrap();
    assert!(
        search_title
            .title_hits
            .iter()
            .any(|hit| hit.id == id && hit.title == "旧剪藏标题"),
        "安全标题应仍可检索: {search_title:?}"
    );

    // 5) 整库导出树 / Markdown 层 / manifest / ZIP：隔离 + 清单提示 + 不泄漏。
    let dest = tempfile::tempdir().unwrap();
    let report = lib
        .export_library(
            dest.path(),
            &LibraryExportOptions {
                markdown: true,
                redact_local_paths: true,
                zip: true,
            },
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert!(
        report.quarantined_items >= 1,
        "导出报告应记录隔离条目: {report:?}"
    );
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.reason.contains("重新剪藏")),
        "导出问题需提示重新剪藏: {:?}",
        report.issues
    );
    assert_tree_has_no_secret(&report.output_dir, &secrets);
    if let Some(zip) = &report.zip_path {
        let bytes = fs::read(zip).unwrap();
        assert!(!bytes
            .windows(secrets[0].len())
            .any(|window| window == secrets[0].as_bytes()));
    }
    let rel = item_dir.strip_prefix(&root).unwrap();
    let exported_item = report.output_dir.join("library").join(rel);
    let exported_content = fs::read_to_string(exported_item.join("files/content.md")).unwrap();
    assert!(exported_content.contains("重新剪藏"), "{exported_content}");
    assert!(!exported_content.contains("SECRET_Q_OLD_"));
    let exported_snapshot = fs::read_to_string(exported_item.join("files/snapshot.html")).unwrap();
    assert!(exported_snapshot.contains("重新剪藏"), "{exported_snapshot}");
    assert!(!exported_snapshot.contains("SECRET_Q_OLD_"));
    let exported_version = fs::read_to_string(exported_item.join("versions/legacy.md")).unwrap();
    assert!(exported_version.contains("重新剪藏"), "{exported_version}");
    assert!(!exported_version.contains("SECRET_Q_OLD_"));
    let manifest_text =
        fs::read_to_string(report.output_dir.join("manifest.json")).unwrap();
    assert!(manifest_text.contains("重新剪藏"), "{manifest_text}");
    assert!(manifest_text.contains("quarantine_reason"), "{manifest_text}");
    assert!(!manifest_text.contains("SECRET_Q_OLD_"));
    let mut exported_md_texts = String::new();
    for path in walk_files(&report.output_dir.join("markdown")) {
        exported_md_texts.push_str(&fs::read_to_string(path).unwrap_or_default());
        exported_md_texts.push('\n');
    }
    assert!(exported_md_texts.contains("重新剪藏"), "{exported_md_texts}");
    assert!(!exported_md_texts.contains("SECRET_Q_OLD_"));

    // 6) 所有操作后旧记录本地真相源字节逐字节不变。
    for (path, digest) in before {
        assert_eq!(sha256_file(&path), digest, "本地旧文件被改写: {}", path.display());
    }
}

#[test]
fn legacy_safe_ordinary_record_still_cleans_and_displays_normally() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let baseline = lib
        .save_capture(
            &capture_payload(
                "https://example.com/legacy-safe",
                "旧安全记录",
                "# 初始\n\n正文",
                "<!doctype html><html><body><p>初始</p></body></html>",
            ),
            &mut |_| {},
        )
        .unwrap();
    let id: ItemId = baseline.items[0].clone();
    let item_dir = item_dir_of(&root, &id);
    let clean = clean_url();
    let old_body = format!(
        "# 旧安全正文\n\n保留内容 {clean}?xsec_token=SECRET_SAFE_OLD_BODY&foo=1 结尾。\n"
    );
    let old_snapshot = format!(
        "<!doctype html><html><body><p>旧快照保留</p><a href=\"{clean}?xsec_token=SECRET_SAFE_OLD_SNAP&foo=1\">link</a></body></html>"
    );
    fs::write(item_dir.join("files/content.md"), old_body.as_bytes()).unwrap();
    fs::write(item_dir.join("files/snapshot.html"), old_snapshot.as_bytes()).unwrap();
    let content_before = sha256_file(&item_dir.join("files/content.md"));
    let snapshot_before = sha256_file(&item_dir.join("files/snapshot.html"));

    let doc = lib.article(&id).unwrap();
    assert!(doc.quarantine.is_none(), "可解析旧记录不应隔离");
    assert!(doc.text.contains("旧安全正文"));
    assert!(doc.text.contains("foo=1"));
    assert!(!doc.text.contains("SECRET_SAFE_OLD"));
    assert!(doc.html_path.is_some(), "可解析旧快照仍可展示");
    let md = lib.article_markdown(&id).unwrap();
    assert!(md.contains("旧安全正文"));
    assert!(md.contains("foo=1"));
    assert!(!md.contains("SECRET_SAFE_OLD"));
    let reading = lib.article_reading(&id).unwrap();
    assert!(reading.quarantine.is_none(), "可解析旧记录不应隔离");
    assert_eq!(reading.markdown.as_deref(), Some(md.as_str()));
    assert!(reading.snapshot.is_none(), "未按需校验前不应提前暴露快照路径");
    assert!(reading.snapshot_available);
    assert_eq!(
        lib.article_snapshot(&id).unwrap().snapshot,
        doc.html_path
    );
    let quiet = lib.export_quiet_markdown(&id, false).unwrap();
    assert!(quiet.quarantine.is_none());
    assert!(quiet.markdown.contains("旧安全正文"));
    assert!(!quiet.markdown.contains("SECRET_SAFE_OLD"));

    let dest = tempfile::tempdir().unwrap();
    let report = lib
        .export_library(
            dest.path(),
            &LibraryExportOptions::default(),
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(report.quarantined_items, 0);
    assert_tree_has_no_secret(
        &report.output_dir,
        &["SECRET_SAFE_OLD_BODY", "SECRET_SAFE_OLD_SNAP"],
    );
    let rel = item_dir.strip_prefix(&root).unwrap();
    let exported_content =
        fs::read_to_string(report.output_dir.join("library").join(rel).join("files/content.md"))
            .unwrap();
    assert!(exported_content.contains("旧安全正文"));
    assert!(exported_content.contains("foo=1"));

    assert_eq!(sha256_file(&item_dir.join("files/content.md")), content_before);
    assert_eq!(sha256_file(&item_dir.join("files/snapshot.html")), snapshot_before);
}

#[test]
fn new_capture_path_never_writes_unscrubbed_public_content() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let clean = clean_url();
    let secret = "SECRET_NEW_CAPTURE_DEEP";
    let body = format!(
        "# 新剪藏\n\n{}",
        deep_encode(&format!("{clean}?xsec_token={secret}&foo=1"), 48)
    );
    let snapshot = format!(
        "<!doctype html><html><body><pre>{}</pre></body></html>",
        deep_encode(&format!("{clean}?xsec_token={secret}&foo=1"), 48)
    );
    let mut payload = capture_payload(
        "https://example.com/new-capture-adversarial",
        "新剪藏标题",
        &body,
        &snapshot,
    );
    payload.note = format!(
        "新备注 {}",
        deep_encode(&format!("{clean}?xsec_token={secret}"), 48)
    );
    payload.source.excerpt = Some(format!(
        "新摘要 {}",
        deep_encode(&format!("{clean}?xsec_token={secret}"), 48)
    ));
    payload.tags = vec!["新标签".to_string()];
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &id);

    // 新保存不得把 raw/secret 写进任何公开字段或正文/快照文件。
    assert_tree_has_no_secret(&root, &[secret]);
    let item = lib.item(&id).unwrap();
    assert_eq!(item.title, "新剪藏标题");
    assert!(!format!("{item:?}").contains(secret));
    let doc = lib.article(&id).unwrap();
    assert!(!doc.text.contains(secret));
    let md = lib.article_markdown_for_export(&id, false, "zh-CN")
        .unwrap()
        .unwrap();
    assert!(!md.contains(secret));
    let search = format!("{:?}", lib.search_groups(secret, None, 20).unwrap());
    assert!(!search.contains(secret), "{search}");

    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &LibraryExportOptions::default(),
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_tree_has_no_secret(&exported.output_dir, &[secret]);
    // 收集各公开面的隔离/提示语义：至少不得把 raw 当安全正文暴露。
    assert!(!fs::read_to_string(item_dir.join("item.json"))
        .unwrap_or_default()
        .contains(secret));
}
