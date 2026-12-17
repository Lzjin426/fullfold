//! 面向用户的错误文案翻译层：把底层错误翻译成「发生了什么 + 可以怎么做」。
//!
//! 匹配条件始终针对底层原始错误特征（含原始中文措辞与英文系统错误），
//! 输出文案再按当前语言走 `t()` 翻译；未知错误原样返回，绝不臆造原因。

use crate::i18n::{translate_for, Lang};

/// 把一条底层错误翻译成当前语言的安静、可行动文案。
pub(crate) fn humanize(raw: &str) -> String {
    humanize_in(raw, crate::i18n::lang())
}

fn humanize_in(raw: &str, lang: Lang) -> String {
    let tr = |zh: &'static str| -> &'static str { translate_for(lang, zh) };
    let text = raw.trim();
    if text.is_empty() {
        return tr("操作没有完成，请稍后再试").to_string();
    }
    let lower = text.to_ascii_lowercase();
    if lower.contains("permission denied")
        || lower.contains("os error 13")
        || lower.contains("access is denied")
        || text.contains("拒绝访问")
        || text.contains("权限不足")
        || text.contains("无权限")
    {
        return tr("没有权限访问这个文件或文件夹：请检查系统权限后重试，或在文件管理器里手动打开")
            .to_string();
    }
    if text.contains("无法确认原图") {
        return tr("无法确认原图，未加入图库").to_string();
    }
    if text.contains("原图文件缺失")
        || text.contains("正文配图缺失")
        || text.contains("正文配图文件缺失")
        || text.contains("原图缺失")
    {
        return tr("原图文件缺失，无法加入图库").to_string();
    }
    if text.contains("索引锁被污染") || lower.contains("database is locked") {
        return tr("资料索引暂时忙不过来：稍等几秒再试；若一直这样，重新打开软件即可重建索引")
            .to_string();
    }
    if text.contains("no such file") || lower.contains("not found") || text.contains("找不到") {
        return tr("文件可能已被移动或删除：重新扫描储存库可以同步最新状态").to_string();
    }
    if lower.contains("connection") || lower.contains("network") || text.contains("网络") {
        return tr("网络连接不稳定：检查网络后重试").to_string();
    }
    // 展示层黑话替换：派生文件即预览用副本，不改变用户文件。
    text.replace("派生 PNG", tr("预览图"))
        .replace("未本地化", tr("未保存到本地"))
}

#[cfg(test)]
mod tests {
    use super::humanize_in;
    use crate::i18n::Lang;

    #[test]
    fn english_mode_triages_raw_chinese_errors_and_outputs_english() {
        let cases = [
            (
                "拒绝访问 (os error 13)",
                "No permission to access this file or folder. Check system permissions or open it manually in your file manager.",
            ),
            (
                "索引锁被污染",
                "The index is busy: wait a few seconds and retry; if it persists, reopen the app to rebuild the index.",
            ),
            (
                "找不到文件",
                "The file may have been moved or deleted: rescan the library to sync the latest state",
            ),
            (
                "网络连接失败",
                "Network is unstable. Check your connection and retry.",
            ),
            ("派生 PNG 未本地化", "Preview image Not saved locally"),
        ];
        for (raw, expected) in cases {
            assert_eq!(humanize_in(raw, Lang::En), expected, "raw={raw}");
        }
        assert_eq!(humanize_in("  ", Lang::En), "Action did not finish. Please try again later.");
    }

    #[test]
    fn uncertain_original_missing_and_permission_are_distinct_in_both_languages() {
        let raw = "无法确认原图，未加入图库：files/cover.png 缺少可核验的原图信息";
        assert!(humanize_in(raw, Lang::ZhCn).contains("无法确认原图，未加入图库"));
        assert!(!humanize_in(raw, Lang::ZhCn).contains("移动或删除"));
        assert_eq!(
            humanize_in(raw, Lang::En),
            "Could not confirm the original image; not added to the gallery"
        );
        let missing = "原图文件缺失：files/inline/12345678.png";
        assert_eq!(humanize_in(missing, Lang::ZhCn), "原图文件缺失，无法加入图库");
        assert_eq!(
            humanize_in(missing, Lang::En),
            "The original image file is missing; cannot add it to the gallery"
        );
        let denied = "无权限读取原图文件";
        assert!(humanize_in(denied, Lang::ZhCn).contains("没有权限"));
        assert!(humanize_in(denied, Lang::En).contains("No permission"));
    }
}
