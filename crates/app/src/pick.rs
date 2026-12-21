//! 文件选择：桌面端走系统对话框；网页演示没有本地文件系统，统一返回空。

use std::path::PathBuf;

/// 绑定触发操作的窗口，避免系统面板依赖当前主窗口或窗口列表顺序。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn library_folder(
    window: &gpui_kit::Window,
    title: &str,
) -> impl Future<Output = Option<PathBuf>> + use<> {
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_parent(window)
        .set_title(title);
    // 系统面板会记住上次浏览的目录。演示模式从演示库所在目录开始。
    if let Some(root) = std::env::var_os("FULLFOLD_DEMO_LIB")
        && let Some(parent) = std::path::Path::new(&root).parent()
    {
        dialog = dialog.set_directory(parent);
    }
    pick_folder(dialog)
}

#[cfg(target_family = "wasm")]
pub(crate) fn library_folder(
    _window: &gpui_kit::Window,
    _title: &str,
) -> impl Future<Output = Option<PathBuf>> + use<> {
    std::future::ready(None)
}

/// 选择单个文件夹（导出目标等）。
#[cfg(not(target_family = "wasm"))]
pub(crate) async fn folder(title: &str) -> Option<PathBuf> {
    pick_folder(rfd::AsyncFileDialog::new().set_title(title)).await
}

#[cfg(not(target_family = "wasm"))]
async fn pick_folder(dialog: rfd::AsyncFileDialog) -> Option<PathBuf> {
    dialog
        .pick_folder()
        .await
        .map(|handle| handle.path().to_path_buf())
}

/// 网页演示不支持本地文件夹选择。
#[cfg(target_family = "wasm")]
pub(crate) async fn folder(_title: &str) -> Option<PathBuf> {
    None
}

/// 反馈附件点击选择：仅筛选 PNG / JPEG / WebP / GIF，多选返回路径列表（取消为空）。
pub(crate) const FEEDBACK_IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif"];

/// 选择反馈图片（绑定父窗口，支持多选；取消返回空列表）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn feedback_images(
    window: &gpui_kit::Window,
) -> impl Future<Output = Vec<PathBuf>> + use<> {
    let dialog = rfd::AsyncFileDialog::new()
        .set_parent(window)
        .set_title(crate::i18n::t("选择图片"))
        .add_filter(crate::i18n::t("图片"), FEEDBACK_IMAGE_EXTENSIONS);
    pick_files(dialog)
}

#[cfg(not(target_family = "wasm"))]
async fn pick_files(dialog: rfd::AsyncFileDialog) -> Vec<PathBuf> {
    dialog
        .pick_files()
        .await
        .map(|handles| {
            handles
                .into_iter()
                .map(|handle| handle.path().to_path_buf())
                .collect()
        })
        .unwrap_or_default()
}

/// 网页演示不支持本地图片选择。
#[cfg(target_family = "wasm")]
pub(crate) fn feedback_images(
    _window: &gpui_kit::Window,
) -> impl Future<Output = Vec<PathBuf>> + use<> {
    std::future::ready(Vec::new())
}

/// 手动选择 Quiet 程序（quiet.exe / quiet）。
#[cfg(not(target_family = "wasm"))]
pub(crate) async fn quiet_bin() -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_title(crate::i18n::t("选择 Quiet 程序"))
        .pick_file()
        .await
        .map(|handle| handle.path().to_path_buf())
}

/// 网页演示没有本机 Quiet 程序。
#[cfg(target_family = "wasm")]
pub(crate) async fn quiet_bin() -> Option<PathBuf> {
    None
}

/// 选择 Quiet XML 的保存位置。
#[cfg(not(target_family = "wasm"))]
pub(crate) async fn save_xml(default_name: &str) -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_title(crate::i18n::t("导出 Quiet XML"))
        .set_file_name(default_name)
        .add_filter("Quiet XML", &["xml"])
        .save_file()
        .await
        .map(|handle| handle.path().to_path_buf())
}

/// 网页演示不支持导出到 Quiet。
#[cfg(target_family = "wasm")]
pub(crate) async fn save_xml(_default_name: &str) -> Option<PathBuf> {
    None
}

/// 选择单个可执行文件（视频引擎「从本地文件导入」）。
#[cfg(not(target_family = "wasm"))]
pub(crate) async fn executable(title: &str) -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_title(title)
        .pick_file()
        .await
        .map(|handle| handle.path().to_path_buf())
}

/// 网页演示不支持导入本地文件。
#[cfg(target_family = "wasm")]
pub(crate) async fn executable(_title: &str) -> Option<PathBuf> {
    None
}

/// 选择多张图片。
#[cfg(not(target_family = "wasm"))]
pub(crate) async fn images() -> Vec<PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_title(crate::i18n::t("选择要导入的图片"))
        .add_filter(
            crate::i18n::t("图片"),
            &[
                "jpg", "jpeg", "png", "webp", "gif", "bmp", "tif", "tiff", "ico", "svg",
            ],
        )
        .pick_files()
        .await
        .map(|handles| {
            handles
                .into_iter()
                .map(|handle| handle.path().to_path_buf())
                .collect()
        })
        .unwrap_or_default()
}

/// 网页演示不支持导入本地图片。
#[cfg(target_family = "wasm")]
pub(crate) async fn images() -> Vec<PathBuf> {
    Vec::new()
}

/// 选择图片或文件夹（`files == false` 时选文件夹，递归导入）。
#[cfg(not(target_family = "wasm"))]
pub(crate) async fn images_or_folder(files: bool) -> Vec<PathBuf> {
    if files {
        images().await
    } else {
        rfd::AsyncFileDialog::new()
            .set_title(crate::i18n::t("选择要导入的文件夹（递归）"))
            .pick_folder()
            .await
            .map(|handle| vec![handle.path().to_path_buf()])
            .unwrap_or_default()
    }
}

/// 网页演示不支持导入本地文件。
#[cfg(target_family = "wasm")]
pub(crate) async fn images_or_folder(_files: bool) -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feedback_image_filter_keeps_only_supported_formats() {
        assert_eq!(FEEDBACK_IMAGE_EXTENSIONS, &["png", "jpg", "jpeg", "webp", "gif"]);
    }
}
