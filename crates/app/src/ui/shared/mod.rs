pub mod drag_ghost;
pub(crate) mod keyboard_scroll;
pub mod modal_shell;
pub(crate) mod pill;
pub(crate) mod tile_rects;

/// 同名目录以完整父路径区分，写入时仍使用 ID。循环或丢失的父引用在此截断。
pub(crate) fn folder_path(folders: &[crate::api::Folder], id: &str) -> String {
    let lookup = folder_lookup(folders);
    path_from_lookup(&lookup, id)
}

pub(crate) fn folder_lookup(
    folders: &[crate::api::Folder],
) -> std::collections::HashMap<&str, &crate::api::Folder> {
    folders.iter().map(|f| (f.id.as_str(), f)).collect()
}

pub(crate) fn path_from_lookup(
    lookup: &std::collections::HashMap<&str, &crate::api::Folder>,
    id: &str,
) -> String {
    let mut names = Vec::new();
    let mut parent = Some(id);
    let mut visited = std::collections::HashSet::new();
    while let Some(key) = parent
        && visited.insert(key)
        && let Some(folder) = lookup.get(key)
    {
        names.push(folder.name.as_str());
        parent = folder.parent.as_deref();
    }
    names.reverse();
    names.join(" / ")
}
