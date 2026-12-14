//! `bg::quiet_sync` 集成测试：Quiet DocxXML 导出、批注锚定、资产回滚与双向同步扫描。

#![cfg(not(target_family = "wasm"))]

use std::process::Command;
use std::sync::Arc;

use fullfold_app::bg::quiet_sync::{
    quiet_import, quiet_push_notes_with_bin, quiet_sync_scan_collect_for_test, replace_xml_title,
    stage_xml_assets, summarize_quiet_import,
};
use fullfold_app::bg::{Msg, SharedBackend};
use fullfold_app::quiet_cli;
use fullfold_core::{Fullfold, Highlight, ItemId, Patch, QuietPendingComment};

#[allow(clippy::too_many_arguments)]
fn run_quiet_import(
    backend: &SharedBackend,
    bin: &std::path::Path,
    ids: &[ItemId],
    target_in: &str,
    title_override: Option<&str>,
    include_highlights: bool,
    open_after: bool,
    library_root: Option<&std::path::Path>,
    cli_library: Option<&std::path::Path>,
    relink: bool,
) -> std::result::Result<String, String> {
    quiet_import(
        backend,
        bin,
        ids,
        target_in,
        title_override,
        include_highlights,
        open_after,
        library_root,
        cli_library,
        relink,
        &mut |_, _, _| {},
    )
}

#[test]
fn summary_never_hides_partial_failures() {
    // 全部成功
    let ok = summarize_quiet_import(3, 0, &[], "inbox", true, Some("inbox/a.xml")).unwrap();
    assert_eq!(ok, "已导出 3 篇富文本文档到 Quiet：inbox");

    // 部分失败：不能静默当成功
    let err = summarize_quiet_import(
        2,
        0,
        &[("失败的篇".to_string(), "not_found: [[x]]".to_string())],
        "inbox",
        true,
        Some("inbox/b.xml"),
    )
    .unwrap_err();
    assert!(err.contains("已导出 2 篇，1 篇失败"), "{err}");
    assert!(err.contains("首条「失败的篇」：not_found"), "{err}");

    // 全失败：直接给出原因
    let err = summarize_quiet_import(
        0,
        0,
        &[("甲".to_string(), "坏了".to_string())],
        "inbox",
        true,
        None,
    )
    .unwrap_err();
    assert_eq!(err, "「甲」：坏了");

    // 单篇成功回显真实路径
    let ok = summarize_quiet_import(1, 0, &[], "inbox", false, Some("inbox/标题.xml")).unwrap();
    assert_eq!(ok, "已导出到 Quiet：inbox/标题.xml");

    // 已关联的整批被跳过：不造文档，也不能报成失败。
    let ok = summarize_quiet_import(0, 2, &[], "inbox", true, None).unwrap();
    assert_eq!(ok, "所选 2 篇已在 Quiet 中，未重复创建");
    let mixed = summarize_quiet_import(1, 1, &[], "inbox", true, Some("inbox/x.xml")).unwrap();
    assert_eq!(mixed, "已导出 1 篇富文本文档到 Quiet：inbox，跳过 1 篇已关联");
}


#[test]
fn quiet_import_reports_missing_items_without_touching_quiet() {
    // 只喂读不到的条目：不会调用 quiet CLI，也不会碰任何真实 Quiet 库。
    let base = std::env::temp_dir().join(format!(
        "fullfold_bg_quiet_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    let backend: SharedBackend = Arc::new(Fullfold::open(&base).unwrap());
    let err = run_quiet_import(
        &backend,
        std::path::Path::new("quiet-not-a-real-binary"),
        &["item-does-not-exist".to_string()],
        "inbox",
        None,
        true,
        false,
        None,
        None,
        false,
    )
    .unwrap_err();
    assert!(err.contains("item-does-not-exist"), "{err}");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
    assert!(!base.exists(), "临时图库应被清掉：{}", base.display());
}
fn write_mock_quiet(base: &std::path::Path, old: bool) -> (std::path::PathBuf, std::path::PathBuf) {
    let calls = base.join("calls.log");
    let args_log = base.join("args.log");
    let py = base.join("mock_quiet.py");
    let script = format!(
        r#"import sys, os, json, re, pathlib
import xml.etree.ElementTree as ET
state = pathlib.Path(r'{base}')
args = sys.argv[1:]
with open(r'{args_log}', 'a', encoding='utf-8') as f:
    f.write('\t'.join(args) + '\n')
if '--library' in args:
    i = args.index('--library'); lib = pathlib.Path(args[i+1]).name
    rest = args[:i] + args[i+2:]
    target = rest[rest.index('--in') + 1] if '--in' in rest else ''
    if target:
        print('error: no folder ' + target, file=sys.stderr); sys.exit(1)
    args = rest
cmd = args[0]
if cmd == 'import':
    src = pathlib.Path(args[1]); target = args[args.index('--in') + 1]
    if target == 'fail':
        print('error: import failed by mock', file=sys.stderr); sys.exit(1)
    xml = src.read_text(encoding='utf-8')
    title = re.search(r'<title>(.*?)</title>', xml).group(1)
    dest = state / 'docs' / target
    dest.mkdir(parents=True, exist_ok=True)
    out = dest / (title + '.xml')
    out.write_text(xml, encoding='utf-8')
    root = ET.fromstring('<root>' + xml + '</root>')
    blocks = []
    top = 0
    for child in root:
        if child.tag == 'title':
            continue
        if child.tag == 'blockquote':
            top += 1
            root_ref = '#%d~q%02d' % (top, top)
            blocks.append({{'ref': root_ref, 'text': '', 'kind': 'quote', 'depth': 0}})
            for j, para in enumerate(list(child), 1):
                text = ''.join(para.itertext()).strip()
                if text:
                    blocks.append({{'ref': '%s.%d~c%02d' % (root_ref, j, j), 'text': text, 'kind': para.tag, 'depth': 1}})
            continue
        text = ''.join(child.itertext()).strip()
        if text:
            top += 1
            blocks.append({{'ref': '#%d~b%02d' % (top, top), 'text': text, 'kind': child.tag, 'depth': 0}})
    (state / 'blocks.json').write_text(json.dumps({{'blocks': blocks}}), encoding='utf-8')
    (state / 'doc.txt').write_text(str(out.relative_to(state)), encoding='utf-8')
    print(json.dumps({{'changes': [{{'path': str(out.relative_to(state))}}]}}))
elif cmd == 'blocks':
    data = state / 'blocks.json'
    print(data.read_text(encoding='utf-8') if data.exists() else '{{"blocks": []}}')
elif cmd == 'info':
    if (state / 'missing').exists():
        print(json.dumps({{'error': {{'code': 'not_found', 'message': 'no document "' + args[1] + '"'}}}}), file=sys.stderr)
        sys.exit(3)
    rev_path = state / 'rev.txt'
    rev = rev_path.read_text(encoding='utf-8').strip() if rev_path.exists() else 'rev-a'
    print(json.dumps({{'path': args[1], 'title': 'mock', 'modified': '2026-12-12 22:00', 'size': 10, 'rev': rev}}))
elif cmd == 'read':
    if (state / 'read_fail').exists():
        print('error[io]: read failed by mock', file=sys.stderr); sys.exit(1)
    data = state / 'read.md'
    sys.stdout.write(data.read_text(encoding='utf-8') if data.exists() else '# mock\\n')
elif cmd == 'comments':
    data = state / 'comments.json'
    print(data.read_text(encoding='utf-8') if data.exists() else '{{"comments": []}}')
elif cmd == 'comment' and len(args) > 1 and args[1] == 'edit':
    doc = args[2]; cid = args[3]
    note = args[args.index('--reply') + 2]
    with open(r'{calls}', 'a', encoding='utf-8') as f:
        f.write('\t'.join(args) + '\n')
    (state / 'rev.txt').write_text('rev-edit', encoding='utf-8')
    print(json.dumps({{'comment': {{'id': cid, 'replies': [{{'id': args[args.index('--reply') + 1], 'text': note}}]}}, 'changes': [{{'rev': 'rev-edit'}}]}}))
elif cmd == 'comment' and len(args) > 1 and args[1] == 'delete':
    doc = args[2]; cid = args[3]
    with open(r'{calls}', 'a', encoding='utf-8') as f:
        f.write('\t'.join(args) + '\n')
    (state / 'rev.txt').write_text('rev-delete', encoding='utf-8')
    print(json.dumps({{'id': cid, 'deleted': True, 'changes': [{{'rev': 'rev-delete'}}]}}))
elif cmd == 'comment':
    target = args[1]; ref = target.split('#', 1)[1]
    text = args[2]; quote = args[args.index('--quote') + 1]
    occurrence = int(args[args.index('--occurrence') + 1])
    data = json.loads((state / 'blocks.json').read_text(encoding='utf-8'))
    block = next((b for b in data['blocks'] if b['ref'] == '#' + ref), None)
    if block is None:
        print('error: block not found ' + ref, file=sys.stderr); sys.exit(1)
    count = block['text'].count(quote)
    if count == 0 or occurrence > count:
        print('error: quote not found / occurrence out of range', file=sys.stderr); sys.exit(1)
    with open(r'{calls}', 'a', encoding='utf-8') as f:
        f.write('\t'.join(args) + '\n')
    {comment_fail}
    seq_path = state / 'comment_seq.txt'
    seq = int(seq_path.read_text(encoding='utf-8')) if seq_path.exists() else 0
    seq += 1
    seq_path.write_text(str(seq), encoding='utf-8')
    cid = 'c%d' % seq
    rid = 'r%d' % seq
    (state / 'comments.json').write_text(json.dumps({{'comments': [
        {{'id': cid, 'status': 'open', 'quote': quote, 'author': 'Fullfold', 'at': 'now', 'replies': [{{'id': rid, 'author': 'Fullfold', 'at': 'now', 'text': text}}]}}
    ]}}), encoding='utf-8')
    (state / 'rev.txt').write_text('rev-comment', encoding='utf-8')
    print(json.dumps({{'added': {{'id': cid, 'replies': [{{'id': rid}}]}}, 'changes': [{{'path': args[1], 'rev': 'rev-comment'}}]}}))
elif cmd == 'run':
    sys.stdin.buffer.read()
    if (state / 'run_fail').exists():
        print('error: run failed by mock', file=sys.stderr); sys.exit(1)
    (state / 'rev.txt').write_text('rev-restore', encoding='utf-8')
    print(json.dumps({{'ok': True}}))
elif cmd == 'find':
    doc = state / 'doc.txt'
    if not doc.exists():
        print(json.dumps({{'total': 0, 'results': []}}))
    else:
        rev_path = state / 'rev.txt'
        rev = rev_path.read_text(encoding='utf-8').strip() if rev_path.exists() else 'rev-a'
        print(json.dumps({{'total': 1, 'results': [{{'path': doc.read_text(encoding='utf-8'), 'title': 'mock', 'rev': rev}}]}}))
elif cmd == 'insert':
    if (state / 'insert_fail').exists():
        print('error: insert failed by mock', file=sys.stderr); sys.exit(1)
    # 读原始字节：Windows 英文系统上 sys.stdin 按本地代码页解码，
    # 中文会变成孤立代理字符，再按 UTF-8 写出即报错。
    (state / 'summary.md').write_bytes(sys.stdin.buffer.read())
    (state / 'rev.txt').write_text('rev-insert', encoding='utf-8')
    print(json.dumps({{'changes': [{{'path': args[1], 'rev': 'rev-insert'}}]}}))
elif cmd == 'open':
    pass
else:
    print('unexpected ' + cmd, file=sys.stderr); sys.exit(2)
"#,
        base = base.display().to_string().replace('\\', "\\\\"),
        args_log = args_log.display().to_string().replace('\\', "\\\\"),
        calls = calls.display().to_string().replace('\\', "\\\\"),
        comment_fail = if old { "print('error[usage]: unknown command \"comment\"', file=sys.stderr); sys.exit(1)" } else { "pass" },
    );
    std::fs::write(&py, script).unwrap();
    // 测试跑在三端：Windows 用 .cmd，类 Unix 用带执行位的 .sh。
    #[cfg(windows)]
    let cmd_path = {
        let path = base.join("quiet.cmd");
        std::fs::write(
            &path,
            format!("@echo off\r\npython \"{}\" %*\r\n", py.display()),
        )
        .unwrap();
        path
    };
    #[cfg(unix)]
    let cmd_path = {
        use std::os::unix::fs::PermissionsExt;
        let path = base.join("quiet.sh");
        std::fs::write(
            &path,
            format!("#!/bin/sh\nexec python3 \"{}\" \"$@\"\n", py.display()),
        )
        .unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        path
    };
    (cmd_path, calls)
}

#[test]
fn xml_title_escapes_all_markup_characters() {
    let xml = replace_xml_title("<title>旧</title><p>x</p>", "A & B <x> \"q\" 'r'");
    assert_eq!(xml, "<title>A &amp; B &lt;x&gt; &quot;q&quot; &apos;r&apos;</title><p>x</p>");
}

#[test]
fn xml_assets_get_unique_names_and_escape_ampersands() {
    let base = std::env::temp_dir().join(format!("ff-assets-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let src = base.join("a&b.png");
    std::fs::write(&src, b"png").unwrap();
    let xml = "<p><img src=\".assets/a&amp;b.png\"/></p>";
    let (first, created) = stage_xml_assets(xml, std::slice::from_ref(&src), &["a&b.png".to_string()], "item1", Some(&base)).unwrap();
    assert_eq!(created.len(), 1);
    assert!(first.contains("src=\".assets/ff-item1-"), "{first}");
    assert!(!first.contains("a&amp;b.png"), "{first}");
    assert!(created[0].is_file());
    // 再导出一次：必须生成新文件，绝不能覆盖上一份文档引用的图片。
    let (second, created2) = stage_xml_assets(xml, std::slice::from_ref(&src), &["a&b.png".to_string()], "item1", Some(&base)).unwrap();
    assert_ne!(created[0], created2[0]);
    assert!(created[0].is_file() && created2[0].is_file());
    assert_ne!(first, second);

    // 缺图必须显式报错并清掉本次已写入的资产。
    let missing = base.join("missing.png");
    let err = stage_xml_assets(xml, std::slice::from_ref(&missing), &["a&b.png".to_string()], "item2", Some(&base)).unwrap_err();
    assert!(err.contains("复制图片资产失败"), "{err}");
    let leftovers = std::fs::read_dir(base.join(".assets")).unwrap().filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().starts_with("ff-item2-")).count();
    assert_eq!(leftovers, 0, "失败后应回滚本次资产");

    // Quiet 不认的格式（TIFF）要转成 PNG 再进 .assets。
    let tiff = base.join("scan.tiff");
    let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]));
    img.save_with_format(&tiff, image::ImageFormat::Tiff).unwrap();
    let tiff_xml = "<p><img src=\".assets/scan.tiff\"/></p>";
    let (converted, files) = stage_xml_assets(tiff_xml, std::slice::from_ref(&tiff), &["scan.tiff".to_string()], "item4", Some(&base)).unwrap();
    assert!(converted.contains(".png\""), "{converted}");
    assert_eq!(files[0].extension().and_then(|e| e.to_str()), Some("png"));

    // 只有未引用资产时，即使没有库根也不能误报。
    let (untouched, none) = stage_xml_assets("<p>无图</p>", std::slice::from_ref(&src), &["a&b.png".to_string()], "item3", None).unwrap();
    assert_eq!(untouched, "<p>无图</p>");
    assert!(none.is_empty());

    // 确实引用了本地图却没有库根，必须显式报错。
    let err = stage_xml_assets(xml, std::slice::from_ref(&src), &["a&b.png".to_string()], "item3", None).unwrap_err();
    assert!(err.contains("未找到目标 Quiet 库路径"), "{err}");
    let _ = std::fs::remove_dir_all(&base);
}

fn mock_article(backend: &SharedBackend, markdown: &str) -> ItemId {
    use fullfold_core::{CaptureArticle, CaptureKind, CapturePayload, CaptureSource};
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource { url: "https://example.com/hl".into(), title: "高亮集成".into(), ..Default::default() },
        article: Some(CaptureArticle { markdown: markdown.into(), html: "<p>x</p>".into(), ..Default::default() }),
        ..Default::default()
    };
    backend.save_capture(&payload, &mut |_| {}).unwrap().items[0].clone()
}

#[test]
fn mock_new_quiet_gets_inline_highlights_and_native_comments() {
    let base = std::env::temp_dir().join(format!("ff-mock-new-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    let md = "第一段有 **黄色** 与 绿色 高亮。\n\n第二段有 蓝色 和 粉色，以及 黄色 重复。\n";
    let id = mock_article(&backend, md);
    let mut hls = Vec::new();
    for (n, (quote, color, note)) in [
        ("黄色", "yellow", "黄批注"),
        ("绿色", "green", ""),
        ("蓝色", "blue", "蓝批注"),
        ("粉色", "pink", "粉批注"),
    ].iter().enumerate() {
        let start = md.find(quote).unwrap();
        hls.push(fullfold_core::Highlight {
            id: format!("hl{n}"), start, end: start + quote.len(),
            quote: quote.to_string(), color: color.to_string(), note: note.to_string(), created_at: 1,
        });
    }
    let start = md.rfind("黄色").unwrap();
    hls.push(fullfold_core::Highlight { id: "hl5".into(), start, end: start + 6, quote: "黄色".into(), color: "yellow".into(), note: "黄二".into(), created_at: 2 });
    backend.patch(&id, &Patch { highlights: Some(hls), ..Default::default() }).unwrap();

    let (bin, calls) = write_mock_quiet(&base, false);
    let msg = run_quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
    assert!(msg.contains("已导出"), "{msg}");
    let xml = std::fs::read_to_string(base.join("docs/inbox/高亮集成.xml")).unwrap();
    assert!(xml.contains("background-color=\"light-yellow\""), "{xml}");
    assert!(xml.contains("background-color=\"light-green\""), "{xml}");
    assert!(xml.contains("background-color=\"light-blue\""), "{xml}");
    assert!(xml.contains("background-color=\"light-red\""), "{xml}");
    assert!(!xml.contains("划词高亮与批注"), "{xml}");
    let log = std::fs::read_to_string(&calls).unwrap();
    assert_eq!(log.lines().count(), 4, "纯高亮不应调用 comment：{log}");
    assert!(log.contains("黄批注"), "{log}");
    assert!(log.contains("#3~b03\t黄二\t--quote\t黄色\t--occurrence\t1"), "跨块同词应各按块内 occurrence=1：{log}");
    assert!(!base.join("summary.md").exists(), "全部挂上时不应写文首汇总");

    // 关闭「包含高亮批注」：正文零 span、零 comment、零汇总。
    // 已关联条目再次导出会被跳过（不重复建档），先解除关联以验证导出开关本身。
    backend.quiet_unlink(&id).unwrap();
    let _ = std::fs::remove_file(&calls);
    let _ = std::fs::remove_file(base.join("summary.md"));
    run_quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, false, false, Some(&base), None, false).unwrap();
    let xml = std::fs::read_to_string(base.join("docs/inbox/高亮集成.xml")).unwrap();
    assert!(!xml.contains("background-color="), "关开关后不应有高亮：{xml}");
    assert!(!calls.exists(), "关开关后不应调用 comment");
    assert!(!base.join("summary.md").exists(), "关开关后不应写汇总");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn mock_comments_use_block_and_occurrence_for_cross_block_and_repeats() {
    let base = std::env::temp_dir().join(format!("ff-mock-blocks-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    // 标题、两个正文段都出现同一个词：批注必须落在各自正文块，标题不挂。
    let md = "# 同词\n\n同词 第一段。\n\n同词 第二段。\n";
    let id = mock_article(&backend, md);
    let first = md.find("同词 第一段").unwrap();
    let second = md.find("同词 第二段").unwrap();
    let hls = vec![
        fullfold_core::Highlight { id: "hl2".into(), start: second, end: second + "同词".len(), quote: "同词".into(), color: "blue".into(), note: "第二段批注".into(), created_at: 2 },
        fullfold_core::Highlight { id: "hl1".into(), start: first, end: first + "同词".len(), quote: "同词".into(), color: "yellow".into(), note: "第一段批注".into(), created_at: 1 },
    ];
    backend.patch(&id, &Patch { title: Some("同词".into()), highlights: Some(hls), ..Default::default() }).unwrap();
    let (bin, calls) = write_mock_quiet(&base, false);
    // B1：target_in 带库名前缀，生产路径不得传 --library。
    run_quiet_import(&backend, &bin, std::slice::from_ref(&id), "doc/00-inbox", None, true, false, Some(&base), None, false).unwrap();
    let args = std::fs::read_to_string(base.join("args.log")).unwrap();
    assert!(!args.contains("--library"), "生产导出不能传 --library：{args}");
    assert!(args.contains("--in\tdoc/00-inbox") || args.contains("--in doc/00-inbox"), "{args}");
    let log = std::fs::read_to_string(&calls).unwrap();
    assert!(log.contains("第一段批注") && log.contains("#2~b02"), "第一段应挂首个正文块：{log}");
    assert!(log.contains("第二段批注") && log.contains("#3~b03"), "第二段应挂第二个正文块：{log}");
    assert!(!log.contains("#1~q01"), "元信息/标题块不能挂批注：{log}");
    assert_eq!(log.lines().filter(|l| l.contains("--occurrence\t1")).count(), 2, "每块内都是第 1 次：{log}");

    // 同一块内先纯高亮、后带批注：批注必须用 occurrence=2。
    let md2 = "先 同词 再 同词 收尾\n";
    let id2 = mock_article(&backend, md2);
    let a = md2.find("同词").unwrap();
    let b = md2.rfind("同词").unwrap();
    backend.patch(&id2, &Patch { highlights: Some(vec![
        fullfold_core::Highlight { id: "p".into(), start: a, end: a + 6, quote: "同词".into(), color: "green".into(), note: String::new(), created_at: 1 },
        fullfold_core::Highlight { id: "n".into(), start: b, end: b + 6, quote: "同词".into(), color: "pink".into(), note: "第二次批注".into(), created_at: 2 },
    ]), ..Default::default() }).unwrap();
    let _ = std::fs::remove_file(&calls);
    run_quiet_import(&backend, &bin, std::slice::from_ref(&id2), "doc", None, true, false, Some(&base), None, false).unwrap();
    let log = std::fs::read_to_string(&calls).unwrap();
    assert!(log.contains("第二次批注"), "{log}");
    assert!(log.contains("--occurrence\t2"), "同块内第二次应 occurrence=2：{log}");
    assert_eq!(log.lines().count(), 1, "纯高亮不应建批注：{log}");

    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

fn mock_block_ref(base: &std::path::Path, needle: &str) -> String {
    let value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(base.join("blocks.json")).unwrap()).unwrap();
    value["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|b| b["text"].as_str().unwrap_or("").contains(needle))
        .unwrap()["ref"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn long_title_inside_later_body_does_not_skip_earlier_comments() {
    let base = std::env::temp_dir().join(format!("ff-mock-title-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    let title = "这是一个超过八个字的标题";
    let md = "前段 批注甲。\n\n后段 这是一个超过八个字的标题 出现。\n\n尾段 批注乙。\n";
    let id = mock_article(&backend, md);
    let a = md.find("批注甲").unwrap();
    let b = md.find("批注乙").unwrap();
    backend.patch(&id, &Patch {
        title: Some(title.into()),
        highlights: Some(vec![
            fullfold_core::Highlight { id: "a".into(), start: a, end: a + 9, quote: "批注甲".into(), color: "yellow".into(), note: "甲".into(), created_at: 1 },
            fullfold_core::Highlight { id: "b".into(), start: b, end: b + 9, quote: "批注乙".into(), color: "blue".into(), note: "乙".into(), created_at: 2 },
        ]),
        ..Default::default()
    }).unwrap();
    let (bin, calls) = write_mock_quiet(&base, false);
    run_quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
    let log = std::fs::read_to_string(&calls).unwrap();
    assert!(log.contains(&mock_block_ref(&base, "前段 批注甲")), "前段批注被标题跳过：{log}");
    assert!(log.contains(&mock_block_ref(&base, "尾段 批注乙")), "尾段批注缺失：{log}");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn note_exact_body_sentence_does_not_steal_comment() {
    let base = std::env::temp_dir().join(format!("ff-mock-note-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    let md = "正文 完全相同的短句\n";
    let id = mock_article(&backend, md);
    let start = md.find("完全相同的短句").unwrap();
    backend.patch(&id, &Patch {
        note: Some("正文 完全相同的短句".into()),
        highlights: Some(vec![fullfold_core::Highlight { id: "h".into(), start, end: start + 21, quote: "完全相同的短句".into(), color: "green".into(), note: "应挂正文".into(), created_at: 1 }]),
        ..Default::default()
    }).unwrap();
    let (bin, calls) = write_mock_quiet(&base, false);
    run_quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
    let log = std::fs::read_to_string(&calls).unwrap();
    assert!(log.contains(&mock_block_ref(&base, "正文 完全相同的短句")), "备注同句劫持了正文批注：{log}");
    assert!(!base.join("summary.md").exists(), "{log}");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn occurrence_is_exact_for_first_of_repeated_word_late_in_block() {
    let base = std::env::temp_dir().join(format!("ff-mock-occ-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    let md = "这是一段很长很长的前文，用来把第一个同词推到段落后半段，再补一些字。第一次 同词，结尾 同词。\n";
    let id = mock_article(&backend, md);
    let first = md.find("同词").unwrap();
    let hls = vec![fullfold_core::Highlight { id: "h".into(), start: first, end: first + 6, quote: "同词".into(), color: "yellow".into(), note: "第一次批注".into(), created_at: 1 }];
    backend.patch(&id, &Patch { highlights: Some(hls), ..Default::default() }).unwrap();
    let (bin, calls) = write_mock_quiet(&base, false);
    run_quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
    let log = std::fs::read_to_string(&calls).unwrap();
    assert!(log.contains("--occurrence\t1"), "段内第一次必须 occurrence=1：{log}");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn soft_break_paragraph_still_matches_quiet_block() {
    let base = std::env::temp_dir().join(format!("ff-mock-soft-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    let md = "第一行\n第二行 软换行词\n";
    let id = mock_article(&backend, md);
    let start = md.find("第二行").unwrap();
    let hls = vec![fullfold_core::Highlight { id: "h".into(), start, end: start + "第二行 软换行词".len(), quote: "第二行 软换行词".into(), color: "green".into(), note: "软换行批注".into(), created_at: 1 }];
    backend.patch(&id, &Patch { highlights: Some(hls), ..Default::default() }).unwrap();
    let (bin, calls) = write_mock_quiet(&base, false);
    run_quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
    let log = std::fs::read_to_string(&calls).unwrap();
    assert!(log.contains("软换行批注"), "软换行段落应原位挂上：{log}");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn short_body_paragraph_is_not_hijacked_by_meta_or_note() {
    let base = std::env::temp_dir().join(format!("ff-mock-short-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    let md = "三字词\n";
    let id = mock_article(&backend, md);
    let start = md.find("三字词").unwrap();
    backend.patch(&id, &Patch {
        note: Some("备注里有 三字词".into()),
        highlights: Some(vec![fullfold_core::Highlight { id: "h".into(), start, end: start + 9, quote: "三字词".into(), color: "blue".into(), note: "正文批注".into(), created_at: 1 }]),
        ..Default::default()
    }).unwrap();
    let (bin, calls) = write_mock_quiet(&base, false);
    run_quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
    let blocks: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(base.join("blocks.json")).unwrap()).unwrap();
    let body_ref = blocks["blocks"].as_array().unwrap().iter().find(|b| b["text"] == "三字词").unwrap()["ref"].as_str().unwrap().to_string();
    let log = std::fs::read_to_string(&calls).unwrap();
    assert!(log.contains(&body_ref), "应挂正文块 {body_ref}，实际：{log}");
    assert!(!base.join("summary.md").exists(), "正文短段不应降级：{log}");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn heading_and_code_highlights_fall_back_instead_of_cross_block_attach() {
    for (label, md, quote_at) in [
        ("heading", "# 章节 同词\n\n同词 正文。\n", "# 章节 同词"),
        ("code", "```\n同词\n```\n\n同词 正文。\n", "同词\n```"),
    ] {
        let base = std::env::temp_dir().join(format!("ff-mock-blocked-{}-{}", label, std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        let id = mock_article(&backend, md);
        let start = md.find(quote_at).unwrap();
        backend.patch(&id, &Patch { highlights: Some(vec![fullfold_core::Highlight { id: "h".into(), start, end: start + quote_at.len(), quote: "同词".into(), color: "pink".into(), note: "不该挂正文".into(), created_at: 1 }]), ..Default::default() }).unwrap();
        let (bin, calls) = write_mock_quiet(&base, false);
        run_quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
        assert!(!calls.exists(), "{label} 内划词不应挂到正文：{}", std::fs::read_to_string(&calls).unwrap_or_default());
        let summary = std::fs::read_to_string(base.join("summary.md")).unwrap();
        assert!(summary.contains("不该挂正文"), "{label} 应进兜底：{summary}");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[test]
fn mock_library_and_prefixed_target_conflict_is_rejected() {
    let base = std::env::temp_dir().join(format!("ff-mock-lib-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    let md = "正文 同词。\n";
    let id = mock_article(&backend, md);
    let start = md.find("同词").unwrap();
    backend.patch(&id, &Patch { highlights: Some(vec![fullfold_core::Highlight { id: "h".into(), start, end: start + 6, quote: "同词".into(), color: "yellow".into(), note: "批注".into(), created_at: 1 }]), ..Default::default() }).unwrap();
    let (bin, _calls) = write_mock_quiet(&base, false);
    // 仅测试 helper 传 --library；带库名前缀的 target 必须被 Quiet 拒绝（B1）。
    let err = run_quiet_import(&backend, &bin, std::slice::from_ref(&id), "doc/00-inbox", None, true, false, Some(&base), Some(&base), false).unwrap_err();
    assert!(err.contains("no folder") || err.contains("找不到"), "{err}");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn mock_old_quiet_keeps_highlights_and_falls_back_summary() {
    let base = std::env::temp_dir().join(format!("ff-mock-old-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    let md = "第一段有 黄色 高亮。\n\n第二段有 粉色 高亮。\n";
    let id = mock_article(&backend, md);
    let mut hls = Vec::new();
    for (n, (quote, color, note)) in [("黄色", "yellow", "旧版批注"), ("粉色", "pink", "")].iter().enumerate() {
        let start = md.find(quote).unwrap();
        hls.push(fullfold_core::Highlight { id: format!("hl{n}"), start, end: start + quote.len(), quote: (*quote).into(), color: (*color).into(), note: (*note).into(), created_at: 1 });
    }
    backend.patch(&id, &Patch { highlights: Some(hls), ..Default::default() }).unwrap();

    let (bin, calls) = write_mock_quiet(&base, true);
    run_quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
    let xml = std::fs::read_to_string(base.join("docs/inbox/高亮集成.xml")).unwrap();
    assert!(xml.contains("background-color=\"light-yellow\""), "{xml}");
    assert!(xml.contains("background-color=\"light-red\""), "{xml}");
    assert!(std::fs::read_to_string(&calls).unwrap().contains("旧版批注"));
    let summary = std::fs::read_to_string(base.join("summary.md")).unwrap();
    assert!(summary.contains("黄色"), "{summary}");
    assert!(summary.contains("旧版批注"), "{summary}");
    assert!(!summary.contains("粉色"), "纯高亮已原位落色，不应再进汇总：{summary}");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn mock_unplaceable_quote_only_falls_back_itself() {
    let base = std::env::temp_dir().join(format!("ff-mock-cross-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    let md = "第一段有 黄色 高亮。\n\n跨段落 引文 在这里。\n";
    let id = mock_article(&backend, md);
    let cross_start = md.find("高亮").unwrap();
    let cross_end = md.find("引文").unwrap() + "引文".len();
    let mut hls = Vec::new();
    let yellow = md.find("黄色").unwrap();
    hls.push(fullfold_core::Highlight { id: "hl0".into(), start: yellow, end: yellow + "黄色".len(), quote: "黄色".into(), color: "yellow".into(), note: "能挂上".into(), created_at: 1 });
    hls.push(fullfold_core::Highlight { id: "hl1".into(), start: cross_start, end: cross_end, quote: "高亮。\n\n跨段落 引文".into(), color: "blue".into(), note: "挂不上".into(), created_at: 2 });
    backend.patch(&id, &Patch { highlights: Some(hls), ..Default::default() }).unwrap();
    let (bin, calls) = write_mock_quiet(&base, false);
    run_quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base), None, false).unwrap();
    let log = std::fs::read_to_string(&calls).unwrap();
    assert!(log.contains("能挂上"), "{log}");
    assert!(!log.contains("挂不上"), "定位不到的词不应硬挂：{log}");
    let summary = std::fs::read_to_string(base.join("summary.md")).unwrap();
    assert!(summary.contains("跨段落 引文"), "{summary}");
    assert!(summary.contains("挂不上"), "{summary}");
    assert!(!summary.contains("能挂上"), "已挂上的不应重复进汇总：{summary}");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}


#[test]
fn failed_xml_import_rolls_back_staged_assets() {
    let base = std::env::temp_dir().join(format!("ff-rollback-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    let md = "正文 ![图](files/inline/pic.png)\n";
    let id = mock_article(&backend, md);
    let item_dir = {
        let mut p = backend.original_path(&id).unwrap();
        while let Some(parent) = p.parent() {
            if parent.join("item.json").is_file() { break; }
            p = parent.to_path_buf();
        }
        p.parent().unwrap().to_path_buf()
    };
    std::fs::create_dir_all(item_dir.join("files/inline")).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255])))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(item_dir.join("files/inline/pic.png"), png.into_inner()).unwrap();
    let (bin, _calls) = write_mock_quiet(&base, false);
    let err = run_quiet_import(&backend, &bin, std::slice::from_ref(&id), "fail", None, true, false, Some(&base), None, false).unwrap_err();
    assert!(err.contains("import failed"), "{err}");
    let assets = base.join(".assets");
    let leftovers: Vec<_> = std::fs::read_dir(&assets).map(|entries| entries.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("ff-")).collect()).unwrap_or_default();
    assert!(leftovers.is_empty(), "导入失败后资产必须回滚：{leftovers:?}");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

/// 手动跑的真实 quiet 0.2.3 隔离库 E2E：不传 `--library`，target 带库名前缀。
/// 设置隔离 APPDATA 后用 wrapper 注册库，绝不触碰用户正式库。
#[test]
#[ignore = "需要本机 quiet 且会创建隔离 APPDATA，按需手动运行"]
fn real_quiet_prefixed_target_with_isolated_folders() {
    use fullfold_core::{
        CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold, Highlight,
    };
    let Some(quiet) = quiet_cli::find_quiet_bin() else {
        return;
    };
    let base = std::env::temp_dir().join("ffqa-e2e");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("appdata")).unwrap();
    std::fs::create_dir_all(base.join("local")).unwrap();
    std::fs::create_dir_all(base.join("lib/.quiet")).unwrap();
    let wrapper = base.join("quiet-isolated.cmd");
    std::fs::write(
        &wrapper,
        format!(
            "@echo off\r\nset \"QUIET_MD_HOME={}\"\r\n\"{}\" %*\r\n",
            base.join("lib").display(),
            quiet.display()
        ),
    )
    .unwrap();
    let mk = Command::new(&wrapper)
        .args(["mkdir", "00-inbox", "--in", "lib"])
        .status()
        .unwrap();
    assert!(mk.success(), "隔离库子目录创建失败");
    let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    let md = "# 真实标题\n\n开头 **粗体跨** 与 \"引号\" &copy; 实体。\n\n![图](files/inline/pic.png)\n";
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/real".into(),
            title: "真实标题".into(),
            author: Some("作者乙".into()),
            published_at: Some("2026-12-02".into()),
            ..Default::default()
        },
        article: Some(CaptureArticle { markdown: md.into(), html: String::new(), ..Default::default() }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    let item_dir = {
        let mut p = backend.original_path(&id).unwrap();
        while let Some(parent) = p.parent() {
            if parent.join("item.json").is_file() { break; }
            p = parent.to_path_buf();
        }
        p.parent().unwrap().to_path_buf()
    };
    std::fs::create_dir_all(item_dir.join("files/inline")).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255])))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(item_dir.join("files/inline/pic.png"), png.into_inner()).unwrap();
    let start = md.find("开头").unwrap();
    let entity = md.find("实体").unwrap();
    let mut hls = vec![
        Highlight { id: "hl1".into(), start, end: entity, quote: "开头 粗体跨 与 \"引号\" ©".into(), color: "yellow".into(), note: "真实批注 [[不存在]]".into(), created_at: 1 },
    ];
    hls.push(Highlight { id: "hl2".into(), start: entity, end: entity + "实体".len(), quote: "实体".into(), color: "pink".into(), note: String::new(), created_at: 2 });
    backend.patch(&id, &fullfold_core::Patch { note: Some("真实备注".into()), tags: Some(vec!["标签".into()]), highlights: Some(hls), ..Default::default() }).unwrap();
    let evidence = std::env::temp_dir()
        .join("fullfold-evidence")
        .join("quiet-annotations");
    let evidence = evidence.as_path();
    std::fs::create_dir_all(evidence).unwrap();
    let export = backend.export_quiet_docxml(&id, true).unwrap();
    std::fs::write(evidence.join("rich-real-fullfold.xml"), &export.xml).unwrap();

    let msg = run_quiet_import(&backend, &wrapper, std::slice::from_ref(&id), "lib/00-inbox", None, true, false, Some(&base.join("lib")), None, false).unwrap();
    assert!(msg.contains("已导出"), "{msg}");
    let doc = base.join("lib/00-inbox/真实标题.xml");
    assert!(doc.is_file(), "真实导入应生成文档：{}", doc.display());
    let xml = std::fs::read_to_string(&doc).unwrap();
    assert!(!xml.contains("<h1>真实标题</h1>"), "标题重复：{xml}");
    assert!(xml.contains("作者：作者乙"), "{xml}");
    assert!(xml.contains("备注"), "{xml}");
    assert!(xml.contains("background-color=\"light-yellow\""), "{xml}");
    assert!(xml.contains("background-color=\"light-red\""), "{xml}");
    assert!(xml.contains("&quot;引号&quot;") || xml.contains("\"引号\""), "{xml}");
    assert!(xml.contains("©"), "{xml}");
    assert!(xml.contains(".assets/"), "图片资产应落盘：{xml}");
    let summary = std::fs::read_to_string(base.join("summary.md")).unwrap_or_default();
    let _ = summary;
    let blocks = quiet_cli::list_blocks(&wrapper, "lib/00-inbox/真实标题.xml", None).unwrap();
    assert!(blocks.iter().any(|b| b.text.contains("未能原位标注")), "旧版应写兜底汇总：{blocks:?}");
    std::fs::copy(&doc, evidence.join("rich-real-imported.xml")).unwrap();
    std::fs::write(
        evidence.join("rich-real-blocks.txt"),
        blocks.iter().map(|b| format!("{}\t{}", b.reference, b.text)).collect::<Vec<_>>().join("\n"),
    ).unwrap();
    let assets: Vec<String> = std::fs::read_dir(base.join("lib/.assets")).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
    std::fs::write(evidence.join("rich-real-assets.txt"), assets.join("\n")).unwrap();
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

/// 隔离 mock quiet：建库 → 剪藏 → 导出（自动关联）→ 返回 (base, bin, backend, id)。
fn mock_linked_article(tag: &str, old: bool) -> (std::path::PathBuf, std::path::PathBuf, SharedBackend, ItemId) {
    let base = std::env::temp_dir().join(format!("ff-quiet-sync-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    let id = mock_article(&backend, "第一段有 黄色 高亮。\n\n第二段 蓝色。\n");
    let (bin, _calls) = write_mock_quiet(&base, old);
    let msg = run_quiet_import(
        &backend,
        &bin,
        std::slice::from_ref(&id),
        "inbox",
        None,
        false,
        false,
        Some(&base),
        None,
        false,
    )
    .unwrap();
    assert!(msg.contains("已导出"), "{msg}");
    let doc = backend.item(&id).unwrap().quiet_doc.expect("导出后应自动建立关联");
    assert_eq!(doc.last_rev, "rev-a", "关联指针应取真实提交 rev");
    assert!(doc.path.ends_with(".xml"), "{}", doc.path);
    (base, bin, backend, id)
}

/// 在条目上挂一条真实存在的高亮（推送队列按高亮 ID 记账，必须有对应高亮）。
fn add_note_highlight(backend: &SharedBackend, id: &ItemId, hl_id: &str, note: &str) {
    let md = "第一段有 黄色 高亮。\n\n第二段 蓝色。\n";
    let start = md.find("黄色").unwrap();
    let mut list = backend.item(id).unwrap().highlights;
    list.push(Highlight {
        id: hl_id.into(),
        start,
        end: start + "黄色".len(),
        quote: "黄色".into(),
        color: "yellow".into(),
        note: note.into(),
        created_at: 1,
    });
    backend
        .patch(
            id,
            &fullfold_core::Patch {
                highlights: Some(list),
                ..Default::default()
            },
        )
        .unwrap();
}

#[test]
fn quiet_export_auto_links_article_once() {
    let (base, bin, backend, id) = mock_linked_article("link", false);
    // 已关联文章再次导出：跳过，不新建文档。
    let msg = run_quiet_import(
        &backend,
        &bin,
        std::slice::from_ref(&id),
        "inbox",
        None,
        false,
        false,
        Some(&base),
        None,
        false,
    )
    .unwrap();
    assert!(msg.contains("已在 Quiet 中"), "{msg}");
    let docs = std::fs::read_dir(base.join("docs/inbox")).unwrap().count();
    assert_eq!(docs, 1, "不应重复创建 Quiet 文档");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn quiet_relink_creates_new_doc_and_rebinds_lost_pointer() {
    let (base, bin, backend, id) = mock_linked_article("relink", false);
    let old_path = backend.item(&id).unwrap().quiet_doc.unwrap().path;
    // 失联后的「重新关联」：跳过逻辑必须让路，新建文档并覆盖旧指针。
    let msg = run_quiet_import(
        &backend,
        &bin,
        std::slice::from_ref(&id),
        "inbox",
        Some("重关联标题"),
        false,
        false,
        Some(&base),
        None,
        true,
    )
    .unwrap();
    assert!(msg.contains("已导出"), "{msg}");
    let doc = backend.item(&id).unwrap().quiet_doc.expect("重关联后仍应保持关联");
    assert!(doc.path.ends_with("重关联标题.xml"), "{}", doc.path);
    assert_ne!(doc.path, old_path, "指针应指向新文档");
    let docs = std::fs::read_dir(base.join("docs/inbox")).unwrap().count();
    assert_eq!(docs, 2, "重关联应新建文档");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn quiet_push_anchors_quote_and_falls_back_to_summary() {
    let (base, bin, backend, id) = mock_linked_article("push", false);
    add_note_highlight(&backend, &id, "hl_new_1", "第一条新批注");
    // 第二条高亮的引文在正文里不存在：用于验证兜底汇总。
    {
        let mut list = backend.item(&id).unwrap().highlights;
        list.push(Highlight {
            id: "hl_new_2".into(),
            start: 0,
            end: "不存在的词".len(),
            quote: "不存在的词".into(),
            color: "blue".into(),
            note: "第二条批注".into(),
            created_at: 2,
        });
        backend
            .patch(
                &id,
                &fullfold_core::Patch {
                    highlights: Some(list),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    // 1) 正文里有这个词：原位挂批注，rev 指针推进到 Quiet 的新 rev。
    let first = QuietPendingComment {
        highlight_id: "hl_new_1".into(),
        quote: "黄色".into(),
        note: "第一条新批注".into(),
        created_at: 1,
        op: fullfold_core::QuietNoteOp::Add,
        comment_id: String::new(),
    };
    let (item, pushed, pending, error) = quiet_push_notes_with_bin(&backend, &bin, &id, vec![first]);
    assert!(error.is_none(), "{error:?}");
    assert_eq!((pushed, pending), (1, 0));
    assert!(item.is_some(), "推送成功后应回传刷新条目");
    let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
    assert!(doc.synced_note_ids.contains(&"hl_new_1".to_string()));
    assert!(doc.pending.is_empty());
    assert_eq!(doc.last_rev, "rev-comment");
    let calls = std::fs::read_to_string(base.join("calls.log")).unwrap_or_default();
    assert!(calls.contains("comment"), "应调用 Quiet comment：{calls}");
    assert!(calls.contains("--quote\t黄色"), "应带 quote 锚定：{calls}");
    assert!(calls.contains("--occurrence\t1"), "{calls}");
    // 真 CLI 只在 --json 下输出 changes[].rev；缺它会静默丢掉 rev 推进。
    assert!(calls.contains("--json"), "comment 必须带 --json：{calls}");

    // 2) 锚不上：兜底写文末「批注汇总」，仍算推成功、绝不留待推队列。
    let second = QuietPendingComment {
        highlight_id: "hl_new_2".into(),
        quote: "不存在的词".into(),
        note: "第二条批注".into(),
        created_at: 2,
        op: fullfold_core::QuietNoteOp::Add,
        comment_id: String::new(),
    };
    let (_, pushed, pending, error) = quiet_push_notes_with_bin(&backend, &bin, &id, vec![second]);
    assert!(error.is_none(), "{error:?}");
    assert_eq!((pushed, pending), (1, 0));
    let summary = std::fs::read_to_string(base.join("summary.md")).unwrap();
    assert!(summary.contains("批注汇总"), "{summary}");
    assert!(summary.contains("不存在的词") && summary.contains("第二条批注"), "{summary}");
    let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
    assert!(doc.synced_note_ids.contains(&"hl_new_2".to_string()));
    assert!(doc.pending.is_empty());
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn quiet_push_keeps_queue_when_cli_fails() {
    let (base, _bin, backend, id) = mock_linked_article("push-fail", false);
    let comment = QuietPendingComment {
        highlight_id: "hl_keep".into(),
        quote: "黄色".into(),
        note: "绝不能丢".into(),
        created_at: 1,
        op: fullfold_core::QuietNoteOp::Add,
        comment_id: String::new(),
    };
    // 可执行文件不存在：list_blocks 失败，批注必须留在待推队列等下次启动重试。
    let missing_bin = base.join("no-such-quiet");
    let (_, pushed, pending, error) =
        quiet_push_notes_with_bin(&backend, &missing_bin, &id, vec![comment]);
    assert!(error.is_some(), "CLI 不可用应报错");
    assert_eq!(pushed, 0);
    assert_eq!(pending, 1);
    let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
    assert_eq!(doc.pending.len(), 1, "失败批注必须留在待推队列");
    assert_eq!(doc.pending[0].highlight_id, "hl_keep");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn quiet_old_cli_falls_back_to_summary_without_losing_notes() {
    let (base, bin, backend, id) = mock_linked_article("old", true);
    add_note_highlight(&backend, &id, "hl_old", "旧版也要落上");
    let comment = QuietPendingComment {
        highlight_id: "hl_old".into(),
        quote: "黄色".into(),
        note: "旧版也要落上".into(),
        created_at: 1,
        op: fullfold_core::QuietNoteOp::Add,
        comment_id: String::new(),
    };
    let (_, pushed, pending, error) = quiet_push_notes_with_bin(&backend, &bin, &id, vec![comment]);
    assert!(error.is_none(), "{error:?}");
    assert_eq!((pushed, pending), (1, 0));
    let summary = std::fs::read_to_string(base.join("summary.md")).unwrap();
    assert!(summary.contains("旧版也要落上"), "{summary}");
    let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
    assert!(doc.synced_note_ids.contains(&"hl_old".to_string()));
    assert!(doc.pending.is_empty());
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn export_fallback_failure_queues_notes_instead_of_losing() {
    let base = std::env::temp_dir().join(format!("ff-quiet-sync-expfail-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    let id = mock_article(&backend, "第一段有 黄色 高亮。\n\n第二段 蓝色。\n");
    add_note_highlight(&backend, &id, "hl_lost", "导出兜底失败也不能丢");
    let (bin, _calls) = write_mock_quiet(&base, true);
    std::fs::write(base.join("insert_fail"), "1").unwrap();
    let err = run_quiet_import(
        &backend,
        &bin,
        std::slice::from_ref(&id),
        "inbox",
        None,
        true,
        false,
        Some(&base),
        None,
        false,
    )
    .unwrap_err();
    assert!(err.contains("批注兜底写入失败"), "{err}");
    let doc = backend.item(&id).unwrap().quiet_doc.expect("导入成功应已关联");
    assert!(
        doc.pending.iter().any(|p| p.highlight_id == "hl_lost"),
        "兜底失败的高亮批注必须进待推队列：{:?}",
        doc.pending
    );
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

fn scan_with(backend: &SharedBackend, bin: &std::path::Path) -> Vec<Msg> {
    quiet_sync_scan_collect_for_test(backend, bin)
}

#[test]
fn quiet_scan_saves_changed_doc_and_retries_pending_notes() {
    let (base, bin, backend, id) = mock_linked_article("scan", false);
    // 模拟用户在 Quiet 改正文 + 留一条批注。
    std::fs::write(base.join("rev.txt"), "rev-b").unwrap();
    std::fs::write(base.join("read.md"), "# 新正文\n\n正文已被用户改过。\n").unwrap();
    std::fs::write(
        base.join("comments.json"),
        r#"{"comments":[{"id":"c1","status":"open","quote":"新正文","author":"Alice","at":"2026-12-12T10:00:00Z","replies":[{"author":"Alice","at":"2026-12-12T10:00:00Z","text":"这里的批注内容"}]}]}"#,
    )
    .unwrap();
    // 待推队列里留一条：启动扫描应顺带重试并推掉。
    backend
        .quiet_note_result(
            &id,
            fullfold_core::QuietNoteReport {
                pending: vec![QuietPendingComment {
                highlight_id: "hl_pending".into(),
                quote: "黄色".into(),
                note: "下次启动重推".into(),
                created_at: 3,
                op: fullfold_core::QuietNoteOp::Add,
                comment_id: String::new(),
            }],
            ..Default::default()
            },
        )
        .unwrap();

    let msgs = scan_with(&backend, &bin);
    let mut saw_item = false;
    let mut done = false;
    for msg in msgs {
        match msg {
            Msg::QuietSyncItem {
                id: got,
                lost,
                version,
                pushed,
                pending,
                item,
                ..
            } => {
                assert_eq!(got, id);
                assert!(!lost, "文档存在时不能标记失联");
                let version = version.expect("rev 变化应保存版本");
                assert_eq!(version.rev, "rev-b");
                assert_eq!(pushed, 1, "待推批注应在扫描时补推");
                assert_eq!(pending, 0);
                let snapshot = backend.quiet_version_read(&id, &version.file).unwrap();
                assert!(snapshot.contains("正文已被用户改过"), "{snapshot}");
                assert!(snapshot.contains("这里的批注内容"), "批注清单要进快照：{snapshot}");
                let item = item.expect("有变化应回传刷新条目");
                // 方案 A：检测到远端新版本只存档并标记待应用，绝不自作主张覆盖正文；
                // 补推批注又推进了 Quiet rev，待应用标记跟到最新 rev，正文基线不动。
                let doc = item.quiet_doc.unwrap();
                assert_eq!(doc.last_rev, "rev-a", "扫描不能推进正文基线");
                assert_eq!(doc.pending_remote_rev, "rev-comment", "应标记最新待应用 rev");
                saw_item = true;
            }
            Msg::QuietScanDone { error } => {
                assert!(error.is_none(), "{error:?}");
                done = true;
            }
            _ => {}
        }
    }
    assert!(saw_item && done, "扫描应报告单项结果与完成");

    // 用户点「更新到本文」：把 Quiet 最新正文写回 content.md，旧正文先备份。
    let applied = fullfold_app::bg::quiet_sync::quiet_apply_remote_with_bin(&backend, &bin, &id)
        .expect("更新到本文应成功");
    assert!(applied.backup.file.ends_with(".md"));
    let doc = applied.item.quiet_doc.clone().expect("仍保持关联");
    assert_eq!(doc.last_rev, "rev-comment");
    assert!(doc.pending_remote_rev.is_empty(), "应用后应清掉待应用标记");
    let markdown_path = {
        let mut p = backend.original_path(&id).unwrap();
        while let Some(parent) = p.parent() {
            if parent.join("item.json").is_file() {
                p = parent.to_path_buf();
                break;
            }
            p = parent.to_path_buf();
        }
        p.join("files/content.md")
    };
    let body = std::fs::read_to_string(&markdown_path).unwrap();
    assert!(body.contains("正文已被用户改过"), "content.md 应写回 Quiet 正文：{body}");
    let backup = backend.quiet_version_read(&id, &applied.backup.file).unwrap();
    assert!(backup.contains("第一段有 黄色 高亮"), "旧正文应备份：{backup}");
    assert_eq!(backend.quiet_versions(&id).unwrap().len(), 2);

    // 自己推送批注推进的 rev 已回写指针：再次启动不得重复存档（防自触发循环）。
    let msgs = scan_with(&backend, &bin);
    let repeat_versions: Vec<bool> = msgs
        .iter()
        .filter_map(|msg| match msg {
            Msg::QuietSyncItem { version, .. } => Some(version.is_some()),
            _ => None,
        })
        .collect();
    assert!(
        repeat_versions.iter().all(|saved| !saved),
        "无外部修改时不应重复快照：{repeat_versions:?}"
    );
    assert_eq!(backend.quiet_versions(&id).unwrap().len(), 2);

    // 文档被删：同一扫描标记失联，不崩、不建新版本。
    std::fs::write(base.join("missing"), "1").unwrap();
    let msgs = scan_with(&backend, &bin);
    let lost = msgs.iter().find_map(|msg| match msg {
        Msg::QuietSyncItem { lost, .. } => Some(*lost),
        _ => None,
    });
    assert_eq!(lost, Some(true));
    assert_eq!(backend.quiet_versions(&id).unwrap().len(), 2, "失联后不再新建版本");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn export_with_comments_writes_final_rev_so_next_scan_sees_no_change() {
    // 回归：批注会推进 Quiet 文档 rev。导出时若只记导入瞬间的 rev，
    // 下次启动扫描会把这次导出误判成「Quiet 有修改」，产生一条假快照。
    let base = std::env::temp_dir().join(format!("ff-mock-lastrev-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    let md = "正文里 黄色 高亮。\n";
    let id = mock_article(&backend, md);
    let start = md.find("黄色").unwrap();
    backend
        .patch(
            &id,
            &Patch {
                highlights: Some(vec![Highlight {
                    id: "hl1".into(),
                    start,
                    end: start + "黄色".len(),
                    quote: "黄色".into(),
                    color: "yellow".into(),
                    note: "一条批注".into(),
                    created_at: 1,
                }]),
                ..Default::default()
            },
        )
        .unwrap();
    let (bin, calls) = write_mock_quiet(&base, false);
    run_quiet_import(
        &backend,
        &bin,
        std::slice::from_ref(&id),
        "inbox",
        None,
        true,
        false,
        Some(&base),
        None,
        false,
    )
    .unwrap();
    assert!(
        std::fs::read_to_string(&calls).unwrap().contains("一条批注"),
        "批注必须真实推进 rev"
    );
    let doc = backend.item(&id).unwrap().quiet_doc.expect("已建立关联");
    assert_eq!(
        doc.last_rev, "rev-comment",
        "导出带批注后 last_rev 必须回写成最终 rev（旧代码停在 rev-a）"
    );
    // 再跑一轮启动扫描：rev 已对齐，不得再生成快照。
    let msgs = quiet_sync_scan_collect_for_test(&backend, &bin);
    let versions = msgs
        .iter()
        .filter(|msg| matches!(msg, Msg::QuietSyncItem { version: Some(_), .. }))
        .count();
    assert_eq!(versions, 0, "没改过的文档不得产生假快照");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn quiet_push_edits_and_deletes_pushed_comments() {
    use fullfold_core::QuietNoteOp;
    let (base, bin, backend, id) = mock_linked_article("edit-del", false);
    add_note_highlight(&backend, &id, "hl_edit", "第一条批注");
    let add = QuietPendingComment {
        highlight_id: "hl_edit".into(),
        quote: "黄色".into(),
        note: "第一条批注".into(),
        created_at: 1,
        op: QuietNoteOp::Add,
        comment_id: String::new(),
    };
    let (_, pushed, pending, error) = quiet_push_notes_with_bin(&backend, &bin, &id, vec![add]);
    assert!(error.is_none(), "{error:?}");
    assert_eq!((pushed, pending), (1, 0));
    let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
    let link = doc.comment_ids.get("hl_edit").expect("推送成功应记录批注线程");
    assert_eq!(link.comment_id, "c1");
    assert_eq!(link.reply_id, "r1");

    // 修改已有批注文字：quiet comment edit DOC ID --reply RID TEXT。
    let mut list = backend.item(&id).unwrap().highlights;
    list[0].note = "改后的批注".into();
    backend
        .patch(
            &id,
            &fullfold_core::Patch {
                highlights: Some(list),
                ..Default::default()
            },
        )
        .unwrap();
    let update = QuietPendingComment {
        highlight_id: "hl_edit".into(),
        quote: "黄色".into(),
        note: "改后的批注".into(),
        created_at: 1,
        op: QuietNoteOp::Update,
        comment_id: "c1".into(),
    };
    let (_, pushed, pending, error) = quiet_push_notes_with_bin(&backend, &bin, &id, vec![update]);
    assert!(error.is_none(), "{error:?}");
    assert_eq!((pushed, pending), (1, 0));
    let calls = std::fs::read_to_string(base.join("calls.log")).unwrap_or_default();
    assert!(
        calls.contains("comment\tedit\t") && calls.contains("--reply\tr1"),
        "修改批注必须走 comment edit 并带 reply：{calls}"
    );
    assert!(calls.contains("改后的批注"), "{calls}");
    let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
    assert_eq!(doc.comment_ids["hl_edit"].note, "改后的批注");
    assert_eq!(doc.last_rev, "rev-edit", "修改成功应推进 rev");

    // 删除批注：quiet comment delete DOC ID。
    backend
        .patch(
            &id,
            &fullfold_core::Patch {
                highlights: Some(Vec::new()),
                ..Default::default()
            },
        )
        .unwrap();
    let delete = QuietPendingComment {
        highlight_id: "hl_edit".into(),
        quote: "黄色".into(),
        note: String::new(),
        created_at: 1,
        op: QuietNoteOp::Delete,
        comment_id: "c1".into(),
    };
    let (_, pushed, pending, error) = quiet_push_notes_with_bin(&backend, &bin, &id, vec![delete]);
    assert!(error.is_none(), "{error:?}");
    assert_eq!((pushed, pending), (1, 0));
    let calls = std::fs::read_to_string(base.join("calls.log")).unwrap_or_default();
    assert!(calls.contains("comment\tdelete\t"), "{calls}");
    let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
    assert!(doc.comment_ids.is_empty(), "删除后应忘掉线程映射");
    assert!(doc.synced_note_ids.is_empty(), "删除后应忘掉已同步记账");
    assert_eq!(doc.last_rev, "rev-delete");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn export_without_highlights_never_pushes_old_notes() {
    use fullfold_core::QuietNoteOp;
    let base = std::env::temp_dir().join(format!("ff-quiet-sync-excl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
    let md = "第一段有 黄色 高亮。\n\n第二段 蓝色。\n";
    let id = mock_article(&backend, md);
    add_note_highlight(&backend, &id, "hl_hist", "历史旧批注");
    let (bin, calls) = write_mock_quiet(&base, false);
    let msg = run_quiet_import(
        &backend,
        &bin,
        std::slice::from_ref(&id),
        "inbox",
        None,
        false, // 不勾选「附带高亮」：历史批注绝不能悄悄推走
        false,
        Some(&base),
        None,
        false,
    )
    .unwrap();
    assert!(msg.contains("已导出"), "{msg}");
    let doc = backend.item(&id).unwrap().quiet_doc.expect("导出应建立关联");
    assert!(doc.excluded_note_ids.contains(&"hl_hist".to_string()));
    assert!(!doc.synced_note_ids.contains(&"hl_hist".to_string()));
    // 之后任意补丁触发的推送（哪怕队列里带了旧批注）都必须被排除。
    let op = QuietPendingComment {
        highlight_id: "hl_hist".into(),
        quote: "黄色".into(),
        note: "历史旧批注".into(),
        created_at: 1,
        op: QuietNoteOp::Add,
        comment_id: String::new(),
    };
    let (_, pushed, pending, error) = quiet_push_notes_with_bin(&backend, &bin, &id, vec![op]);
    assert!(error.is_none(), "{error:?}");
    assert_eq!((pushed, pending), (0, 0));
    let log = std::fs::read_to_string(&calls).unwrap_or_default();
    assert!(!log.contains("comment\t"), "历史批注不得补推：{log}");
    let doc = backend.item(&id).unwrap().quiet_doc.unwrap();
    assert!(doc.pending.is_empty());
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn quiet_scan_surfaces_read_errors_instead_of_silence() {
    let (base, bin, backend, id) = mock_linked_article("readfail", false);
    std::fs::write(base.join("read_fail"), "1").unwrap();
    std::fs::write(base.join("rev.txt"), "rev-b").unwrap();
    let msgs = scan_with(&backend, &bin);
    let (error, version) = msgs
        .iter()
        .find_map(|msg| match msg {
            Msg::QuietSyncItem { error, version, .. } => {
                Some((error.clone(), version.is_some()))
            }
            _ => None,
        })
        .expect("应有单项扫描结果");
    let error = error.expect("读取失败必须把原因回传给界面");
    assert!(error.contains("读取 Quiet 正文失败"), "{error}");
    assert!(!version, "读取失败时不得生成半套版本");
    drop(backend);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn quiet_cli_args_keep_library_and_in_library_path() {
    use fullfold_app::bg::quiet_sync::quiet_doc_cli_args_for_test;
    use fullfold_core::QuietDoc;
    let mut doc = QuietDoc {
        library: "doc".into(),
        library_path: "/tmp/fullfold-doc".into(),
        path: "doc/inbox/测试.xml".into(),
        ..Default::default()
    };
    let (library, path) = quiet_doc_cli_args_for_test(&doc);
    assert_eq!(library.as_deref(), Some(std::path::Path::new("/tmp/fullfold-doc")));
    assert_eq!(path, "inbox/测试.xml", "带 --library 时必须换算成库内相对路径");

    // 同名库：只要知道库根，就绝不丢 --library（丢了会 ambiguous）。
    doc.library_path = "/tmp/other/doc".into();
    let (library, path) = quiet_doc_cli_args_for_test(&doc);
    assert!(library.is_some(), "同名库也必须带 --library");
    assert_eq!(path, "inbox/测试.xml");

    // 隔离库：path 本身已是库内相对路径，原样传。
    doc.library = "lib".into();
    doc.library_path = "/tmp/lib".into();
    doc.path = "inbox/另一篇.xml".into();
    let (library, path) = quiet_doc_cli_args_for_test(&doc);
    assert!(library.is_some());
    assert_eq!(path, "inbox/另一篇.xml");

    // 不知道库根时才退回全局寻址。
    doc.library_path = String::new();
    doc.path = "doc/inbox/测试.xml".into();
    let (library, path) = quiet_doc_cli_args_for_test(&doc);
    assert!(library.is_none());
    assert_eq!(path, "doc/inbox/测试.xml");
}
