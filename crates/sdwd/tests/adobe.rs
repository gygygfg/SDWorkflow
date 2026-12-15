//! Adobe 工程 API：PSD 打开/图层/保存、prproj 导入、Premiere/FLA 导出。

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use serde_json::{json, Value};
use tower::ServiceExt;

use sdw_adapters::adobe::write_psd;
use sdw_app::adobe::{PsdDocument, PsdLayer};

const PNG_1X1: &[u8] = include_bytes!("../../../fixtures/v2/one.png");

fn app() -> (Router, std::sync::Arc<sdwd::AppState>) {
    let state = sdwd::bootstrap::test_state();
    (sdwd::http::router(state.clone()), state)
}

fn get(uri: &str) -> Request<Body> {
    Request::builder()
        .method(Method::GET)
        .uri(uri)
        .body(Body::empty())
        .unwrap()
}

fn post_json(uri: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn post_bytes(uri: &str, bytes: &[u8]) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(bytes.to_vec()))
        .unwrap()
}

fn put_json(uri: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::PUT)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn json_body(resp: axum::response::Response) -> Value {
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn create_project(router: &Router, name: &str) -> String {
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/projects",
            json!({"name": name, "root_path": format!("/tmp/{name}")}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn sample_psd() -> Vec<u8> {
    let width = 8u32;
    let height = 8u32;
    let mut bottom = Vec::new();
    for _ in 0..width * height {
        bottom.extend_from_slice(&[200, 30, 40, 255]);
    }
    let mut top = Vec::new();
    for y in 0..height {
        for x in 0..width {
            if (2..6).contains(&x) && (2..6).contains(&y) {
                top.extend_from_slice(&[10, 20, 30, 128]);
            } else {
                top.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    write_psd(&PsdDocument {
        width,
        height,
        layers: vec![
            PsdLayer {
                name: "底图".into(),
                visible: true,
                opacity: 255,
                blend: "norm".into(),
                left: 0,
                top: 0,
                width,
                height,
                rgba: bottom,
            },
            PsdLayer {
                name: "高光".into(),
                visible: true,
                opacity: 200,
                blend: "norm".into(),
                left: 0,
                top: 0,
                width,
                height,
                rgba: top,
            },
        ],
        warnings: Vec::new(),
    })
    .unwrap()
}

fn sample_prproj() -> String {
    let fps_ticks = 254_016_000_000u128 / 30;
    let frames = fps_ticks * 45;
    format!(
        r#"<PremiereData Version="3">
  <VideoTrackGroup ObjectID="7"><TrackGroup><FrameRate>{fps_ticks}</FrameRate><Tracks><Track Index="0" ObjectURef="vt"/></Tracks></TrackGroup></VideoTrackGroup>
  <Sequence ObjectUID="seq-1"><TrackGroups><TrackGroup Index="0"><Second ObjectRef="7"/><First>x</First></TrackGroup></TrackGroups><Name>合成序列</Name><FrameRect>0,0,1280,720</FrameRect></Sequence>
  <VideoClipTrack ObjectUID="vt"><ClipTrack><Track><Index>0</Index></Track><ClipItems><TrackItems><TrackItem ObjectRef="i1"/></TrackItems></ClipItems></ClipTrack></VideoClipTrack>
  <VideoClipTrackItem ObjectID="i1"><ClipTrackItem><TrackItem><Start>0</Start><End>{frames}</End></TrackItem><SubClip ObjectRef="s1"/></ClipTrackItem></VideoClipTrackItem>
  <SubClip ObjectID="s1"><MasterClip ObjectURef="m1"/><Clip ObjectRef="c1"/></SubClip>
  <VideoClip ObjectID="c1"><Clip><Source ObjectRef="src1"/></Clip></VideoClip>
  <VideoMediaSource ObjectID="src1"><MediaSource><Media ObjectURef="md1"/></MediaSource></VideoMediaSource>
  <Media ObjectUID="md1"><Title>shot01.mp4</Title><FilePath>C:\media\shot01.mp4</FilePath></Media>
  <MasterClip ObjectUID="m1"><Name>shot01.mp4</Name></MasterClip>
</PremiereData>"#
    )
}

#[tokio::test]
async fn psd_open_layer_and_save_roundtrip() {
    use base64::Engine;
    let (router, _) = app();
    let project_id = create_project(&router, "adobe-psd").await;
    let psd = sample_psd();

    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/adobe/open?filename=test.psd"),
            &psd,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["format"], "psd");
    assert_eq!(body["data"]["layer_count"], 2);
    assert_eq!(body["data"]["layers"][1]["name"], "高光");
    assert_eq!(body["data"]["layers"][1]["opacity"], 200);
    let asset_id = body["data"]["asset_id"].as_str().unwrap().to_string();

    let resp = router
        .clone()
        .oneshot(get(&format!(
            "/api/v1/adobe/assets/{asset_id}/psd/layer?index=1"
        )))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()[header::CONTENT_TYPE], "image/png");

    let resp = router
        .clone()
        .oneshot(get(&format!(
            "/api/v1/adobe/assets/{asset_id}/psd/preview?w=64"
        )))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let png = base64::engine::general_purpose::STANDARD.encode(PNG_1X1);
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/adobe/psd"),
            json!({
                "filename": "存回.psd",
                "width": 2,
                "height": 2,
                "layers": [{
                    "name": "图层 A",
                    "visible": true,
                    "opacity": 255,
                    "blend": "norm",
                    "width": 2,
                    "height": 2,
                    "png_base64": png,
                }],
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let saved = json_body(resp).await;
    let saved_id = saved["data"]["asset_id"].as_str().unwrap();
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/adobe/assets/{saved_id}/document")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let document = json_body(resp).await;
    assert_eq!(document["data"]["format"], "psd");
    assert_eq!(document["data"]["layer_count"], 1);
}

#[tokio::test]
async fn prproj_import_creates_branch_and_timeline() {
    let (router, _) = app();
    let project_id = create_project(&router, "adobe-pr").await;
    let xml = sample_prproj();

    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/adobe/open?filename=test.prproj"),
            xml.as_bytes(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["format"], "prproj");
    assert_eq!(body["data"]["sequences"][0]["clip_count"], 1);
    assert_eq!(body["data"]["sequences"][0]["width"], 1280);
    let asset_id = body["data"]["asset_id"].as_str().unwrap().to_string();

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/adobe/assets/{asset_id}/import"),
            json!({"sequence_index": 0, "branch_name": "PR 导入"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let imported = json_body(resp).await;
    assert_eq!(imported["data"]["clip_count"], 1);
    assert_eq!(imported["data"]["branch_name"], "PR 导入");

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects/{project_id}/timeline")))
        .await
        .unwrap();
    let timeline = json_body(resp).await;
    assert_eq!(timeline["data"]["doc"]["width"], 1280);
    assert_eq!(
        timeline["data"]["doc"]["tracks"][0]["clips"][0]["label"],
        "shot01.mp4"
    );
    assert!(timeline["data"]["doc"]["tracks"][0]["clips"][0]["asset_id"].is_null());
}

#[tokio::test]
async fn export_premiere_zip_and_fla() {
    let (router, _) = app();
    let project_id = create_project(&router, "adobe-export").await;

    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=shot.png"),
            PNG_1X1,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let asset_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects/{project_id}/branches")))
        .await
        .unwrap();
    let branch = json_body(resp).await;
    let branch_id = branch["data"][0]["id"].as_str().unwrap().to_string();

    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/projects/{project_id}/timeline?branch_id={branch_id}"),
            json!({
                "expected_revision": 0,
                "doc": {
                    "fps": 30,
                    "width": 640,
                    "height": 360,
                    "tracks": [{
                        "id": "v1",
                        "kind": "video",
                        "clips": [{
                            "id": "c1",
                            "asset_id": asset_id,
                            "start_ms": 0,
                            "duration_ms": 1000,
                            "label": "镜头一",
                        }],
                    }],
                },
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/adobe/premiere"),
            json!({"branch_id": branch_id}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let bundle = json_body(resp).await;
    let bundle_id = bundle["data"]["asset_id"].as_str().unwrap();
    assert!(bundle["data"]["filename"]
        .as_str()
        .unwrap()
        .ends_with(".zip"));
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/adobe/assets/{bundle_id}/download")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers()[header::CONTENT_DISPOSITION]
        .to_str()
        .unwrap()
        .contains("attachment"));
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(&bytes[..2], b"PK");

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/adobe/fla"),
            json!({"branch_id": branch_id, "filename": "动画"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let fla = json_body(resp).await;
    assert_eq!(fla["data"]["filename"], "动画.fla");
}
