//! 文件选择：桌面端走系统对话框；网页演示没有本地文件系统，统一返回空。

use std::path::PathBuf;

/// 选择单个文件夹（导出目标 / 打开图库）。
#[cfg(not(target_family = "wasm"))]
pub(crate) async fn folder(title: &str) -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_title(title)
        .pick_folder()
        .await
        .map(|handle| handle.path().to_path_buf())
}

/// 网页演示不支持本地文件夹选择。
#[cfg(target_family = "wasm")]
pub(crate) async fn folder(_title: &str) -> Option<PathBuf> {
    None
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
