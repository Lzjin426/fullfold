//! 手动复制/粘贴的连接位置格式。它不接受任何凭据字段。

use fullfold_core::CloudSyncProvider;
use fullfold_core::sync::{s3::S3Config, webdav::webdav_directory_endpoint};

use super::CloudSyncState;

const HEADER: &str = "Fullfold connection v1";
const MAX_BYTES: usize = 8192;

pub(crate) enum CloudSyncLocation {
    WebDav {
        endpoint: String,
        directory: String,
    },
    S3 {
        endpoint: String,
        bucket: String,
        region: String,
        prefix: String,
    },
}

fn clean(value: &str) -> bool {
    !value.is_empty() && value == value.trim() && !value.chars().any(char::is_control)
}

impl CloudSyncLocation {
    pub(crate) fn new(
        provider: CloudSyncProvider,
        endpoint: &str,
        bucket: &str,
        region: &str,
        prefix: &str,
    ) -> Self {
        match provider {
            CloudSyncProvider::WebDav => Self::WebDav {
                endpoint: endpoint.to_owned(),
                directory: prefix.to_owned(),
            },
            CloudSyncProvider::S3 => Self::S3 {
                endpoint: endpoint.to_owned(),
                bucket: bucket.to_owned(),
                region: region.to_owned(),
                prefix: prefix.to_owned(),
            },
        }
    }

    fn valid(&self) -> bool {
        let endpoint = match self {
            Self::WebDav { endpoint, .. } | Self::S3 { endpoint, .. } => endpoint,
        };
        // Reject ambiguous input before the transport URL parser can normalize it.
        let Some((scheme, rest)) = endpoint.split_once("://") else {
            return false;
        };
        if !clean(endpoint)
            || !matches!(scheme, "https" | "http")
            || rest.starts_with('/')
            || endpoint.contains(['@', '?', '#', '\\'])
            || endpoint.chars().any(char::is_whitespace)
        {
            return false;
        }
        match self {
            Self::WebDav { directory, .. } => {
                directory.is_empty()
                    || (clean(directory)
                        && webdav_directory_endpoint(endpoint, directory).is_ok())
            }
            Self::S3 {
                bucket,
                region,
                prefix,
                ..
            } => {
                [bucket, region, prefix]
                    .into_iter()
                    .all(|value| clean(value))
                    && S3Config {
                        endpoint: endpoint.clone(),
                        bucket: bucket.clone(),
                        region: region.clone(),
                        prefix: prefix.clone(),
                        ..Default::default()
                    }
                    .validate_location()
                    .is_ok()
            }
        }
    }

    pub(crate) fn encode(&self) -> Option<String> {
        if !self.valid() {
            return None;
        }
        let json = match self {
            Self::WebDav {
                endpoint,
                directory,
            } => serde_json::to_string(&["webdav", endpoint, directory]),
            Self::S3 {
                endpoint,
                bucket,
                region,
                prefix,
            } => serde_json::to_string(&["s3", endpoint, bucket, region, prefix]),
        }
        .ok()?;
        let text = format!("{HEADER}\n{json}");
        (text.len() <= MAX_BYTES).then_some(text)
    }

    pub(crate) fn decode(text: &str) -> Option<Self> {
        if text.len() > MAX_BYTES {
            return None;
        }
        let (header, json) = text.split_once('\n')?;
        if header.strip_suffix('\r').unwrap_or(header) != HEADER {
            return None;
        }
        let fields: Vec<String> = serde_json::from_str(json).ok()?;
        let location = match fields.as_slice() {
            [provider, endpoint, directory] if provider == "webdav" => {
                Self::new(CloudSyncProvider::WebDav, endpoint, "", "", directory)
            }
            [provider, endpoint, bucket, region, prefix] if provider == "s3" => {
                Self::new(CloudSyncProvider::S3, endpoint, bucket, region, prefix)
            }
            _ => return None,
        };
        location.valid().then_some(location)
    }

    /// Applying a location never carries credentials across to the new address.
    /// The connection form must still be submitted explicitly with fresh credentials.
    pub(crate) fn apply_to(self, state: &mut CloudSyncState) {
        let manual_exact_root = match self {
            Self::WebDav {
                endpoint,
                directory,
            } => {
                state.provider = CloudSyncProvider::WebDav;
                state.endpoint = endpoint;
                state.prefix = directory.clone();
                state.bucket.clear();
                state.region.clear();
                directory.is_empty()
            }
            Self::S3 {
                endpoint,
                bucket,
                region,
                prefix,
            } => {
                state.provider = CloudSyncProvider::S3;
                state.endpoint = endpoint;
                state.bucket = bucket;
                state.region = region;
                state.prefix = prefix;
                false
            }
        };
        state.username.clear();
        state.secret.clear();
        state.session_token.clear();
        state.show_secret = false;
        state.presets_open = false;
        state.manual_location = true;
        state.manual_exact_root = manual_exact_root;
        state.advanced_open = true;
        state.run.error = None;
        state.invalidate_form_checks();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_sync_location_rejects_versions_extra_fields_and_invalid_targets() {
        for json in [
            r#"["webdav","https://alice:secret@example.test","Fullfold"]"#,
            r#"["webdav","https://alice:123/secret@example.test","Fullfold"]"#,
            r#"["webdav","https://example.test?token=secret","Fullfold"]"#,
            r#"["webdav","https://example.test#secret","Fullfold"]"#,
            r#"["webdav","https://example.test","../Fullfold"]"#,
            r#"["webdav","http://example.test","Fullfold"]"#,
            r#"["webdav","https://example.test","Fullfold","secret"]"#,
            r#"["s3","https://example.test","bad bucket","auto","Fullfold"]"#,
            r#"["s3","https://example.test","bucket","bad region","Fullfold"]"#,
            r#"["s3","https://example.test","bucket","auto","a//b"]"#,
            r#"["s3","https://example.test","bucket","auto","Fullfold","secret"]"#,
            r#"{"provider":"webdav","secret":"secret"}"#,
        ] {
            assert!(CloudSyncLocation::decode(&format!("{HEADER}\n{json}")).is_none());
        }
        assert!(
            CloudSyncLocation::decode(
                r#"Fullfold connection v2
["webdav","https://example.test","Fullfold"]"#
            )
            .is_none()
        );
        assert!(CloudSyncLocation::decode(&" ".repeat(MAX_BYTES + 1)).is_none());
    }

    #[test]
    fn cloud_sync_location_paste_clears_credentials_and_prior_checks() {
        let mut state = CloudSyncState::default();
        state.username = "old-user".into();
        state.secret = "old-secret".into();
        state.session_token = "old-token".into();
        state.test.result = Some(Ok(()));
        state.confirm_create = true;
        let text = CloudSyncLocation::new(
            CloudSyncProvider::S3,
            "https://example.test",
            "bucket",
            "auto",
            "team/Fullfold",
        )
        .encode()
        .unwrap();
        let windows_text = text.replacen('\n', "\r\n", 1);
        CloudSyncLocation::decode(&windows_text)
            .unwrap()
            .apply_to(&mut state);
        assert_eq!(state.provider, CloudSyncProvider::S3);
        assert_eq!(state.prefix, "team/Fullfold");
        assert_eq!(state.bucket, "bucket");
        assert!(
            state.username.is_empty() && state.secret.is_empty() && state.session_token.is_empty()
        );
        assert_eq!(state.test.result, None);
        assert!(!state.confirm_create);
        assert!(state.build_target().is_err());
    }
}
