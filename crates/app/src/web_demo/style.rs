//! 演示库内存态：文件夹与标签图标 / 颜色样式写入。

use super::*;

pub(super) fn set_folder_style(
    data: &mut DemoData,
    id: &FolderId,
    icon: Option<&IconSpec>,
    color: Option<&str>,
) -> Result<Folder> {
    let icon = normalize_icon_spec(icon)?;
    let color = normalize_folder_color(color)?;
    let folder = data
        .folders
        .iter_mut()
        .find(|f| &f.folder.id == id)
        .ok_or_else(|| CoreError::NotFound(id.clone()))?;
    folder.folder.icon = icon;
    folder.folder.color = color;
    Ok(folder.folder.clone())
}

pub(super) fn set_tag_style(
    data: &mut DemoData,
    name: &str,
    icon: Option<&IconSpec>,
    color: Option<&str>,
) -> Result<()> {
    let normalized = normalize_tag_name(name)
        .ok_or_else(|| CoreError::Unsupported("标签名不能为空".to_string()))?;
    let icon = normalize_icon_spec(icon)?;
    let color = normalize_tag_color(color)?;
    if icon.is_none() && color.is_none() {
        data.tag_styles.remove(&normalized);
    } else {
        data.tag_styles.insert(normalized, (icon, color));
    }
    Ok(())
}
