//! Quiet 导出（无 CLI 兜底）后台任务实现，从 desktop_ops 拆出以守住单文件体量红线。

#![cfg(not(target_family = "wasm"))]

use super::*;

pub(super) fn run(tx: &MsgSink, backend: Option<&SharedBackend>, id: ItemId, dest: PathBuf, target_lang: Option<&str>) {
    let result = match backend {
        Some(b) => match target_lang.map_or_else(|| b.export_quiet(&id), |lang| b.export_quiet_bilingual(&id, lang)) {
            Ok(quiet) if quiet.quarantine.is_some() => Err(format!(
                "{}。{}",
                crate::i18n::t(fullfold_core::QUARANTINE_NOTICE_TITLE),
                crate::i18n::t(fullfold_core::QUARANTINE_NOTICE_BODY)
            )),
            Ok(quiet) => (|| -> std::result::Result<PathBuf, String> {
                let dst = unique_dest(
                    dest.parent().unwrap_or(std::path::Path::new(".")),
                    &dest
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| "article.xml".into()),
                );
                let Some(parent) = dst.parent() else {
                    return Err(crate::i18n::t("导出路径没有父目录").to_string());
                };
                if let Err(e) = std::fs::create_dir_all(parent) {
                    return Err(crate::i18n::tf(
                        "创建导出目录失败：{e}",
                        &[("e", format!("{}", e))],
                    ));
                }
                let (xml, created) = match stage_xml_assets(
                    &quiet.xml,
                    &quiet.assets,
                    &quiet.asset_names,
                    &id,
                    Some(parent),
                ) {
                    Ok(staged) => staged,
                    Err(e) => return Err(e),
                };
                if let Err(e) = std::fs::write(&dst, xml.as_bytes()) {
                    for path in created {
                        let _ = std::fs::remove_file(path);
                    }
                    return Err(crate::i18n::tf(
                        "写入 XML 失败：{e}",
                        &[("e", format!("{}", e))],
                    ));
                }
                Ok(dst)
            })(),
            Err(e) => Err(err(e)),
        },
        None => Err(crate::i18n::t("尚未打开图库").into()),
    };
    let _ = tx.send(Msg::QuietDone(result));
}
