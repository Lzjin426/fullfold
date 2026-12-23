//! 统一导出弹窗的 Obsidian 后台消息处理。

use crate::*;

impl AppView {
    pub(crate) fn handle_obsidian_activity_message(
        &mut self,
        msg: Msg,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match msg {
            Msg::ObsidianExportProgress { done, total, title } => {
                if let Some(q) = &mut self.quiet_integration.quiet_dialog {
                    q.export_done = done;
                    q.export_total = total;
                    q.export_current = title;
                }
                cx.notify();
            }
            Msg::ObsidianExportDone(result) => {
                let ok = result.is_ok();
                self.handle_obsidian_export_done(result);
                if ok {
                    cloud_note_local_change!(self, cx);
                    if let Some(id) = self.clip_reader.as_ref().map(|clip| clip.id.clone()) {
                        self.bg.send(Job::Item {
                            id,
                            want_exif: false,
                        });
                    }
                }
                cx.notify();
            }
            Msg::ObsidianFolders {
                vault_root,
                result,
            } => {
                self.handle_obsidian_folders(vault_root, result);
                cx.notify();
            }
            Msg::ObsidianFolderCreated {
                vault_root,
                result,
            } => {
                self.handle_obsidian_folder_created(vault_root, result, window, cx);
                cx.notify();
            }
            _ => unreachable!("message dispatched to wrong handler"),
        }
    }
}
