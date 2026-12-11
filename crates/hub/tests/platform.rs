//! CTFd adapter against a mock CTFd, plus the submit guard's wiring in the hub.

use std::{net::SocketAddr, sync::Arc};

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use serde_json::{Value, json};
use warroom_hub::platform::{Ctfd, PlatformAdapter, SubmitStatus};

#[derive(Clone)]
struct Mock {
    token: String,
}

async fn challenges(State(m): State<Mock>, headers: HeaderMap) -> (StatusCode, Json<Value>) {
    if headers.get("authorization").and_then(|v| v.to_str().ok())
        != Some(&format!("Token {}", m.token))
    {
        return (StatusCode::UNAUTHORIZED, Json(json!({"success": false})));
    }
    (
        StatusCode::OK,
        Json(json!({"success": true, "data": [
            {"id": 7, "name": "SQL 101", "category": "web", "value": 100, "solves": 3, "state": "visible"},
            {"id": 8, "name": "Pwn", "category": "pwn", "value": 250, "solves": 0, "state": "visible"}
        ]})),
    )
}

async fn attempt(
    State(m): State<Mock>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if headers.get("authorization").and_then(|v| v.to_str().ok())
        != Some(&format!("Token {}", m.token))
    {
        return (StatusCode::UNAUTHORIZED, Json(json!({"success": false})));
    }
    assert_eq!(body["challenge_id"], 7, "the numeric id is forwarded");
    let status = match body["submission"].as_str().unwrap_or("") {
        "flag{good}" => "correct",
        "flag{dup}" => "already_solved",
        "flag{slow}" => "ratelimited",
        _ => "incorrect",
    };
    (
        StatusCode::OK,
        Json(json!({"success": true, "data": {"status": status}})),
    )
}

async fn start_mock(token: &str) -> SocketAddr {
    let app = Router::new()
        .route("/api/v1/challenges", get(challenges))
        .route("/api/v1/challenges/attempt", post(attempt))
        .with_state(Mock {
            token: token.to_string(),
        });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    addr
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ctfd_sync_and_submit_statuses() {
    let addr = start_mock("secret-token").await;
    let ctfd = Arc::new(Ctfd::new(format!("http://{addr}"), "secret-token"));
    let rows = tokio::task::spawn_blocking(move || ctfd.sync())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].ext_id, "7");
    assert_eq!(rows[0].points, 100);
    assert_eq!(rows[0].solves, Some(3));

    let ctfd = Arc::new(Ctfd::new(format!("http://{addr}"), "secret-token"));
    let statuses = tokio::task::spawn_blocking(move || {
        [
            ctfd.submit("7", "flag{good}"),
            ctfd.submit("7", "flag{bad}"),
            ctfd.submit("7", "flag{dup}"),
            ctfd.submit("7", "flag{slow}"),
        ]
    })
    .await
    .unwrap();
    assert_eq!(statuses[0].as_ref().unwrap(), &SubmitStatus::Correct);
    assert_eq!(statuses[1].as_ref().unwrap(), &SubmitStatus::Incorrect);
    assert_eq!(statuses[2].as_ref().unwrap(), &SubmitStatus::AlreadySolved);
    assert_eq!(statuses[3].as_ref().unwrap(), &SubmitStatus::Ratelimited);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ctfd_wrong_token_is_authentication_required_and_never_leaks() {
    let addr = start_mock("right-token").await;
    let ctfd = Ctfd::new(format!("http://{addr}"), "wrong-token");
    let err = tokio::task::spawn_blocking(move || ctfd.sync())
        .await
        .unwrap()
        .unwrap_err();
    assert!(matches!(
        err,
        warroom_hub::platform::PlatformError::AuthenticationRequired
    ));
    assert!(!err.to_string().contains("wrong-token"));
}
