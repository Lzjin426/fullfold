//! Reader article/snapshot background operations.

use super::*;

impl Worker {
    pub(super) fn run_reader_ops(&mut self, job: Job) {
        match job {
            Job::ArticleFull(id) | Job::ArticleFullRequest { id, .. } => {
                match &self.backend {
                    Some(b) => match b.item(&id) {
                        Ok(item) => {
                            #[cfg(not(target_family = "wasm"))]
                            let video = (item.kind == ItemKind::Video || item.kind == ItemKind::Article)
                                .then(|| b.video_state(&id).ok())
                                .flatten()
                                .map(|state| ReaderVideoState {
                                    ready: state.ready,
                                    file: state.file,
                                });
                            #[cfg(target_family = "wasm")]
                            let video: Option<ReaderVideoState> = None;
                            #[cfg(not(target_family = "wasm"))]
                            let dir = b.original_path(&id).ok().and_then(|p| {
                                let mut cur = p.parent();
                                while let Some(d) = cur {
                                    if d.join("item.json").is_file() {
                                        return Some(d.to_path_buf());
                                    }
                                    cur = d.parent();
                                }
                                None
                            });
                            #[cfg(target_family = "wasm")]
                            let dir: Option<PathBuf> = None;
                            let (markdown, snapshot, snapshot_available, quarantine) =
                                if item.kind == ItemKind::Article {
                                    match b.article_reading(&id) {
                                        Ok(reading) if reading.quarantine.is_some() => {
                                            (None, None, false, reading.quarantine)
                                        }
                                        Ok(reading) => {
                                            #[cfg(not(target_family = "wasm"))]
                                            let snapshot = reading.snapshot.filter(|path| path.is_file());
                                            #[cfg(target_family = "wasm")]
                                            let snapshot = reading.snapshot;
                                            let available =
                                                reading.snapshot_available || snapshot.is_some();
                                            (reading.markdown.map(Ok), snapshot, available, None)
                                        }
                                        Err(e) => (Some(Err(err(e))), None, false, None),
                                    }
                                } else {
                                    (None, None, false, None)
                                };
                            let _ = self.tx.send(Msg::ArticleFull {
                                id,
                                item: Ok(item),
                                dir,
                                markdown,
                                snapshot,
                                snapshot_available,
                                quarantine,
                                video,
                            });
                        }
                        Err(e) => {
                            let _ = self.tx.send(Msg::ArticleFull {
                                id,
                                item: Err(err(e)),
                                dir: None,
                                markdown: None,
                                snapshot: None,
                                snapshot_available: false,
                                quarantine: None,
                                video: None,
                            });
                        }
                    },
                    None => {
                        let _ = self.tx.send(Msg::ArticleFull {
                            id,
                            item: Err(crate::i18n::t("尚未打开图库").into()),
                            dir: None,
                            markdown: None,
                            snapshot: None,
                            snapshot_available: false,
                            quarantine: None,
                            video: None,
                        });
                    }
                }
            }
            Job::ArticleSnapshot(id) | Job::ArticleSnapshotRequest { id, .. } => {
                let result = match &self.backend {
                    Some(b) => b.article_snapshot(&id).map_err(err),
                    None => Err(crate::i18n::t("尚未打开图库").into()),
                };
                let _ = self.tx.send(Msg::ArticleSnapshot { id, result });
            }
            _ => {}
        }
    }
}
