use agent_server::{Config, build_router};
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::State,
    http::{Request, StatusCode, header},
    routing::{get, post},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

const USER_ID: &str = "e586d46e-ce6f-40cd-91f7-a64ae57e10ea";
const GOOD_TOKEN: &str = "valid-test-access-token";

async fn fixture() -> (Router, tokio::task::JoinHandle<()>, Arc<Mutex<Vec<Value>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let upstream = Router::new()
        .route("/auth/v1/token", post(|State(requests): State<Arc<Mutex<Vec<Value>>>>, Json(input): Json<Value>| async move {
            requests.lock().unwrap().push(input.clone());
            if input["password"] == "valid-password" || input["refresh_token"] == "valid-refresh" {
                (StatusCode::OK, Json(json!({"access_token": GOOD_TOKEN, "refresh_token": "valid-refresh", "token_type":"bearer", "expires_in":3600,
                    "user":{"id": USER_ID,"email":"test@example.test","role":"authenticated"}})))
            } else { (StatusCode::BAD_REQUEST, Json(json!({"msg":"Invalid login credentials; internal details must not be exposed"}))) }
        }))
        .route("/auth/v1/user", get(|headers: axum::http::HeaderMap| async move {
            if headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {GOOD_TOKEN}")) {
                (StatusCode::OK, Json(json!({"id":USER_ID,"email":"test@example.test","role":"authenticated"})))
            } else { (StatusCode::UNAUTHORIZED, Json(json!({"msg":"invalid JWT"}))) }
        }))
        .route("/auth/v1/logout", post(|| async { StatusCode::NO_CONTENT }))
        .route("/rest/v1/users", get(|headers: axum::http::HeaderMap| async move {
            assert_eq!(headers["apikey"], "sb_publishable_test");
            assert_eq!(headers[header::AUTHORIZATION], format!("Bearer {GOOD_TOKEN}"));
            Json(json!([{"id":USER_ID,"email":"test@example.test","display_name":"测试用户","created_at":"2026-11-29T00:00:00Z"}]))
        }))
        .with_state(requests.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        axum::serve(listener, upstream).await.unwrap();
    });
    let app = build_router(Config {
        supabase_url: format!("http://{address}"),
        publishable_key: "sb_publishable_test".into(),
        model_api_key_encryption_key: [7; 32],
        bind: "127.0.0.1:0".parse().unwrap(),
        allowed_origins: vec!["http://localhost:1420".parse().unwrap()],
    })
    .unwrap();
    (app, task, requests)
}

fn post_json(path: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn body_json(response: axum::response::Response) -> Value {
    serde_json::from_slice(&to_bytes(response.into_body(), 16384).await.unwrap()).unwrap()
}

#[tokio::test]
async fn login_refresh_and_profile_use_supabase_auth_and_user_scoped_requests() {
    let (app, upstream, requests) = fixture().await;
    let response = app
        .clone()
        .oneshot(post_json(
            "/api/auth/login",
            json!({"email":" test@example.test ","password":"valid-password"}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let session = body_json(response).await;
    assert_eq!(session["user"]["id"], USER_ID);
    assert_eq!(session["access_token"], GOOD_TOKEN);
    assert_eq!(requests.lock().unwrap()[0]["email"], "test@example.test");
    let profile = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/auth/me")
                .header(header::AUTHORIZATION, format!("Bearer {GOOD_TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(profile.status(), StatusCode::OK);
    let refresh = app
        .clone()
        .oneshot(post_json(
            "/api/auth/refresh",
            json!({"refresh_token":"valid-refresh"}),
        ))
        .await
        .unwrap();
    assert_eq!(refresh.status(), StatusCode::OK);
    let logout = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/logout")
                .header(header::AUTHORIZATION, format!("Bearer {GOOD_TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(logout.status(), StatusCode::NO_CONTENT);
    upstream.abort();
}

#[tokio::test]
async fn missing_malformed_forged_and_expired_tokens_are_rejected() {
    let (app, upstream, _) = fixture().await;
    for token in [
        None,
        Some("Basic secret"),
        Some("Bearer "),
        Some("Bearer a b"),
        Some("Bearer forged.jwt.token"),
        Some("Bearer expired-test-token"),
    ] {
        let mut request = Request::builder().uri("/api/auth/me");
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, token);
        }
        let response = app
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
    upstream.abort();
}

#[tokio::test]
async fn wrong_password_does_not_expose_upstream_details_and_attempts_are_limited() {
    let (app, upstream, _) = fixture().await;
    for attempt in 0..11 {
        let response = app
            .clone()
            .oneshot(post_json(
                "/api/auth/login",
                json!({"email":"test@example.test","password":"wrong-password"}),
            ))
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            if attempt < 10 {
                StatusCode::UNAUTHORIZED
            } else {
                StatusCode::TOO_MANY_REQUESTS
            }
        );
        let body = body_json(response).await;
        assert!(!body.to_string().contains("internal details"));
        assert!(!body.to_string().contains("wrong-password"));
    }
    upstream.abort();
}

#[tokio::test]
async fn cors_only_allows_configured_origins_and_rejects_oversized_bodies() {
    let (app, upstream, _) = fixture().await;
    for origin in ["http://localhost:1420", "https://attacker.example"] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("OPTIONS")
                    .uri("/api/auth/login")
                    .header(header::ORIGIN, origin)
                    .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                    .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "content-type")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN),
            origin == "http://localhost:1420"
        );
    }
    let response = app
        .oneshot(post_json(
            "/api/auth/login",
            json!({"email":"test@example.test","password":"a".repeat(10000)}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    upstream.abort();
}
