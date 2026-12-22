//! 后台文件夹与标签样式写入：图标与颜色。

use super::*;

impl Worker {
    pub(super) fn set_folder_color(&mut self, id: FolderId, color: Option<String>) {
        let result = match &self.backend {
            Some(b) => b
                .set_folder_color(&id, color.as_deref())
                .map(|_| ())
                .map_err(err),
            None => Err(crate::i18n::t("尚未打开储存库").into()),
        };
        let _ = self.tx.send(Msg::OpDone {
            what: "set_folder_color",
            result,
        });
    }

    pub(super) fn set_folder_style(&mut self, id: FolderId, icon: Option<IconSpec>, color: Option<String>) {
        let result = match &self.backend {
            Some(b) => b.set_folder_style(&id, icon.as_ref(), color.as_deref()).map(|_| ()).map_err(err),
            None => Err(crate::i18n::t("尚未打开储存库").into()),
        };
        let _ = self.tx.send(Msg::OpDone { what: "set_folder_style", result });
    }

    pub(super) fn set_tag_style(
        &mut self,
        name: String,
        scope: ScopeFilter,
        icon: Option<IconSpec>,
        color: Option<String>,
    ) {
        let result = match &self.backend {
            Some(b) => b.set_tag_style(&name, scope, icon.as_ref(), color.as_deref()).map_err(err),
            None => Err(crate::i18n::t("尚未打开储存库").into()),
        };
        let _ = self.tx.send(Msg::OpDone { what: "set_tag_style", result });
    }
}
