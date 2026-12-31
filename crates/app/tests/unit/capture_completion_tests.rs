//! Exercise delayed writes through the real background worker with loopback fixtures.

use super::*;
use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use fullfold_core::recapture::RecaptureChoice;
use fullfold_core::{CaptureArticle, CaptureImage, CaptureSource};

const TEST_TIMEOUT: Duration = Duration::from_secs(6);

fn article(markdown: String) -> CapturePayload {
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.test/article".into(),
            title: "Synthetic article".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn video() -> fullfold_bridge::VideoCaptureRequest {
    fullfold_bridge::VideoCaptureRequest {
        page_url: "https://example.test/video".into(),
        media_url: None,
        title: "Synthetic video".into(),
        poster: None,
        platform: fullfold_bridge::VideoPlatform::Generic,
        captured_at: "2026-12-29T00:00:00Z".into(),
        tags: Vec::new(),
        folders: Vec::new(),
        auto_download: false,
        private_url: None,
    }
}

fn hold_png() -> (String, mpsc::Receiver<()>, mpsc::Sender<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/test.png", listener.local_addr().unwrap());
    let (requested, observed) = mpsc::channel();
    let (release, held) = mpsc::channel();
    thread::spawn(move || {
        let deadline = Instant::now() + TEST_TIMEOUT;
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return;
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("loopback fixture failed: {error}"),
            }
        };
        socket.set_read_timeout(Some(TEST_TIMEOUT)).unwrap();
        socket.set_write_timeout(Some(TEST_TIMEOUT)).unwrap();
        let mut request = [0; 4096];
        assert!(socket.read(&mut request).unwrap() > 0);
        if requested.send(()).is_err() || held.recv_timeout(TEST_TIMEOUT).is_err() {
            return;
        }
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            4,
            4,
            image::Rgba([15, 36, 215, 255]),
        ))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
        let png = png.into_inner();
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            png.len()
        )
        .unwrap();
        socket.write_all(&png).unwrap();
    });
    (url, observed, release)
}

fn recv(bg: &Bg) -> Msg {
    let deadline = Instant::now() + TEST_TIMEOUT;
    loop {
        if let Ok(msg) = bg.rx.try_recv() {
            return msg;
        }
        assert!(
            Instant::now() < deadline,
            "capture did not report completion"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn saved_article(backend: &SharedBackend) -> ItemId {
    backend
        .save_capture(&article("# Before the retry".into()), &mut |_| {})
        .unwrap()
        .items[0]
        .clone()
}

fn recapture(stamp: String, id: ItemId, version: String, payload: CapturePayload) -> Job {
    Job::ApplyRecapture {
        library_stamp: stamp,
        request_id: 1,
        item_version: version,
        item_id: id,
        payload,
        choice: RecaptureChoice::CreateNew,
    }
}

fn video_job(
    stamp: String,
    request: fullfold_bridge::VideoCaptureRequest,
) -> (Job, mpsc::Receiver<std::result::Result<(), String>>) {
    let (reply, result) = mpsc::sync_channel(1);
    (
        Job::VideoBridgeIntake {
            request,
            job_id: "vjob-test".into(),
            library_stamp: stamp,
            reply,
        },
        result,
    )
}

#[test]
fn capture_completion_regression_delayed_recapture_emits_stamp_after_write() {
    let tmp = tempfile::tempdir().unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(tmp.path().join("library")).unwrap());
    let stamp = backend_library_stamp(&backend);
    let id = saved_article(&backend);
    let version = item_version_token(&backend.item(&id).unwrap());
    let bg = Bg::start_with_backend(backend.clone());
    let (url, requested, release) = hold_png();
    let mut payload = article(format!("# After the retry\n\n![test]({url})"));
    payload.images.push(CaptureImage {
        url,
        role: "inline".into(),
        ..Default::default()
    });
    bg.send(recapture(stamp.clone(), id, version, payload));

    requested.recv_timeout(TEST_TIMEOUT).unwrap();
    thread::sleep(
        cloud_sync_helpers::CloudSyncTiming::default().debounce + Duration::from_millis(50),
    );
    assert!(bg.rx.try_recv().is_err());
    release.send(()).unwrap();
    let msg = recv(&bg);
    assert_eq!(msg.completed_capture_stamp(), Some(stamp.as_str()));
    let Msg::RecaptureApplied {
        result: Ok(report), ..
    } = msg
    else {
        panic!("expected successful recapture");
    };
    assert_eq!(report.accepted, 1);
    assert!(backend.item(&report.items[0]).is_ok());
}

#[test]
fn capture_completion_regression_delayed_bridge_video_emits_stamp_after_write() {
    let tmp = tempfile::tempdir().unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(tmp.path().join("library")).unwrap());
    let stamp = backend_library_stamp(&backend);
    let bg = Bg::start_with_backend(backend.clone());
    let (url, requested, release) = hold_png();
    let mut request = video();
    request.poster = Some(url);
    let (job, reply) = video_job(stamp.clone(), request);
    bg.send(job);

    requested.recv_timeout(TEST_TIMEOUT).unwrap();
    thread::sleep(
        cloud_sync_helpers::CloudSyncTiming::default().debounce + Duration::from_millis(50),
    );
    assert!(bg.rx.try_recv().is_err());
    assert!(reply.try_recv().is_err());
    release.send(()).unwrap();
    reply.recv_timeout(TEST_TIMEOUT).unwrap().unwrap();
    let msg = recv(&bg);
    assert_eq!(msg.completed_capture_stamp(), Some(stamp.as_str()));
    let Msg::VideoIntakeDone {
        result: Ok(notice), ..
    } = msg
    else {
        panic!("expected video intake success");
    };
    assert_eq!(
        backend.item(&notice.id).unwrap().kind,
        fullfold_core::ItemKind::Video
    );
}

#[test]
fn capture_completion_regression_failed_and_stale_writes_emit_no_sync_stamp() {
    let tmp = tempfile::tempdir().unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(tmp.path().join("library")).unwrap());
    let stamp = backend_library_stamp(&backend);
    let old_stamp = "old-library|/old-root".to_string();
    let id = saved_article(&backend);
    let version = item_version_token(&backend.item(&id).unwrap());
    let bg = Bg::start_with_backend(backend.clone());
    for (job_stamp, job_version) in [
        (stamp.clone(), "different-version".to_string()),
        (old_stamp.clone(), version),
    ] {
        bg.send(recapture(
            job_stamp,
            id.clone(),
            job_version,
            article("# After".into()),
        ));
        let msg = recv(&bg);
        assert_eq!(msg.completed_capture_stamp(), None);
        assert!(matches!(msg, Msg::RecaptureApplied { result: Err(_), .. }));
    }
    let mut invalid = video();
    invalid.page_url.clear();
    for (job_stamp, request) in [(stamp, invalid), (old_stamp, video())] {
        let (job, reply) = video_job(job_stamp, request);
        bg.send(job);
        assert!(reply.recv_timeout(TEST_TIMEOUT).unwrap().is_err());
        let msg = recv(&bg);
        assert_eq!(msg.completed_capture_stamp(), None);
        assert!(matches!(msg, Msg::VideoIntakeFailed { .. }));
    }
    assert_eq!(
        backend
            .query(&Filter::default(), Sort::AddedDesc, 0, 10)
            .unwrap()
            .total,
        1
    );
}
