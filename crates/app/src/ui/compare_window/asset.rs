//! 对照窗图片资源状态解析（与主预览共享 Missing/Loading 语义）。

use std::path::PathBuf;

use crate::{PreviewAssetState, ui::compare_window::compare_thumb_state};

pub(crate) fn compare_asset_from_result(
    result: &std::result::Result<PathBuf, String>,
    ext: &str,
    thumb: Option<PathBuf>,
    thumb_failed: bool,
) -> PreviewAssetState {
    match result {
        Ok(path) => {
            if crate::media_sniff::ext_is_always_animated(ext)
                || crate::media_sniff::is_animated_image_file(path, ext)
            {
                // 动图一律用静态首帧缩略图，绝不直接解码全帧；缩略图确认失败时明确报错。
                return match thumb {
                    Some(path) => PreviewAssetState::Ready {
                        path,
                        underlay: None,
                    },
                    None => compare_thumb_state(thumb_failed, "动图首帧缩略图生成失败"),
                };
            }
            let underlay = crate::preview_underlay(path, thumb);
            PreviewAssetState::Ready {
                path: path.clone(),
                underlay,
            }
        }
        Err(err) => {
            if crate::media_sniff::ext_needs_sniff(ext) {
                match thumb {
                    Some(path) => PreviewAssetState::Ready {
                        path,
                        underlay: None,
                    },
                    None => PreviewAssetState::Missing(err.clone()),
                }
            } else {
                PreviewAssetState::Missing(err.clone())
            }
        }
    }
}

