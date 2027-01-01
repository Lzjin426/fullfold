//! 云同步连接目标构造：表单状态转核心目标（保留旧默认目录/前缀语义）。

use fullfold_core::{CloudSyncProvider, CloudSyncTarget};

use super::{CloudSyncState, DEFAULT_CLOUD_PREFIX, webdav_form_directory};

impl CloudSyncState {
    pub fn build_target(&self) -> Result<CloudSyncTarget, String> {
        let endpoint = self.endpoint.trim();
        if endpoint.is_empty() {
            let message = if self.provider == CloudSyncProvider::WebDav {
                "请填写 WebDAV 服务地址"
            } else {
                "请填写 S3 Endpoint"
            };
            return Err(message.into());
        }
        match self.provider {
            CloudSyncProvider::WebDav => {
                let username = self.username.trim();
                if username.is_empty() {
                    return Err("请填写 WebDAV 账号".into());
                }
                if self.secret.is_empty() {
                    return Err("请填写 WebDAV 密码或应用密码".into());
                }
                let directory = if self.prefix.trim().is_empty() && self.manual_exact_root {
                    String::new()
                } else {
                    webdav_form_directory(&self.prefix)?
                };
                Ok(CloudSyncTarget {
                    provider: CloudSyncProvider::WebDav,
                    endpoint: endpoint.to_string(),
                    bucket: String::new(),
                    region: "auto".to_string(),
                    prefix: directory,
                    path_style: None,
                    username: username.to_string(),
                    secret: self.secret.clone(),
                    session_token: None,
                })
            }
            CloudSyncProvider::S3 => {
                let bucket = self.bucket.trim();
                if bucket.is_empty() {
                    return Err("请填写存储桶 Bucket".into());
                }
                let username = self.username.trim();
                if username.is_empty() {
                    return Err("请填写 Access Key ID".into());
                }
                if self.secret.is_empty() {
                    return Err("请填写 Secret Key".into());
                }
                let region = self.region.trim();
                let prefix = self.prefix.trim();
                let prefix = if prefix.is_empty() {
                    DEFAULT_CLOUD_PREFIX
                } else {
                    prefix
                };
                let token = self.session_token.trim();
                Ok(CloudSyncTarget {
                    provider: CloudSyncProvider::S3,
                    endpoint: endpoint.to_string(),
                    bucket: bucket.to_string(),
                    region: if region.is_empty() {
                        "auto".to_string()
                    } else {
                        region.to_string()
                    },
                    prefix: prefix.to_string(),
                    path_style: None,
                    username: username.to_string(),
                    secret: self.secret.clone(),
                    session_token: (!token.is_empty()).then(|| token.to_string()),
                })
            }
        }
    }
}
