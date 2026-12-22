use std::fs::{self, File};
use std::process::{Command, Output, Stdio};

use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold, Patch,
};
use serde_json::{Value, json};
use tempfile::tempdir;

fn result(output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn cli_queries_preserve_staging_and_independent_cli_writes_survive_a_stale_backend() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("library");
    let stale = Fullfold::open(&root).unwrap();
    let core_folder = stale.create_folder("Core", None).unwrap();
    let article_id = stale
        .save_capture(
            &CapturePayload {
                kind: CaptureKind::Article,
                source: CaptureSource {
                    url: "https://example.com/library-transaction".into(),
                    title: "Local regression fixture".into(),
                    ..Default::default()
                },
                article: Some(CaptureArticle {
                    markdown: "# Local fixture\n\nTest paragraph.".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
            &mut |_| {},
        )
        .unwrap()
        .items
        .remove(0);

    let staging = fullfold_core::staging_dir(&root);
    assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);
    let original = stale.original_path(&article_id).unwrap();
    let published = original.parent().unwrap().parent().unwrap();
    assert!(published.join("item.json").exists());
    assert!(!published.join("owner.lock").exists());
    let active = staging.join("active");
    let abandoned = staging.join("abandoned");
    fs::create_dir(&active).unwrap();
    fs::create_dir(&abandoned).unwrap();
    let lease = File::create(active.join("owner.lock")).unwrap();
    lease.lock().unwrap();
    fs::write(abandoned.join("owner.lock"), b"{}").unwrap();

    let config = temp.path().join("settings.json");
    fs::write(
        &config,
        json!({"cli_enabled": true, "cli_write_enabled": true, "last": root}).to_string(),
    )
    .unwrap();
    let cli = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_fullfold-cli"));
        command
            .args(args)
            .arg("--json")
            .env("FULLFOLD_CONFIG", &config)
            .env_remove("FULLFOLD_LIBRARY")
            .env("APPDATA", temp.path())
            .env("LOCALAPPDATA", temp.path())
            .env("HOME", temp.path())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    };

    for args in [
        &["status"][..],
        &["list"][..],
        &["search", "fixture"][..],
        &["folder", "list"][..],
        &["read", &article_id][..],
    ] {
        result(cli(args).output().unwrap());
        assert!(abandoned.exists());
        assert!(active.exists());
    }

    let first = cli(&["folder", "create", "CLI first"]).spawn().unwrap();
    let second = cli(&["folder", "create", "CLI second"]).spawn().unwrap();
    result(first.wait_with_output().unwrap());
    result(second.wait_with_output().unwrap());
    assert!(active.exists());
    assert!(!abandoned.exists());

    stale
        .rename_folder(&core_folder.id, "Core renamed")
        .unwrap();
    let names = stale
        .folders()
        .unwrap()
        .into_iter()
        .map(|folder| folder.name)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        names,
        ["CLI first", "CLI second", "Core renamed"]
            .map(String::from)
            .into()
    );
    let disk: Value = serde_json::from_slice(
        &fs::read(fullfold_core::meta_dir(&root).join("library.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(disk["revision"], 4);
    assert_eq!(disk["folders"].as_array().unwrap().len(), 3);

    stale
        .patch(
            &article_id,
            &Patch {
                add_folders: vec![core_folder.id.clone()],
                ..Default::default()
            },
        )
        .unwrap();
    let note = cli(&[
        "note",
        &article_id,
        "CLI note concurrent with folder cleanup",
    ])
    .spawn()
    .unwrap();
    stale.delete_folder(&core_folder.id).unwrap();
    result(note.wait_with_output().unwrap());
    let item = stale.item(&article_id).unwrap();
    assert_eq!(item.note, "CLI note concurrent with folder cleanup");
    assert!(item.folders.is_empty());
}
