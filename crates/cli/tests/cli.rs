//! `fullfold-cli` 端到端测试：真实图库 + 真实二进制 + 独立设置文件。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold, Highlight, Patch,
};
use serde_json::Value;
use tempfile::TempDir;

/// 1×1 透明 PNG。
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

struct Fixture {
    _dir: TempDir,
    library: PathBuf,
    settings: PathBuf,
}

impl Fixture {
    fn new(enabled: bool) -> Self {
        let dir = TempDir::new().expect("临时目录");
        let library = dir.path().join("图库");
        Fullfold::open(&library).expect("创建图库");
        let settings = dir.path().join("settings.json");
        fs::write(
            &settings,
            serde_json::json!({
                "last": library.display().to_string(),
                "cli_enabled": enabled,
                "cli_write_enabled": enabled,
            })
            .to_string(),
        )
        .expect("写设置");
        Self {
            _dir: dir,
            library,
            settings,
        }
    }

    fn open(&self) -> Fullfold {
        Fullfold::open(&self.library).expect("打开图库")
    }

    fn seed(&self) -> (String, String) {
        let backend = self.open();
        let image = self._dir.path().join("seed.png");
        fs::write(&image, PNG).expect("写图片");
        let report = backend
            .import(vec![fullfold_core::ImportSource::Paths(vec![image])], &mut |_| {})
            .expect("导入图片");
        let image_id = report.imported_ids[0].clone();

        let payload = CapturePayload {
            video: None,
            refresh: false,
            kind: CaptureKind::Article,
            source: CaptureSource {
                url: "https://example.com/article".to_string(),
                title: "测试文章".to_string(),
                author: Some("作者甲".to_string()),
                ..CaptureSource::default()
            },
            article: Some(CaptureArticle {
                markdown: "# 测试文章\n\n这是正文第一段。\n\n第二段也有内容。\n".to_string(),
                ..CaptureArticle::default()
            }),
            ..CapturePayload::default()
        };
        let report = backend.save_capture(&payload, &mut |_| {}).expect("保存文章");
        let article_id = report.items[0].clone();
        backend
            .patch(
                &article_id,
                &Patch {
                    highlights: Some(vec![Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
                        id: "hl_test_1".to_string(),
                        start: 0,
                        end: 12,
                        quote: "这是正文".to_string(),
                        color: "yellow".to_string(),
                        note: "重点批注".to_string(),
                        created_at: 1_700_000_000_000,
                    }]),
                    ..Patch::default()
                },
            )
            .expect("写高亮");
        (image_id, article_id)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_fullfold-cli"))
            .args(args)
            .env("FULLFOLD_CONFIG", &self.settings)
            .env_remove("FULLFOLD_LIBRARY")
            .output()
            .expect("运行 fullfold-cli")
    }

    fn run_library(&self, args: &[&str]) -> Output {
        let mut full = vec!["--library", self.library.to_str().unwrap()];
        full.extend_from_slice(args);
        self.run(&full)
    }

    fn json(&self, args: &[&str]) -> Value {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "命令失败：{args:?}\nstdout={}\nstderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).expect("stdout 是 JSON")
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

fn deep_percent(value: &str, layers: usize) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        out.push('%');
        for _ in 1..layers {
            out.push_str("25");
        }
        out.push_str(&format!("{byte:02X}"));
    }
    out
}

#[cfg(fullfold_dev_edition)]
#[test]
fn dev_samples_command_exists_in_dev_builds() {
    let fixture = Fixture::new(true);
    let help = fixture.run(&["dev-samples", "--help"]);
    assert!(help.status.success(), "stderr={}", stderr(&help));
    assert!(stdout(&help).contains("--seed"));
    assert!(stdout(&help).contains("--reset"));
    // 空库尚未播种：status 明确说明，不报错。
    let status = fixture.run(&["dev-samples", "--status"]);
    assert!(status.status.success(), "stderr={}", stderr(&status));
    assert!(stdout(&status).contains("还没有样例清单"));
}

#[test]
fn version_and_guide_work_while_cli_is_disabled() {
    let fixture = Fixture::new(false);

    let version = fixture.run(&["--version"]);
    assert!(version.status.success());
    // 开发版构建追加 `-dev+g<短 sha>[.dirty]`（与设置页同一派生），正式版为纯包版本。
    let dev = matches!(option_env!("FULLFOLD_DEV_EDITION"), Some("1"));
    let expected = fullfold_core::version::display_version(env!("CARGO_PKG_VERSION"), dev);
    assert_eq!(stdout(&version).trim(), format!("fullfold-cli {expected}"));
    if dev {
        assert!(
            expected.starts_with(concat!(env!("CARGO_PKG_VERSION"), "-dev")),
            "开发版 CLI 应带 -dev 后缀：{expected}"
        );
    } else {
        assert_eq!(expected, env!("CARGO_PKG_VERSION"));
    }

    let guide = fixture.run(&["guide"]);
    assert!(guide.status.success());
    assert!(stdout(&guide).contains("Fullfold 命令行完整指南"));

    let guide_help = fixture.run(&["guide", "--help"]);
    assert!(guide_help.status.success());
    assert!(stdout(&guide_help).contains("用法：fullfold-cli guide"));
    assert!(!stdout(&guide_help).contains("## 1. 开始前"));

    let guide_extra = fixture.run(&["guide", "多余"]);
    assert_eq!(guide_extra.status.code(), Some(2));

    let blocked = fixture.run(&["status"]);
    assert_eq!(blocked.status.code(), Some(5));
    assert!(stderr(&blocked).contains("命令行工具已在设置中关闭"));

    let blocked_json = fixture.run(&["status", "--json"]);
    assert_eq!(blocked_json.status.code(), Some(5));
    assert!(stdout(&blocked_json).is_empty());
    let error: Value = serde_json::from_str(stderr(&blocked_json).trim()).expect("stderr JSON");
    assert_eq!(error["ok"], false);
    assert_eq!(error["error"]["code"], "cli_disabled");
}

#[test]
fn status_reports_counts_for_both_spaces() {
    let fixture = Fixture::new(true);
    let _ = fixture.seed();

    let status = fixture.json(&["status", "--json"]);
    assert_eq!(status["ok"], true);
    assert_eq!(status["counts"]["total"], 2);
    assert_eq!(status["spaces"]["clips"]["total"], 1);
    assert_eq!(status["spaces"]["gallery"]["total"], 1);
    assert_eq!(status["tags"], serde_json::json!([]));

    let text = fixture.run(&["status"]);
    assert!(text.status.success());
    let text = stdout(&text);
    assert!(text.contains("图库："));
    assert!(text.contains("网页剪藏"));
}

#[test]
fn list_and_search_filter_and_paginate() {
    let fixture = Fixture::new(true);
    let (image_id, article_id) = fixture.seed();

    let all = fixture.json(&["list", "--json"]);
    assert_eq!(all["total"], 2);
    assert_eq!(all["count"], 2);

    let clips = fixture.json(&["list", "--space", "clips", "--json"]);
    assert_eq!(clips["total"], 1);
    assert_eq!(clips["items"][0]["id"], article_id);

    let gallery = fixture.json(&["list", "--space", "gallery", "--json"]);
    assert_eq!(gallery["items"][0]["id"], image_id);

    let found = fixture.json(&["search", "正文", "--json"]);
    assert_eq!(found["total"], 1);
    assert_eq!(found["items"][0]["id"], article_id);

    let highlight = fixture.json(&["search", "重点批注", "--json"]);
    assert_eq!(highlight["total"], 1, "搜索应覆盖批注");

    let none = fixture.json(&["search", "不存在的词", "--json"]);
    assert_eq!(none["total"], 0);

    let page = fixture.json(&["list", "--limit", "1", "--offset", "0", "--json"]);
    assert_eq!(page["count"], 1);
    assert_eq!(page["total"], 2);
    let page2 = fixture.json(&["list", "--limit", "1", "--offset", "1", "--json"]);
    assert_eq!(page2["count"], 1);
    assert_ne!(page["items"][0]["id"], page2["items"][0]["id"]);
}

#[test]
fn status_filter_inbox_and_filed_are_strict() {
    let fixture = Fixture::new(true);
    let (_image_id, article_id) = fixture.seed();

    let inbox = fixture.json(&["list", "--status", "inbox", "--json"]);
    assert_eq!(inbox["total"], 2, "新导入条目都在收件箱");

    let filed = fixture.json(&["list", "--status", "filed", "--json"]);
    assert_eq!(filed["total"], 0, "filed 不含收件箱");

    let archived = fixture.run_library(&["archive", article_id.as_str()]);
    assert!(archived.status.success(), "{}", stderr(&archived));

    let filed = fixture.json(&["list", "--status", "filed", "--json"]);
    assert_eq!(filed["total"], 0, "归档项不算 filed");

    let unarchive = fixture.run(&["unarchive", &article_id]);
    assert!(unarchive.status.success());
    let filed = fixture.json(&["list", "--status", "filed", "--json"]);
    assert_eq!(filed["total"], 1);
    assert_eq!(filed["items"][0]["id"], article_id);
}

#[test]
fn read_returns_markdown_highlights_and_respects_max_chars() {
    let fixture = Fixture::new(true);
    let (_image_id, article_id) = fixture.seed();

    let read = fixture.json(&["read", article_id.as_str(), "--json"]);
    assert_eq!(read["item"]["id"], article_id);
    assert_eq!(read["item"]["highlights"][0]["quote"], "这是正文");
    assert_eq!(read["item"]["highlights"][0]["note"], "重点批注");
    assert_eq!(read["item"]["highlights"][0]["color"], "yellow");
    assert!(read["body"]["markdown"].as_str().unwrap().contains("第二段也有内容"));
    assert_eq!(read["body"]["truncated"], false);

    let short = fixture.json(&["read", &article_id, "--max-chars", "4", "--json"]);
    assert_eq!(short["body"]["truncated"], true);
    assert_eq!(
        short["body"]["markdown"].as_str().unwrap().chars().count(),
        4
    );
    assert!(short["body"]["total_chars"].as_u64().unwrap() > 4);

    let full = fixture.json(&["read", &article_id, "--max-chars", "0", "--json"]);
    assert_eq!(full["body"]["truncated"], false);
    assert!(full["body"]["markdown"].as_str().unwrap().contains("第二段也有内容"));

    let text = fixture.run(&["read", article_id.as_str()]);
    assert!(text.status.success());
    let text = stdout(&text);
    assert!(text.contains("正文（Markdown）"));
    assert!(text.contains("重点批注"));
}

#[test]
fn folder_color_validates_and_persists() {
    let fixture = Fixture::new(true);
    let created = fixture.json(&["folder", "create", "配色", "--json"]);
    assert_eq!(created["folder"]["color"], Value::Null, "新文件夹默认无自定义色");

    let set = fixture.json(&["folder", "color", "配色", "#3b82f6", "--json"]);
    assert_eq!(set["folder"]["color"], "#3B82F6", "写入时统一大写");

    let reopened = fixture.open();
    let folders = reopened.folders().unwrap();
    assert_eq!(
        folders.iter().find(|f| f.name == "配色").unwrap().color.as_deref(),
        Some("#3B82F6"),
        "颜色应随 library.json 持久化"
    );

    let listed = fixture.json(&["folder", "list", "--json"]);
    assert_eq!(listed["folders"][0]["color"], "#3B82F6");

    let reset = fixture.json(&["folder", "color", "配色", "default", "--json"]);
    assert_eq!(reset["folder"]["color"], Value::Null, "default 恢复默认色");

    let bad = fixture.run(&["folder", "color", "配色", "#12345"]);
    assert_eq!(bad.status.code(), Some(6), "非法色值按 unsupported 退出");
    assert!(stderr(&bad).contains("#RRGGBB"));
}

#[test]
fn import_tag_folder_note_and_archive() {
    let fixture = Fixture::new(true);
    let image_path = fixture._dir.path().join("新图.png");
    fs::write(&image_path, PNG).unwrap();

    let imported = fixture.json(&[
        "import",
        image_path.to_str().unwrap(),
        "--tag",
        "灵感",
        "--json",
    ]);
    assert_eq!(imported["imported"].as_array().unwrap().len(), 1);
    let id = imported["imported"][0]["id"].as_str().unwrap().to_string();

    let duplicate = fixture.json(&["import", image_path.to_str().unwrap(), "--json"]);
    assert_eq!(duplicate["duplicates"], 1);
    assert_eq!(duplicate["imported"].as_array().unwrap().len(), 0);

    let tags = fixture.json(&["list", "--tag", "灵感", "--json"]);
    assert_eq!(tags["total"], 1);
    assert_eq!(tags["items"][0]["tags"][0], "灵感");

    let created = fixture.json(&["folder", "create", "选题", "--space", "clips", "--json"]);
    let folder_id = created["folder"]["id"].as_str().unwrap().to_string();

    let added = fixture.run(&["folder", "add", "选题", id.as_str()]);
    assert!(added.status.success(), "{}", stderr(&added));

    let in_folder = fixture.json(&["list", "--folder", "选题", "--json"]);
    assert_eq!(in_folder["total"], 1);
    assert_eq!(in_folder["items"][0]["id"], id);

    let folders = fixture.json(&["folder", "list", "--json"]);
    assert_eq!(folders["folders"][0]["id"], folder_id);

    let noted = fixture.run(&["note", id.as_str(), "周四前读完"]);
    assert!(noted.status.success());
    let read = fixture.json(&["read", id.as_str(), "--json"]);
    assert_eq!(read["item"]["note"], "周四前读完");

    let archive = fixture.run(&["archive", id.as_str()]);
    assert!(archive.status.success());
    let archived = fixture.json(&["list", "--status", "archived", "--json"]);
    assert_eq!(archived["total"], 1);
    assert_eq!(archived["items"][0]["id"], id);

    let file = fixture.run(&["file", id.as_str(), "--status", "inbox"]);
    assert!(file.status.success());
    let inbox = fixture.json(&["list", "--status", "inbox", "--json"]);
    assert_eq!(inbox["total"], 1);
}

#[test]
fn import_markdown_article() {
    let fixture = Fixture::new(true);
    let note = fixture._dir.path().join("读书笔记.md");
    fs::write(&note, "# 读书笔记\n\n第一段。\n\n第二段。\n").unwrap();

    let imported = fixture.json(&["import", note.to_str().unwrap(), "--json"]);
    assert_eq!(imported["imported"][0]["kind"], "article");
    let id = imported["imported"][0]["id"].as_str().unwrap();

    let read = fixture.json(&["read", id, "--json"]);
    assert_eq!(read["item"]["title"], "读书笔记");
    assert!(read["body"]["markdown"].as_str().unwrap().contains("第一段"));

    let clips = fixture.json(&["list", "--space", "clips", "--json"]);
    assert_eq!(clips["total"], 1);
}

#[test]
fn export_quiet_writes_markdown_and_xml() {
    let fixture = Fixture::new(true);
    let (_image_id, article_id) = fixture.seed();
    let out = fixture._dir.path().join("导出");

    let exported = fixture.json(&[
        "export-quiet",
        &article_id,
        "--out",
        out.to_str().unwrap(),
        "--json",
    ]);
    let files = exported["files"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    let markdown = fs::read_to_string(files[0].as_str().unwrap()).unwrap();
    assert!(markdown.contains("测试文章"));
    assert!(markdown.contains("重点批注"));

    let xml_out = fixture._dir.path().join("导出xml");
    let exported = fixture.json(&[
        "export-quiet",
        &article_id,
        "--out",
        xml_out.to_str().unwrap(),
        "--format",
        "xml",
        "--json",
    ]);
    let xml_path = PathBuf::from(exported["files"][0].as_str().unwrap());
    assert!(xml_path.is_file());
    let xml = fs::read_to_string(xml_path).unwrap();
    assert!(xml.contains("<title>测试文章</title>"));
}

#[test]
fn error_codes_and_json_errors() {
    let fixture = Fixture::new(true);

    let missing = fixture.run(&["read", "cap_missing"]);
    assert_eq!(missing.status.code(), Some(4));
    assert!(stderr(&missing).contains("找不到"));

    let missing_json = fixture.run(&["read", "cap_missing", "--json"]);
    assert_eq!(missing_json.status.code(), Some(4));
    let error: Value = serde_json::from_str(stderr(&missing_json).trim()).unwrap();
    assert_eq!(error["error"]["code"], "not_found");

    let usage = fixture.run(&["list", "--limit", "0"]);
    assert_eq!(usage.status.code(), Some(2));

    let unknown = fixture.run(&["nope"]);
    assert_eq!(unknown.status.code(), Some(2));

    let not_library = fixture._dir.path().join("普通目录");
    fs::create_dir_all(&not_library).unwrap();
    let bad = fixture.run(&[
        "--library",
        not_library.to_str().unwrap(),
        "status",
    ]);
    assert_eq!(bad.status.code(), Some(3));
    assert!(stderr(&bad).contains("不是 Fullfold 图库"));
}

#[test]
fn explicit_library_flag_wins_over_settings() {
    let fixture = Fixture::new(true);
    let other = Fixture::new(true);
    let _ = other.seed();

    let status = fixture.json(&["status", "--json"]);
    assert_eq!(status["counts"]["total"], 0);

    let via_flag = Command::new(env!("CARGO_BIN_EXE_fullfold-cli"))
        .args([
            "--library",
            other.library.to_str().unwrap(),
            "status",
            "--json",
        ])
        .env("FULLFOLD_CONFIG", &fixture.settings)
        .env_remove("FULLFOLD_LIBRARY")
        .output()
        .unwrap();
    assert!(via_flag.status.success());
    let value: Value = serde_json::from_slice(&via_flag.stdout).unwrap();
    assert_eq!(value["counts"]["total"], 2);
}

#[test]
fn settings_flag_alone_enables_cli() {
    let fixture = Fixture::new(true);
    let _ = fixture.seed();
    let status = fixture.json(&["status", "--json"]);
    assert_eq!(status["library"]["path"], fixture.library.display().to_string());
    assert!(Path::new(&fixture.library).is_dir());
}

#[test]
fn legacy_tuxia_library_opens() {
    let dir = TempDir::new().expect("临时目录");
    let library = dir.path().join("旧版图库");
    {
        let _ = Fullfold::open(&library).expect("创建图库");
    }
    fs::rename(library.join(".fullfold"), library.join(".tuxia")).expect("改名为旧版元数据目录");
    assert!(library.join(".tuxia").join("library.json").is_file());
    assert!(!library.join(".fullfold").exists());

    let settings = dir.path().join("settings.json");
    fs::write(
        &settings,
        serde_json::json!({
            "last": library.display().to_string(),
            "cli_enabled": true,
            "cli_write_enabled": true,
        })
        .to_string(),
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_fullfold-cli"))
        .args(["status", "--json"])
        .env("FULLFOLD_CONFIG", &settings)
        .env_remove("FULLFOLD_LIBRARY")
        .output()
        .expect("运行 fullfold-cli");
    assert!(
        output.status.success(),
        "旧版 .tuxia 图库应能打开：{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["library"]["path"], library.display().to_string());
}

#[test]
fn extra_positionals_are_rejected_without_side_effects() {
    let fixture = Fixture::new(true);
    let (_image_id, article_id) = fixture.seed();

    let create = fixture.run(&["folder", "create", "保留", "误建"]);
    assert_eq!(create.status.code(), Some(2), "多余名称必须报用法错误");
    let folders = fixture.json(&["folder", "list", "--json"]);
    assert!(folders["folders"].as_array().unwrap().is_empty(), "不能创建任何文件夹");

    let created = fixture.json(&["folder", "create", "保留", "--json"]);
    let folder_id = created["folder"]["id"].as_str().unwrap().to_string();
    let delete = fixture.run(&["folder", "delete", "不存在", "保留"]);
    assert_eq!(delete.status.code(), Some(2), "多余参数必须报用法错误");
    let folders = fixture.json(&["folder", "list", "--json"]);
    let names: Vec<&str> = folders["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|folder| folder["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"保留"), "误删风险：文件夹必须仍在");

    let out = fixture._dir.path().join("导出误建");
    let export = fixture.run(&[
        "export-quiet",
        article_id.as_str(),
        "多余",
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(export.status.code(), Some(2));
    assert!(!out.exists(), "参数错误时不能创建输出目录");

    let missing = fixture._dir.path().join("导出不存在");
    let export = fixture.run(&[
        "export-quiet",
        "cap_missing",
        "--out",
        missing.to_str().unwrap(),
    ]);
    assert_eq!(export.status.code(), Some(4));
    assert!(!missing.exists(), "导出失败时不能创建空目录");

    let delete = fixture.run(&["folder", "delete", "--", "保留"]);
    assert!(delete.status.success(), "-- 终止符应可用：{}", stderr(&delete));
    let folders = fixture.json(&["folder", "list", "--json"]);
    assert!(folders["folders"].as_array().unwrap().is_empty());
    assert!(!folder_id.is_empty());
}


#[test]
fn read_projects_legacy_literal_and_quarantines_deep_legacy_clip() {
    let fixture = Fixture::new(true);
    let (_image_id, article_id) = fixture.seed();
    let backend = fixture.open();
    let doc = backend.article(&article_id).unwrap();
    let content_path = doc.markdown_path.clone();
    let item_dir = content_path.parent().unwrap().parent().unwrap().to_path_buf();
    let item_path = item_dir.join("item.json");
    let item_before = fs::read(&item_path).unwrap();

    let literal = "# 旧字面量\n\n普通段落仍在。\n\nhttps://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_CLI_LITERAL_296&foo=1\n";
    fs::write(&content_path, literal).unwrap();
    let literal_before = fs::read(&content_path).unwrap();
    let literal_read = fixture.json(&["read", &article_id, "--json"]);
    assert_eq!(literal_read["quarantined"], false);
    assert_eq!(literal_read["quarantine_reason"], Value::Null);
    let literal_md = literal_read["body"]["markdown"].as_str().unwrap();
    assert!(literal_md.contains("普通段落仍在"), "{literal_md}");
    assert!(
        literal_md.contains("https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"),
        "{literal_md}"
    );
    assert!(!literal_md.contains("SECRET_CLI_LITERAL_296"), "{literal_md}");
    let literal_text = fixture.run(&["read", &article_id]);
    assert!(literal_text.status.success());
    assert!(!stdout(&literal_text).contains("SECRET_CLI_LITERAL_296"));
    assert_eq!(fs::read(&content_path).unwrap(), literal_before, "旧 content.md 不得改写");
    assert_eq!(fs::read(&item_path).unwrap(), item_before, "旧 item.json 不得改写");

    let deep = format!(
        "# 旧深层\n\n正常段落。\n\n{}\n",
        deep_percent(
            "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_CLI_DEEP_296&foo=1",
            48
        )
    );
    fs::write(&content_path, &deep).unwrap();
    let deep_before = fs::read(&content_path).unwrap();
    let deep_read = fixture.json(&["read", &article_id, "--json"]);
    assert_eq!(deep_read["quarantined"], true);
    let reason = deep_read["quarantine_reason"].as_str().expect("隔离原因");
    assert_eq!(reason, "opaque_encoding");
    let deep_md = deep_read["body"]["markdown"].as_str().unwrap();
    assert!(deep_md.contains("重新剪藏"), "{deep_md}");
    assert!(deep_md.contains("原件仍保留"), "{deep_md}");
    assert!(!serde_json::to_string(&deep_read).unwrap().contains("SECRET_CLI_DEEP_296"));
    let deep_text = fixture.run(&["read", &article_id]);
    assert!(deep_text.status.success());
    let deep_text = stdout(&deep_text);
    assert!(deep_text.contains("重新剪藏"), "{deep_text}");
    assert!(deep_text.contains("opaque_encoding"), "{deep_text}");
    assert!(!deep_text.contains("SECRET_CLI_DEEP_296"));
    assert_eq!(fs::read(&content_path).unwrap(), deep_before, "隔离旧 content.md 不得改写");
    assert_eq!(fs::read(&item_path).unwrap(), item_before, "隔离旧 item.json 不得改写");

    let quiet_out = fixture._dir.path().join("cli-quiet-deep");
    let quiet = fixture.json(&[
        "export-quiet",
        &article_id,
        "--out",
        quiet_out.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(quiet["quarantined"], true);
    assert_eq!(quiet["quarantine_reason"], "opaque_encoding");
    let quiet_file = quiet["files"][0].as_str().unwrap();
    let quiet_md = fs::read_to_string(quiet_file).unwrap();
    assert!(quiet_md.contains("重新剪藏"), "{quiet_md}");
    assert!(!quiet_md.contains("SECRET_CLI_DEEP_296"));
}
