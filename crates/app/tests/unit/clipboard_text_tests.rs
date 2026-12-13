use crate::clipboard_text::{
    classify_clipboard_text, image_filename_from_url, ClipboardText,
};

#[::core::prelude::v1::test]
fn image_links_are_recognized_with_or_without_query() {
    assert_eq!(
        classify_clipboard_text("https://example.com/cat.png"),
        ClipboardText::ImageUrl("https://example.com/cat.png".into())
    );
    // 查询串 / 锚点不影响扩展名判定（CDN 链接常见）。
    assert_eq!(
        classify_clipboard_text("https://cdn.example.com/a.JPG?w=800&h=600#top"),
        ClipboardText::ImageUrl("https://cdn.example.com/a.JPG?w=800&h=600#top".into())
    );
    assert_eq!(
        classify_clipboard_text("看这张 https://example.com/pic.webp 很漂亮"),
        ClipboardText::ImageUrl("https://example.com/pic.webp".into())
    );
    // 引号 / 括号包裹的链接也能剥出来。
    assert_eq!(
        classify_clipboard_text("\"https://example.com/a.avif\""),
        ClipboardText::ImageUrl("https://example.com/a.avif".into())
    );
}

#[::core::prelude::v1::test]
fn ordinary_pages_are_web_urls_not_images() {
    assert_eq!(
        classify_clipboard_text("https://example.com/article/42"),
        ClipboardText::WebUrl("https://example.com/article/42".into())
    );
    // 路径结尾不像图片（.html/.php）不当作图片。
    assert_eq!(
        classify_clipboard_text("https://example.com/view.php?id=3"),
        ClipboardText::WebUrl("https://example.com/view.php?id=3".into())
    );
    assert_eq!(classify_clipboard_text(""), ClipboardText::Other);
    assert_eq!(classify_clipboard_text("只是普通文字"), ClipboardText::Other);
    assert_eq!(
        classify_clipboard_text("ftp://example.com/a.png"),
        ClipboardText::Other
    );
}

#[::core::prelude::v1::test]
fn download_filename_is_sanitized() {
    assert_eq!(
        image_filename_from_url("https://example.com/dir/cat.png?x=1"),
        "cat.png"
    );
    assert_eq!(
        image_filename_from_url("https://example.com/name"),
        "name.png"
    );
    assert_eq!(
        image_filename_from_url("https://example.com/a:b:c.webp"),
        "a_b_c.webp"
    );
    assert_eq!(image_filename_from_url("https://example.com/"), "粘贴图片.png");
}
