//! 剪贴板文本的意图识别：粘贴时区分「图片直链」「普通网页链接」与其它文本。

/// 剪贴板文本里识别出的意图。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ClipboardText {
    /// 可直接下载的图片直链（.png/.jpg/.jpeg/.webp/.gif/.avif/.bmp/.svg）。
    ImageUrl(String),
    /// 普通网页链接：不作为图片导入，给「请用浏览器插件剪藏」的人话提示。
    WebUrl(String),
    /// 其它文本（含空文本）。
    Other,
}

const IMAGE_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "avif", "bmp", "svg",
];

/// 判断 URL 路径部分（去掉查询串与锚点）是否以图片扩展名结尾。
fn is_image_url(url: &str) -> bool {
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_end_matches('/');
    let Some(ext) = path.rsplit('.').next() else {
        return false;
    };
    let ext = ext.to_ascii_lowercase();
    IMAGE_EXTS.contains(&ext.as_str())
}

/// 在任意文本中找出第一个 http(s) 链接并分类。
pub(crate) fn classify_clipboard_text(text: &str) -> ClipboardText {
    for token in text.split_whitespace() {
        let url = token.trim_matches(|c: char| {
            matches!(c, '"' | '\'' | '(' | ')' | '[' | ']' | '<' | '>' | '，' | '。' | '、')
        });
        if url.starts_with("http://") || url.starts_with("https://") {
            return if is_image_url(url) {
                ClipboardText::ImageUrl(url.to_string())
            } else {
                ClipboardText::WebUrl(url.to_string())
            };
        }
    }
    ClipboardText::Other
}

/// 从图片直链推断下载后的文件名（取路径最后一段；无扩展名时按 png 兜底）。
pub(crate) fn image_filename_from_url(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or("");
    // 只取路径段：`https://host/` 没有文件名，主机名不能当文件名。
    let leaf = match path.split_once("://") {
        Some((_, rest)) => rest
            .split('/')
            .skip(1)
            .filter(|s| !s.is_empty())
            .last()
            .unwrap_or(""),
        None => path.rsplit('/').find(|s| !s.is_empty()).unwrap_or(""),
    };
    let leaf = leaf
        .chars()
        .map(|c| {
            if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect::<String>();
    if leaf.is_empty() {
        "粘贴图片.png".to_string()
    } else if leaf.contains('.') {
        leaf
    } else {
        format!("{leaf}.png")
    }
}

#[cfg(test)]
#[path = "../tests/unit/clipboard_text_tests.rs"]
mod tests;
