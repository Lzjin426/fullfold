//! 生产远端构造器：按连接配置与密钥构造 S3 / WebDAV / 自部署服务端远端。

#![cfg(not(target_family = "wasm"))]

use std::sync::Arc;

use fullfold_core::sync::{
    RemoteError, RemoteErrorKind, S3Config, S3Remote, SelfHostConfig, SelfHostedRemote,
    SyncRemote, WebDavConfig, WebDavRemote,
};

use super::cloud_sync::{CloudConnectionConfig, CloudSecret, RemoteFactory};

/// 生产远端构造器：按连接类型构造 S3 / WebDAV / 自部署服务端远端。
pub fn default_remote_factory() -> RemoteFactory {
    Arc::new(build_remote)
}

/// 按配置与密钥构造核心同步远端。
pub fn build_remote(
    config: &CloudConnectionConfig,
    secret: &CloudSecret,
) -> Result<Box<dyn SyncRemote>, RemoteError> {
    match (config, secret) {
        (
            CloudConnectionConfig::S3 {
                endpoint,
                bucket,
                region,
                prefix,
                path_style,
                ..
            },
            CloudSecret::S3 {
                access_key_id,
                secret_key,
            },
        ) => {
            let mut s3 = S3Config::new(
                endpoint.trim(),
                bucket.trim(),
                access_key_id.trim(),
                secret_key.as_str(),
            )
            .with_region(if region.trim().is_empty() {
                "auto"
            } else {
                region.trim()
            })
            .with_prefix(prefix.as_str());
            if let Some(path_style) = path_style {
                s3 = s3.with_path_style(*path_style);
            }
            Ok(Box::new(S3Remote::new(s3)?))
        }
        (
            CloudConnectionConfig::WebDav {
                url, directory, ..
            },
            CloudSecret::WebDav { username, password },
        ) => {
            let dav = WebDavConfig::new(url.trim(), username.trim(), password.as_str())
                .with_directory(directory.as_str());
            Ok(Box::new(WebDavRemote::new(dav)?))
        }
        (
            CloudConnectionConfig::SelfHosted { endpoint, .. },
            CloudSecret::SelfHosted { connection_key },
        ) => {
            let config = SelfHostConfig {
                url: endpoint.clone(),
                connection_key: connection_key.clone(),
            };
            Ok(Box::new(SelfHostedRemote::new(config)?))
        }
        _ => Err(RemoteError::new(RemoteErrorKind::Config(
            "凭据类型与连接方式不匹配，请重新填写。".to_string(),
        ))),
    }
}
