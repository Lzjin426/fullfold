//! 黑盒考卷 1 & 考卷 2（CLI 侧）：
//! - 同名文件夹防查串 + 多库防串库：复制给 Agent 生成的 `--folder-id ... --library ...`
//!   命令真实喂给 `fullfold-cli` 执行；
//! - 关闭「允许写入」时写命令必须被拒绝；CLI 不暴露高危永久删除命令。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use fullfold_core::ai_ref::{
    folder_reference, tag_reference, AiLibraryRef, AiReadOnlySource, AiReadOnlyImageRef,
    AiItemKind, AiItemRef, items_reference, read_only_image_reference,
};
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold, Highlight, Patch,
    ScopeFilter,
};
use serde_json::Value;
use tempfile::TempDir;

const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

struct Env {
    _dir: TempDir,
    default_lib: PathBuf,
    project_lib: PathBuf,
    settings: PathBuf,
}

fn import_image(backend: &Fullfold, tmp: &Path, name: &str) -> String {
    let file = tmp.join(name);
    // PNG 解码器忽略 IEND 之后的尾随字节；追加唯一字节保证每个夹具 SHA-256 不同、不被去重。
    let mut bytes = PNG.to_vec();
    bytes.extend_from_slice(name.as_bytes());
    fs::write(&file, bytes).expect("写图片");
    let report = backend
        .import(
            vec![fullfold_core::ImportSource::Paths(vec![file])],
            &mut |_| {},
        )
        .expect("导入图片");
    assert_eq!(report.imported_ids.len(), 1, "夹具图片应唯一入库：{name}");
    report.imported_ids[0].clone()
}

fn add_to_folder(backend: &Fullfold, item: &String, folder: &str) {
    backend
        .patch(
            item,
            &Patch {
                add_folders: vec![folder.to_string()],
                ..Patch::default()
            },
        )
        .expect("归入文件夹");
}

/// 在库里建 A/参考 与 B/参考 两个同名子文件夹，并各放一张标题可区分的图片。
fn seed_library(root: &Path, tag: &str, tmp: &Path) -> (String, String) {
    let backend = Fullfold::open(root).expect("创建图库");
    let a = backend
        .create_folder_in("A", None, ScopeFilter::Gallery)
        .unwrap();
    let b = backend
        .create_folder_in("B", None, ScopeFilter::Gallery)
        .unwrap();
    let a_ref = backend
        .create_folder_in("参考", Some(&a.id), ScopeFilter::Gallery)
        .unwrap();
    let b_ref = backend
        .create_folder_in("参考", Some(&b.id), ScopeFilter::Gallery)
        .unwrap();

    let img_a = import_image(&backend, tmp, &format!("{tag}-a.png"));
    let img_b = import_image(&backend, tmp, &format!("{tag}-b.png"));
    add_to_folder(&backend, &img_a, &a_ref.id);
    add_to_folder(&backend, &img_b, &b_ref.id);
    // 根目录再放一张，验证查询只返回目标子文件夹条目。
    let root_img = import_image(&backend, tmp, &format!("{tag}-root.png"));
    let _ = root_img;
    (a_ref.id, b_ref.id)
}

/// 把引用文本里「查询: 」那一行拆成 argv（支持双引号与转义）。
fn command_args(reference: &str) -> Vec<String> {
    let line = reference
        .lines()
        .find_map(|line| line.strip_prefix("查询: "))
        .expect("引用文本应包含查询命令");
    let mut args: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => quoted = !quoted,
            '\\' if quoted => {
                if let Some(next) = chars.next() {
                    if matches!(next, '"' | '$' | '`' | '\\') {
                        current.push(next);
                    } else {
                        current.push('\\');
                        current.push(next);
                    }
                }
            }
            ' ' | '\t' if !quoted => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            other => current.push(other),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    assert_eq!(args.first().map(String::as_str), Some("fullfold-cli"));
    args.remove(0);
    args
}

fn run_cli(config: &Path, args: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fullfold-cli"))
        .args(args)
        .env("FULLFOLD_CONFIG", config)
        .env_remove("FULLFOLD_LIBRARY")
        .output()
        .expect("运行 fullfold-cli")
}

fn json_stdout(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "命令失败：stdout={}\nstderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout.trim().lines().count(), 1, "--json 必须是单行稳定输出：{stdout}");
    serde_json::from_str(stdout.trim()).expect("stdout 是 JSON")
}

fn titles(value: &Value) -> Vec<String> {
    value["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["title"].as_str().unwrap().to_string())
        .collect()
}

fn setup() -> Env {
    let dir = TempDir::new().expect("临时目录");
    let default_lib = dir.path().join("默认图库");
    let project_lib = dir.path().join("项目 图库");
    let tmp = dir.path().join("seed");
    fs::create_dir_all(&tmp).unwrap();
    let settings = dir.path().join("settings.json");
    fs::write(
        &settings,
        serde_json::json!({
            "last": default_lib.display().to_string(),
            "cli_enabled": true,
            "cli_write_enabled": true,
        })
        .to_string(),
    )
    .unwrap();
    Env {
        _dir: dir,
        default_lib,
        project_lib,
        settings,
    }
}

/// 考卷 1：同名文件夹防查串 + 多库防串库（生成引用命令后真实执行 CLI）。
#[test]
fn exam1_folder_reference_queries_exact_folder_and_library() {
    let env = setup();
    let tmp = env._dir.path().join("seed");
    let (default_a_ref, default_b_ref) = seed_library(&env.default_lib, "默认", &tmp);
    let (project_a_ref, project_b_ref) = seed_library(&env.project_lib, "项目", &tmp);
    let default_backend = Fullfold::open(&env.default_lib).unwrap();
    let project_backend = Fullfold::open(&env.project_lib).unwrap();

    // 给条目设置可区分的标题。
    for (backend, ids, titles) in [
        (&default_backend, [default_a_ref.as_str(), default_b_ref.as_str()], ["默认A参考", "默认B参考"]),
        (&project_backend, [project_a_ref.as_str(), project_b_ref.as_str()], ["项目A参考", "项目B参考"]),
    ] {
        // 文件夹 ID 不是条目 ID：直接从库里找归属该文件夹的条目并改标题。
        for (folder_id, title) in ids.into_iter().zip(titles) {
            let page = backend
                .query(
                    &fullfold_core::Filter {
                        folders: vec![folder_id.to_string()],
                        ..Default::default()
                    },
                    fullfold_core::Sort::AddedDesc,
                    0,
                    50,
                )
                .unwrap();
            for item in page.items {
                backend
                    .patch(&item.id, &Patch { title: Some(title.into()), ..Default::default() })
                    .unwrap();
            }
        }
    }

    // 同一图库里同名文件夹用 --folder 名称应报重名，--folder-id 精确命中。
    let ambiguous = run_cli(
        &env.settings,
        &[
            "list".into(),
            "--folder".into(),
            "参考".into(),
            "--json".into(),
        ],
    );
    assert_eq!(ambiguous.status.code(), Some(2), "同名文件夹按名称查询必须报重名");
    assert!(String::from_utf8_lossy(&ambiguous.stderr).contains("文件夹名不唯一"));

    // 非默认图库：引用必须带 --library，命令真实执行只返回该项目图库对应子文件夹。
    let project_ref = folder_reference(
        &AiLibraryRef::new(&env.project_lib, false),
        &project_b_ref,
        "参考",
        1,
    );
    assert!(
        project_ref.contains(&format!(
            "--library \"{}\"",
            env.project_lib.display()
        )),
        "非默认图库引用必须携带 --library：{project_ref}"
    );
    let project_args = command_args(&project_ref);
    assert!(project_args.contains(&"--folder-id".to_string()));
    let project_result = json_stdout(&run_cli(&env.settings, &project_args));
    assert_eq!(titles(&project_result), vec!["项目B参考"]);
    assert_eq!(project_result["total"], 1);

    // 非默认图库的 A/参考 同样不会混入 B/参考 或默认图库。
    let project_a = folder_reference(
        &AiLibraryRef::new(&env.project_lib, false),
        &project_a_ref,
        "参考",
        1,
    );
    let project_a_result = json_stdout(&run_cli(&env.settings, &command_args(&project_a)));
    assert_eq!(titles(&project_a_result), vec!["项目A参考"]);

    // 默认图库不带 --library，命令按设置里的 last 命中默认图库的 A/参考。
    let default_ref = folder_reference(
        &AiLibraryRef::new(&env.default_lib, true),
        &default_a_ref,
        "参考",
        1,
    );
    assert!(!default_ref.contains("--library"), "默认图库不应追加 --library：{default_ref}");
    let default_result = json_stdout(&run_cli(&env.settings, &command_args(&default_ref)));
    assert_eq!(titles(&default_result), vec!["默认A参考"]);
    assert_eq!(default_result["total"], 1);

    // 默认图库的 B/参考 也不会混入 A/参考。
    let default_b = folder_reference(
        &AiLibraryRef::new(&env.default_lib, true),
        &default_b_ref,
        "参考",
        1,
    );
    let default_b_result = json_stdout(&run_cli(&env.settings, &command_args(&default_b)));
    assert_eq!(titles(&default_b_result), vec!["默认B参考"]);

    // 不存在的文件夹 ID 应返回 4（not_found），绝不退化成全库查询。
    let missing = run_cli(
        &env.settings,
        &[
            "list".into(),
            "--folder-id".into(),
            "fld_missing".into(),
            "--json".into(),
        ],
    );
    assert_eq!(missing.status.code(), Some(4));
}

/// 考卷 2（CLI 侧）：默认只读；关闭「允许写入」时写命令全部拒绝且数据不变。
#[test]
fn exam2_write_commands_are_rejected_without_write_permission() {
    let dir = TempDir::new().expect("临时目录");
    let lib = dir.path().join("图库");
    let backend = Fullfold::open(&lib).unwrap();
    let tmp = dir.path().join("seed");
    fs::create_dir_all(&tmp).unwrap();
    let image = import_image(&backend, &tmp, "a.png");
    let settings = dir.path().join("settings.json");
    fs::write(
        &settings,
        serde_json::json!({
            "last": lib.display().to_string(),
            "cli_enabled": true,
        })
        .to_string(),
    )
    .unwrap();

    for args in [
        vec!["tag", image.as_str(), "--add", "x", "--json"],
        vec!["archive", image.as_str(), "--json"],
        vec!["note", image.as_str(), "hello", "--json"],
        vec!["folder", "create", "新文件夹", "--json"],
        vec!["file", image.as_str(), "--status", "filed", "--json"],
        vec!["video-engines", "install", "--json"],
        vec!["video-engines", "install", "--tool", "ffmpeg", "--json"],
    ] {
        let args: Vec<String> = args.into_iter().map(String::from).collect();
        let output = run_cli(&settings, &args);
        assert_eq!(output.status.code(), Some(5), "写命令应被拒绝：{args:?}");
        let err: Value =
            serde_json::from_str(String::from_utf8_lossy(&output.stderr).trim()).unwrap();
        assert_eq!(err["ok"], false);
        assert_eq!(err["error"]["code"], "cli_write_disabled");
    }

    // 只读命令仍可用，且数据没有任何变化。
    let list = json_stdout(&run_cli(
        &settings,
        &["list".into(), "--json".into()],
    ));
    assert_eq!(list["total"], 1);
    let item = &list["items"][0];
    assert_eq!(item["tags"], serde_json::json!([]));
    let folders = json_stdout(&run_cli(
        &settings,
        &["folder".into(), "list".into(), "--json".into()],
    ));
    assert!(folders["folders"].as_array().unwrap().is_empty());

    // 显式开启写入后同一命令成功。
    fs::write(
        &settings,
        serde_json::json!({
            "last": lib.display().to_string(),
            "cli_enabled": true,
            "cli_write_enabled": true,
        })
        .to_string(),
    )
    .unwrap();
    let tagged = json_stdout(&run_cli(
        &settings,
        &["tag".into(), image.clone(), "--add".into(), "x".into(), "--json".into()],
    ));
    assert_eq!(tagged["ok"], true);
    let list = json_stdout(&run_cli(
        &settings,
        &["list".into(), "--json".into()],
    ));
    assert_eq!(list["items"][0]["tags"], serde_json::json!(["x"]));
}

#[cfg(fullfold_dev_edition)]
#[test]
fn exam2_dev_samples_write_actions_respect_write_gate() {
    let dir = TempDir::new().expect("临时目录");
    let lib = dir.path().join("图库");
    let _backend = Fullfold::open(&lib).unwrap();
    let settings = dir.path().join("settings.json");
    fs::write(
        &settings,
        serde_json::json!({
            "last": lib.display().to_string(),
            "cli_enabled": true,
        })
        .to_string(),
    )
    .unwrap();

    for args in [
        vec!["dev-samples", "--json"],
        vec!["dev-samples", "--seed", "--json"],
        vec!["dev-samples", "--reset", "--json"],
        vec!["dev-samples", "--status", "--seed", "--json"],
    ] {
        let args: Vec<String> = args.into_iter().map(String::from).collect();
        let output = run_cli(&settings, &args);
        assert_eq!(output.status.code(), Some(5), "开发版写操作应被拒绝：{args:?}");
        let err: Value =
            serde_json::from_str(String::from_utf8_lossy(&output.stderr).trim()).unwrap();
        assert_eq!(err["error"]["code"], "cli_write_disabled");
    }

    // --status 是只读查询，关闭写入时仍可用。
    let status_args: Vec<String> = ["dev-samples", "--status", "--json"]
        .into_iter()
        .map(String::from)
        .collect();
    let status = json_stdout(&run_cli(&settings, &status_args));
    assert_eq!(status["ok"], true);
    assert!(status["manifest"].is_null());
}

/// 考卷 2（格式覆盖）：单图、多选 3 张、带批注剪藏、标签、外部只读图片。
#[test]
fn exam2_reference_format_covers_all_objects_with_real_paths() {
    let dir = TempDir::new().expect("临时目录");
    let lib_root = dir.path().join("灵感图库");
    let lib = Fullfold::open(&lib_root).unwrap();
    let tmp = dir.path().join("seed");
    fs::create_dir_all(&tmp).unwrap();
    let library = AiLibraryRef::new(&lib_root, true);

    let mut images: Vec<AiItemRef> = Vec::new();
    for index in 1..=3 {
        let id = import_image(&lib, &tmp, &format!("img-{index}.png"));
        lib.patch(
            &id,
            &Patch {
                title: Some(format!("图片{index}")),
                tags: Some(vec!["极简".into()]),
                ..Default::default()
            },
        )
        .unwrap();
        let item = lib.item(&id).unwrap();
        images.push(AiItemRef {
            id: item.id.clone(),
            title: item.title.clone(),
            kind: AiItemKind::Image,
            tags: item.tags.clone(),
            highlight_count: 0,
            source_url: None,
            added_at_ms: item.added_at,
            ext: item.ext.clone(),
            trashed: false,
            quarantine: None,
        });
    }

    // 单图格式：真实可读路径。
    let single = items_reference(&library, &images[..1]);
    assert!(single.starts_with("[Fullfold 图片] 图片1（#极简）\n路径: "));
    let single_path = single
        .lines()
        .find_map(|line| line.strip_prefix("路径: "))
        .unwrap();
    assert!(Path::new(single_path).is_file(), "单图路径必须真实可读：{single_path}");
    assert!(single.contains("ID: cap_"));
    assert!(single.contains("fullfold-cli read "));

    // 多选 3 张：紧凑列出 3 条路径与 ID。
    let multi = items_reference(&library, &images);
    assert_eq!(multi.matches("[Fullfold 图片]").count(), 3);
    for path in multi
        .lines()
        .filter_map(|line| line.strip_prefix("路径: "))
    {
        assert!(Path::new(path).is_file(), "多选路径必须真实可读：{path}");
    }

    // 带批注剪藏。
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://data.nlr.gov/report".into(),
            title: "变速箱可靠性试验".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "# 变速箱可靠性试验\n\n第一段正文。\n".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let article_id = lib.save_capture(&payload, &mut |_| {}).unwrap().items[0].clone();
    lib.patch(
        &article_id,
        &Patch {
            highlights: Some(vec![Highlight {
                id: "hl_1".into(),
                start: 0,
                end: 4,
                quote: "第一段正".into(),
                color: "yellow".into(),
                style: Default::default(),
                note: "重点".into(),
                created_at: 1,
                prefix: String::new(),
                suffix: String::new(),
            }]),
            ..Default::default()
        },
    )
    .unwrap();
    let article = lib.item(&article_id).unwrap();
    let clip_ref = items_reference(
        &library,
        &[AiItemRef {
            id: article.id.clone(),
            title: article.title.clone(),
            kind: AiItemKind::Article,
            tags: article.tags.clone(),
            highlight_count: article.highlights.len(),
            source_url: article.source_url.clone(),
            added_at_ms: article.added_at,
            ext: article.ext.clone(),
            trashed: false,
            quarantine: None,
        }],
    );
    assert!(clip_ref.starts_with("[Fullfold 剪藏] 变速箱可靠性试验（含 1 条高亮批注 · data.nlr.gov）\n正文: "));
    let content_path = clip_ref
        .lines()
        .find_map(|line| line.strip_prefix("正文: "))
        .unwrap();
    assert!(Path::new(content_path).is_file(), "剪藏正文路径必须真实可读：{content_path}");
    assert!(clip_ref.contains(&format!("ID: {article_id}（可用 fullfold-cli read {article_id} --json 读取全文与全部批注）")));

    // 标签引用。
    let tag_ref = tag_reference(&library, "极简", 3);
    assert_eq!(
        tag_ref,
        "[Fullfold 标签] #极简（3 项）\n查询: fullfold-cli list --tag 极简 --json"
    );

    // 外部只读图库图片：只复制真实只读路径与来源说明，不带 CLI 写线索、不出现 --library。
    let quiet_root = fullfold_core::meta_dir(&lib_root).join("cache");
    let external_file = tmp.join("readonly.png");
    fs::write(&external_file, PNG).unwrap();
    let readonly = read_only_image_reference(&AiReadOnlyImageRef {
        source: AiReadOnlySource::Quiet,
        repo_name: Some("我的笔记".into()),
        name: "readonly.png".into(),
        path: Some(external_file.clone()),
        source_id: None,
    });
    assert!(readonly.starts_with("[Fullfold 只读图片 · Quiet] readonly.png"));
    assert!(readonly.contains(&format!("路径: {}", external_file.display())));
    assert!(readonly.contains("只读"));
    assert!(!readonly.contains("fullfold-cli"));
    let _ = quiet_root;

    // 非默认图库的多选引用：每条命令都自动带引号安全的 --library。
    let project_root = dir.path().join("项目 图库");
    let project = AiLibraryRef::new(&project_root, false);
    let project_ref = items_reference(&project, &images[..1]);
    assert!(project_ref.contains(&format!(
        "--library \"{}\" read ",
        project_root.display()
    )));
}

#[test]
fn help_does_not_expose_destructive_delete_commands() {
    let dir = TempDir::new().unwrap();
    let settings = dir.path().join("settings.json");
    fs::write(&settings, r#"{"cli_enabled":true}"#).unwrap();
    let output = run_cli(&settings, &["--help".into()]);
    assert!(output.status.success());
    let help = String::from_utf8_lossy(&output.stdout).to_lowercase();
    assert!(help.contains("list"));
    for banned in ["purge", "empty-trash", "delete-item", "永久删除", "清库"] {
        assert!(!help.contains(banned), "CLI 不应暴露高危删除入口：{banned}");
    }
}
