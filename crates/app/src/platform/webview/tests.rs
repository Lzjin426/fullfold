
    use super::{
        stub, CreateJob, NativeWebView, PageGeometry, SnapshotFrame, SnapshotHost, SnapshotState,
        VideoPage,
    };
    use std::sync::{Arc, RwLock};

    #[test]
    fn stub_backend_satisfies_native_webview_contract() {
        let live: &dyn NativeWebView = &stub::Live;
        assert!(live.set_rect((0.0, 0.0), (800.0, 600.0), 2.0).is_ok());
        assert!(live.set_page_geometry(None).is_ok());
        assert!(live
            .set_page_geometry(Some(PageGeometry {
                full_w: 800.0,
                full_h: 1200.0,
                hidden_top: 120.0,
                scale: 2.0,
            }))
            .is_ok());
        assert!(live.set_visible(true).is_ok());
        assert!(live.set_visible(false).is_ok());
        assert!(live.focus_parent().is_ok());
        assert!(live.focus_webview().is_ok());
        assert!(live.load("about:blank").is_ok());
        assert!(live.eval("void 0").is_ok());
        live.commit();

        let (links, _) = async_channel::unbounded();
        let (ipc, _) = async_channel::unbounded();
        let job = CreateJob {
            generation: 1,
            item_id: "item-1".to_string(),
            mount: Arc::new(RwLock::new(None)),
            video_options: Arc::new(RwLock::new(super::VideoPlayerOptions::default())),
            url: "fullfold://localhost/item-1/snapshot.html".to_string(),
            origin: (0.0, 0.0),
            size: (640.0, 480.0),
            scale: 1.0,
            bg: (255, 255, 255),
            links,
            ipc,
            #[cfg(not(target_family = "wasm"))]
            native_surface: None,
            #[cfg(not(target_family = "wasm"))]
            native_input: None,
        };
        assert!(stub::create_stub(&job).is_err());
    }

    #[derive(Clone, Default)]
    struct FakeLog {
        events: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
        rects: std::rc::Rc<std::cell::RefCell<Vec<((f64, f64), (f64, f64), f32)>>>,
        visible: std::rc::Rc<std::cell::RefCell<Vec<bool>>>,
        pages: std::rc::Rc<std::cell::RefCell<Vec<Option<PageGeometry>>>>,
        commits: std::rc::Rc<std::cell::Cell<usize>>,
        dropped: std::rc::Rc<std::cell::Cell<usize>>,
    }

    struct FakeLive {
        log: FakeLog,
    }

    impl Drop for FakeLive {
        fn drop(&mut self) {
            self.log.dropped.set(self.log.dropped.get() + 1);
        }
    }

    impl NativeWebView for FakeLive {
        fn set_rect(
            &self,
            origin: (f64, f64),
            size: (f64, f64),
            scale: f32,
        ) -> Result<(), String> {
            self.log.events.borrow_mut().push("rect".into());
            self.log.rects.borrow_mut().push((origin, size, scale));
            Ok(())
        }
        fn set_page_geometry(&self, geometry: Option<PageGeometry>) -> Result<(), String> {
            self.log.events.borrow_mut().push("page".into());
            self.log.pages.borrow_mut().push(geometry);
            Ok(())
        }
        fn set_visible(&self, visible: bool) -> Result<(), String> {
            self.log.events.borrow_mut().push(format!("visible:{visible}"));
            self.log.visible.borrow_mut().push(visible);
            Ok(())
        }
        fn focus_parent(&self) -> Result<(), String> {
            Ok(())
        }
        fn focus_webview(&self) -> Result<(), String> {
            Ok(())
        }
        fn load(&self, url: &str) -> Result<(), String> {
            self.log.events.borrow_mut().push(format!("load:{url}"));
            Ok(())
        }
        fn eval(&self, js: &str) -> Result<(), String> {
            self.log.events.borrow_mut().push(format!("eval:{js}"));
            Ok(())
        }
        fn commit(&self) {
            self.log.commits.set(self.log.commits.get() + 1);
        }
    }

    fn frame_video(item: &str, video_id: &str) -> SnapshotFrame {
        SnapshotFrame {
            mode_snapshot: false,
            video: Some(VideoPage {
                video_id: video_id.to_string(),
                file: "original.mp4".to_string(),
                poster: Some("poster.jpg".to_string()),
                title: "遮挡视频".to_string(),
                autoplay: true,
                resume_ms: None,
                is_gif: false,
                native_controls: true,
            }),
            visible: true,
            destroy: false,
            item_id: item.to_string(),
            files_root: std::path::PathBuf::from("C:/tmp/files"),
            source_url: None,
            allowed_file: None,
            origin: (10.0, 20.0),
            size: (640.0, 360.0),
            scale: 1.0,
            page: Some(PageGeometry {
                full_w: 640.0,
                full_h: 360.0,
                hidden_top: 0.0,
                scale: 1.0,
            }),
        }
    }

    #[test]
    fn native_layer_sync_applies_bounds_visibility_page_geometry_and_commits_on_change() {
        let log = FakeLog::default();
        let mut host = SnapshotHost::new();
        let mut frame = frame_video("cap_occ", "v0");
        let job = host.sync(&frame).create.expect("首次应创建");
        host.install(job.generation, FakeLive { log: log.clone() }, "cap_occ");
        let _ = host.sync(&frame);
        assert_eq!(log.visible.borrow().as_slice(), &[true]);
        assert_eq!(log.rects.borrow().len(), 1);
        assert_eq!(log.pages.borrow().len(), 1);
        assert_eq!(log.pages.borrow()[0], frame.page);
        assert_eq!(log.commits.get(), 1);
        // 相同帧不重复下发/提交。
        let _ = host.sync(&frame);
        assert_eq!(log.events.borrow().len(), 3);
        assert_eq!(log.commits.get(), 1);
        // 滚动到部分可见：native bounds 收敛到交集 + 页面 hidden_top 变化，且不重载页面。
        frame.origin = (10.0, 52.0);
        frame.size = (640.0, 200.0);
        frame.page = Some(PageGeometry {
            full_w: 640.0,
            full_h: 360.0,
            hidden_top: 120.0,
            scale: 1.0,
        });
        let _ = host.sync(&frame);
        assert_eq!(log.rects.borrow().len(), 2);
        assert_eq!(
            log.pages.borrow().last().copied().flatten().unwrap().hidden_top,
            120.0
        );
        assert!(!log.events.borrow().iter().any(|e| e.starts_with("load:")));
        // 完全滚出：只隐藏 native surface，保留实例与进度，不重载。
        frame.visible = false;
        let _ = host.sync(&frame);
        assert_eq!(*log.visible.borrow().last().unwrap(), false);
        assert!(!log.events.borrow().iter().any(|e| e.starts_with("load:")));
        // 回到可见且 DPI 变化：重新显示并重新下发 scale。
        frame.visible = true;
        frame.scale = 1.5;
        let _ = host.sync(&frame);
        assert_eq!(*log.visible.borrow().last().unwrap(), true);
        assert_eq!(log.rects.borrow().last().unwrap().2, 1.5);
        // 切换视频：现有实例走 live.load（不重新创建），清空已应用状态后重新下发。
        let mut next = frame_video("cap_occ", "v1");
        next.scale = 1.5;
        assert!(host.sync(&next).create.is_none(), "已有实例应复用而非创建");
        assert!(log
            .events
            .borrow()
            .iter()
            .any(|e| e.contains("__player__") && e.contains("v=v1")));
        assert_eq!(log.rects.borrow().last().unwrap().2, 1.5, "重载后重新下发缩放");
        // 销毁：实例被 drop，挂载点清空。
        host.destroy();
        assert_eq!(log.dropped.get(), 1);
        assert_eq!(host.state(), SnapshotState::Idle);
    }
