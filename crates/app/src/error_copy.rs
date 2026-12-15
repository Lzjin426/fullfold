//! 面向用户的错误文案翻译层：把底层错误翻译成「发生了什么 + 可以怎么做」。
//!
//! 只处理常见、可确定的底层措辞；未知错误原样返回，绝不臆造原因。

/// 把一条底层错误翻译成安静、可行动的中文文案。
pub(crate) fn humanize(raw: &str) -> String {
    let text = raw.trim();
    if text.is_empty() {
        return crate::i18n::t("操作没有完成，请稍后再试").to_string();
    }
    let lower = text.to_ascii_lowercase();
    if lower.contains("permission denied")
        || lower.contains("os error 13")
        || lower.contains("access is denied")
        || text.contains(crate::i18n::t("拒绝访问"))
        || text.contains(crate::i18n::t("权限不足"))
    {
        return crate::i18n::t("没有权限访问这个文件或文件夹：请检查系统权限后重试，或在文件管理器里手动打开")
            .to_string();
    }
    if text.contains(crate::i18n::t("索引锁被污染")) || lower.contains("database is locked") {
        return crate::i18n::t("资料索引暂时忙不过来：稍等几秒再试；若一直这样，重新打开软件即可重建索引")
            .to_string();
    }
    if text.contains("no such file") || lower.contains("not found") || text.contains(crate::i18n::t("找不到")) {
        return crate::i18n::t("文件可能已被移动或删除：重新扫描储存库可以同步最新状态").to_string();
    }
    if lower.contains("connection") || lower.contains("network") || text.contains(crate::i18n::t("网络")) {
        return crate::i18n::t("网络连接不稳定：检查网络后重试").to_string();
    }
    // 展示层黑话替换：派生文件即预览用副本，不改变用户文件。
    text.replace(crate::i18n::t("派生 PNG"), crate::i18n::t("预览图"))
        .replace(crate::i18n::t("未本地化"), crate::i18n::t("未保存到本地"))
}
