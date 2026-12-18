//! macOS PhotoKit 只读用户相簿与「最近添加」智能相簿枚举。
//!
//! 严格遵循隐私优先：
//! - 仅在已获 `Authorized | Limited` 授权时调用 PhotoKit，不申请额外权限、不触发云端下载。
//! - `Limited` 模式下在枚举前后均调用 `limited_scope_matches` 核验可见集合，
//!   并将所有相簿的资产 ID 严格交集到已核验集合；空相簿直接跳过，防止泄露未授权相簿名。
//! - 「最近添加」仅读取 PhotoKit 真实 `PHAssetCollectionSubtypeSmartAlbumRecentlyAdded (206)`，
//!   绝不以 `creationDate` 冒充。

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

use fullfold_core::apple_photos::{ApplePhotoAlbum, ApplePhotoAlbumsSnapshot, PhotoPermission};
use objc::runtime::Object;
use objc::{class, msg_send, sel, sel_impl};

use super::macos::{
    authorization_status, limited_scope_matches, nsstring_to_string, photo_fetch_options,
};
use super::FETCH_CANCELED_ERROR;

const COLLECTION_TYPE_ALBUM: isize = 1;
const COLLECTION_TYPE_SMART_ALBUM: isize = 2;
const COLLECTION_SUBTYPE_ANY: isize = isize::MAX;
/// macOS SDK `PhotosTypes.h`: `PHAssetCollectionSubtypeSmartAlbumRecentlyAdded = 206`。
const SUBTYPE_SMART_RECENTLY_ADDED: isize = 206;

fn scope_changed_err() -> String {
    crate::i18n::t("照片访问范围可能已变化，请重试").to_string()
}

unsafe fn collect_collection_asset_ids(
    col: *mut Object,
    asset_opts: *mut Object,
    allowed: Option<&HashSet<&str>>,
) -> Vec<String> {
    let assets: *mut Object = unsafe {
        msg_send![class!(PHAsset), fetchAssetsInAssetCollection: col options: asset_opts]
    };
    if assets.is_null() {
        return Vec::new();
    }
    let count: usize = unsafe { msg_send![assets, count] };
    if count == 0 {
        return Vec::new();
    }
    let mut ids = Vec::with_capacity(count.min(200_000));
    for ix in 0..count {
        let asset: *mut Object = unsafe { msg_send![assets, objectAtIndex: ix] };
        if asset.is_null() {
            continue;
        }
        let aid = unsafe { nsstring_to_string(msg_send![asset, localIdentifier]) };
        if aid.is_empty() {
            continue;
        }
        if allowed.is_some_and(|set| !set.contains(aid.as_str())) {
            continue;
        }
        ids.push(aid);
    }
    ids
}

/// 按需读取当前授权范围内的用户相簿与「最近添加」智能相簿。
pub(super) fn fetch_albums(
    expected_limited_ids: Option<&[String]>,
    cancel: Option<&AtomicBool>,
) -> Result<ApplePhotoAlbumsSnapshot, String> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(FETCH_CANCELED_ERROR.to_string());
    }
    let before = authorization_status();
    if before == PhotoPermission::NotDetermined || before.is_blocked() {
        return Err(crate::i18n::t("尚未获得照片库读取权限").to_string());
    }
    let allowed_owned: Option<HashSet<&str>> = if before.is_limited() {
        let Some(expected) = expected_limited_ids else {
            return Err(scope_changed_err());
        };
        if limited_scope_matches(expected) != Some(true) {
            return Err(scope_changed_err());
        }
        Some(expected.iter().map(String::as_str).collect())
    } else {
        None
    };

    let snapshot = objc::rc::autoreleasepool(|| unsafe {
        let nil = std::ptr::null_mut::<Object>();
        let asset_opts = photo_fetch_options();
        let mut albums = Vec::new();

        let collections: *mut Object = msg_send![
            class!(PHAssetCollection),
            fetchAssetCollectionsWithType: COLLECTION_TYPE_ALBUM
            subtype: COLLECTION_SUBTYPE_ANY
            options: nil
        ];
        if !collections.is_null() {
            let col_count: usize = msg_send![collections, count];
            for c_ix in 0..col_count {
                if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                    return Err(FETCH_CANCELED_ERROR.to_string());
                }
                let entry = objc::rc::autoreleasepool(|| {
                    let col: *mut Object = msg_send![collections, objectAtIndex: c_ix];
                    if col.is_null() {
                        return None;
                    }
                    let id = nsstring_to_string(msg_send![col, localIdentifier]);
                    if id.is_empty() {
                        return None;
                    }
                    let asset_ids =
                        collect_collection_asset_ids(col, asset_opts.0, allowed_owned.as_ref());
                    if asset_ids.is_empty() {
                        return None;
                    }
                    let raw_title = nsstring_to_string(msg_send![col, localizedTitle]);
                    let title = if raw_title.trim().is_empty() {
                        crate::i18n::t("未命名相簿").to_string()
                    } else {
                        raw_title
                    };
                    Some(ApplePhotoAlbum { id, title, asset_ids })
                });
                if let Some(album) = entry {
                    albums.push(album);
                }
            }
        }

        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(FETCH_CANCELED_ERROR.to_string());
        }

        let mut recently_added_ids = Vec::new();
        let smart: *mut Object = msg_send![
            class!(PHAssetCollection),
            fetchAssetCollectionsWithType: COLLECTION_TYPE_SMART_ALBUM
            subtype: SUBTYPE_SMART_RECENTLY_ADDED
            options: nil
        ];
        if !smart.is_null() {
            let s_count: usize = msg_send![smart, count];
            if s_count > 0 {
                let col: *mut Object = msg_send![smart, objectAtIndex: 0usize];
                if !col.is_null() {
                    recently_added_ids =
                        collect_collection_asset_ids(col, asset_opts.0, allowed_owned.as_ref());
                }
            }
        }

        Ok(ApplePhotoAlbumsSnapshot {
            albums,
            recently_added_ids,
        })
    })?;

    if authorization_status() != before {
        return Err(scope_changed_err());
    }
    if before.is_limited() {
        let Some(expected) = expected_limited_ids else {
            return Err(scope_changed_err());
        };
        if limited_scope_matches(expected) != Some(true) {
            return Err(scope_changed_err());
        }
    }
    Ok(snapshot)
}
