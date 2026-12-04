use agent_server::{Config, build_router};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use uuid::Uuid;

const ALICE: &str = "11111111-1111-4111-8111-111111111111";
const BOB: &str = "22222222-2222-4222-8222-222222222222";
const KEY: &str = "test-key-never-log";

struct Recorded {
    method: Method,
    query: Vec<(String, String)>,
    token: String,
    body: Value,
}

struct Database {
    rows: Vec<Value>,
    requests: Vec<Recorded>,
    failure: Option<(StatusCode, String)>,
    forced_row: Option<Value>,
    page_size: usize,
}

impl Default for Database {
    fn default() -> Self {
        Self {
            rows: vec![],
            requests: vec![],
            failure: None,
            forced_row: None,
            page_size: 2,
        }
    }
}

fn row(user: &str, id: &str) -> Value {
    json!({"id": id, "user_id": user, "name": "test", "model": "test-model",
        "base_url": "https://api.example.test/v1", "api_key_encrypted": null,
        "created_at": "2026-12-03T00:00:00Z", "updated_at": "2026-12-03T00:00:00Z"})
}

async fn mock(State(db): State<Arc<Mutex<Database>>>, request: Request) -> Response {
    let (parts, bytes) = request.into_parts();
    assert_eq!(parts.headers["apikey"], "sb_publishable_test");
    let token = parts.headers[header::AUTHORIZATION]
        .to_str()
        .unwrap()
        .to_owned();
    let user = match token.as_str() {
        "Bearer alice-token" => ALICE,
        "Bearer bob-token" => BOB,
        _ => "",
    };
    if user.is_empty() {
        return (StatusCode::UNAUTHORIZED, "expired secret details").into_response();
    }
    if parts.uri.path() == "/auth/v1/user" {
        return axum::Json(
            json!({"id": user, "email": "test@example.test", "role": "authenticated"}),
        )
        .into_response();
    }
    if parts.uri.path() == "/rest/v1/users" {
        return axum::Json(json!([{"id": user, "email": "test@example.test", "display_name": "test", "created_at": "2026-12-03T00:00:00Z"}])).into_response();
    }
    assert_eq!(parts.uri.path(), "/rest/v1/model_api_configs");
    let query: Vec<(String, String)> =
        reqwest::Url::parse(&format!("http://localhost{}", parts.uri))
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect();
    let param = |key: &str| {
        query
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    };
    assert_eq!(param("user_id"), Some(format!("eq.{user}").as_str()));
    let bytes = to_bytes(bytes, 16384).await.unwrap();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    let mut db = db.lock().unwrap();
    db.requests.push(Recorded {
        method: parts.method.clone(),
        query: query.clone(),
        token,
        body: body.clone(),
    });
    if let Some((status, body)) = &db.failure {
        return (*status, body.clone()).into_response();
    }
    if let Some(row) = &db.forced_row {
        return ([("content-range", "0-0/1")], axum::Json(json!([row]))).into_response();
    }
    let id = param("id").map(|value| value.strip_prefix("eq.").unwrap());
    let matches = |row: &&Value| row["user_id"] == user && id.is_none_or(|id| row["id"] == id);
    let mut selected: Vec<Value> = db.rows.iter().filter(matches).cloned().collect();
    match parts.method {
        Method::GET => {
            if id.is_none() {
                assert_eq!(param("order"), Some("created_at.asc,id.asc"));
                assert_eq!(parts.headers["prefer"], "count=exact");
                selected.sort_by_key(|row| {
                    (
                        row["created_at"].as_str().unwrap().to_owned(),
                        row["id"].as_str().unwrap().to_owned(),
                    )
                });
                let total = selected.len();
                let offset: usize = param("offset").unwrap().parse().unwrap();
                let limit: usize = param("limit").unwrap().parse().unwrap();
                selected = selected
                    .into_iter()
                    .skip(offset)
                    .take(limit.min(db.page_size))
                    .collect();
                let range = if selected.is_empty() {
                    format!("*/{total}")
                } else {
                    format!("{offset}-{}/{total}", offset + selected.len() - 1)
                };
                ([("content-range", range)], axum::Json(json!(selected))).into_response()
            } else {
                axum::Json(json!(selected)).into_response()
            }
        }
        Method::POST => {
            assert_eq!(parts.headers["prefer"], "return=representation");
            assert_eq!(body["user_id"], user);
            let mut value = body;
            value["created_at"] = json!("2026-12-03T00:00:00Z");
            value["updated_at"] = value["created_at"].clone();
            db.rows.push(value.clone());
            (StatusCode::CREATED, axum::Json(json!([value]))).into_response()
        }
        Method::PATCH => {
            assert_eq!(parts.headers["prefer"], "return=representation");
            for value in &mut selected {
                for (key, patch) in body.as_object().unwrap() {
                    value[key] = patch.clone();
                }
                value["updated_at"] = json!("2026-12-03T00:01:00Z");
                let saved = db
                    .rows
                    .iter_mut()
                    .find(|row| row["id"] == value["id"])
                    .unwrap();
                *saved = value.clone();
            }
            axum::Json(json!(selected)).into_response()
        }
        Method::DELETE => {
            assert_eq!(parts.headers["prefer"], "return=representation");
            db.rows
                .retain(|row| !(row["user_id"] == user && id.is_some_and(|id| row["id"] == id)));
            axum::Json(json!(selected)).into_response()
        }
        _ => panic!("unexpected method"),
    }
}

struct Fixture {
    app: Router,
    db: Arc<Mutex<Database>>,
    task: tokio::task::JoinHandle<()>,
}

impl Fixture {
    async fn new() -> Self {
        let db = Arc::new(Mutex::new(Database::default()));
        let upstream = Router::new().fallback(mock).with_state(db.clone());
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
        Self { app, db, task }
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> Response {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let body = match body {
            Some(value) => {
                request = request.header(header::CONTENT_TYPE, "application/json");
                Body::from(value.to_string())
            }
            None => Body::empty(),
        };
        self.app
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap()
    }

    async fn create(&self, user: &str, key: &str) -> Value {
        let response = self.send(Method::POST, "/api/model-configs", Some(user), Some(json!({
            "name": " test ", "model": " test-model ", "baseUrl": " http://localhost:11434/v1/// ", "apiKey": key,
        }))).await;
        assert_eq!(response.status(), StatusCode::CREATED);
        read(response).await
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn read(response: Response) -> Value {
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        response.headers()[header::X_CONTENT_TYPE_OPTIONS],
        "nosniff"
    );
    serde_json::from_slice(&to_bytes(response.into_body(), 100_000).await.unwrap()).unwrap()
}

#[tokio::test]
async fn crud_encrypts_keys_and_exposes_them_only_in_owner_detail() {
    let fixture = Fixture::new().await;
    let summary = fixture.create("alice-token", KEY).await;
    let id = summary["id"].as_str().unwrap();
    assert!(Uuid::parse_str(id).is_ok());
    assert_eq!(summary["name"], "test");
    assert_eq!(summary["baseUrl"], "http://localhost:11434/v1");
    assert_eq!(summary["hasApiKey"], true);
    assert!(summary.get("apiKey").is_none());
    assert!(summary.get("userId").is_none());
    assert!(!summary.to_string().contains(KEY));
    let encrypted = fixture.db.lock().unwrap().rows[0]["api_key_encrypted"].clone();
    assert_ne!(encrypted, KEY);
    assert!(encrypted.is_string());
    let path = format!("/api/model-configs/{id}");
    let detail = read(
        fixture
            .send(Method::GET, &path, Some("alice-token"), None)
            .await,
    )
    .await;
    assert_eq!(detail["apiKey"], KEY);
    let list = read(
        fixture
            .send(Method::GET, "/api/model-configs", Some("alice-token"), None)
            .await,
    )
    .await;
    assert_eq!(list, json!([summary]));

    let updated = read(
        fixture
            .send(
                Method::PATCH,
                &path,
                Some("alice-token"),
                Some(json!({"name":" changed "})),
            )
            .await,
    )
    .await;
    assert_eq!(updated["name"], "changed");
    assert!(updated.get("apiKey").is_none());
    assert_eq!(
        fixture.db.lock().unwrap().rows[0]["api_key_encrypted"],
        encrypted
    );
    let rotated = "replacement-test-key";
    let response = fixture
        .send(
            Method::PATCH,
            &path,
            Some("alice-token"),
            Some(json!({"apiKey": rotated})),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let detail = read(
        fixture
            .send(Method::GET, &path, Some("alice-token"), None)
            .await,
    )
    .await;
    assert_eq!(detail["apiKey"], rotated);
    let cleared = read(
        fixture
            .send(
                Method::PATCH,
                &path,
                Some("alice-token"),
                Some(json!({"apiKey":""})),
            )
            .await,
    )
    .await;
    assert_eq!(cleared["hasApiKey"], false);
    assert!(fixture.db.lock().unwrap().rows[0]["api_key_encrypted"].is_null());
    let detail = read(
        fixture
            .send(Method::GET, &path, Some("alice-token"), None)
            .await,
    )
    .await;
    assert_eq!(detail["apiKey"], "");
    assert_eq!(
        fixture
            .send(Method::DELETE, &path, Some("alice-token"), None)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        fixture
            .send(Method::GET, &path, Some("alice-token"), None)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let db = fixture.db.lock().unwrap();
    assert!(db.requests.iter().all(|request| {
        request.token == "Bearer alice-token"
            && request
                .query
                .iter()
                .any(|(key, value)| key == "user_id" && value == &format!("eq.{ALICE}"))
    }));
    assert!(
        db.requests
            .iter()
            .filter(|request| request.method == Method::PATCH)
            .all(|request| request.body.get("api_key").is_none()
                && request.body.get("apiKey").is_none())
    );
}

#[tokio::test]
async fn reads_all_pages_even_if_supabase_limits_pages_below_requested_size() {
    let fixture = Fixture::new().await;
    for index in (1..=5).rev() {
        fixture
            .db
            .lock()
            .unwrap()
            .rows
            .push(row(ALICE, &format!("00000000-0000-4000-8000-{index:012}")));
    }
    fixture
        .db
        .lock()
        .unwrap()
        .rows
        .push(row(BOB, &Uuid::new_v4().to_string()));
    let list = read(
        fixture
            .send(Method::GET, "/api/model-configs", Some("alice-token"), None)
            .await,
    )
    .await;
    let values = list.as_array().unwrap();
    assert_eq!(values.len(), 5);
    assert!(
        values
            .windows(2)
            .all(|pair| pair[0]["id"].as_str() < pair[1]["id"].as_str())
    );
    assert!(
        values
            .iter()
            .all(|value| value.get("apiKey").is_none() && value["hasApiKey"] == false)
    );
    assert_eq!(fixture.db.lock().unwrap().requests.len(), 3);
}

#[tokio::test]
async fn other_users_cannot_read_update_or_delete_a_configuration() {
    let fixture = Fixture::new().await;
    let summary = fixture.create("alice-token", KEY).await;
    let path = format!("/api/model-configs/{}", summary["id"].as_str().unwrap());
    for method in [Method::GET, Method::PATCH, Method::DELETE] {
        let body = (method == Method::PATCH).then(|| json!({"name":"stolen"}));
        let response = fixture.send(method, &path, Some("bob-token"), body).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(read(response).await["code"], "model_config_not_found");
    }
    assert_eq!(
        read(
            fixture
                .send(Method::GET, "/api/model-configs", Some("bob-token"), None)
                .await
        )
        .await,
        json!([])
    );
    assert_eq!(
        read(
            fixture
                .send(Method::GET, &path, Some("alice-token"), None)
                .await
        )
        .await["apiKey"],
        KEY
    );
}

#[tokio::test]
async fn authentication_is_required_for_every_operation() {
    let fixture = Fixture::new().await;
    let detail = format!("/api/model-configs/{}", Uuid::new_v4());
    for token in [None, Some("expired-token")] {
        for (method, path, body) in [
            (Method::GET, "/api/model-configs", None),
            (
                Method::POST,
                "/api/model-configs",
                Some(json!({"name":"new", "model":"m", "baseUrl":"https://example.test"})),
            ),
            (Method::GET, detail.as_str(), None),
            (Method::PATCH, detail.as_str(), Some(json!({"name":"new"}))),
            (Method::DELETE, detail.as_str(), None),
        ] {
            let response = fixture.send(method, path, token, body).await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            assert!(!read(response).await.to_string().contains("secret details"));
        }
    }
    assert!(fixture.db.lock().unwrap().requests.is_empty());
}

#[tokio::test]
async fn invalid_inputs_never_reach_the_configuration_table() {
    let fixture = Fixture::new().await;
    let path = format!("/api/model-configs/{}", Uuid::new_v4());
    for input in [
        json!({}),
        json!({"apiKey":null}),
        json!({"name":null}),
        json!({"name":" "}),
        json!({"name":"bad\u{0000}name"}),
        json!({"name":"x".repeat(101)}),
        json!({"model":"m".repeat(256)}),
        json!({"baseUrl":"ftp://example.test"}),
        json!({"baseUrl":"https://example.test?key=secret"}),
        json!({"apiKey":"secret\ninjected"}),
        json!({"apiKey":"密钥"}),
        json!({"apiKey":"k".repeat(4097)}),
        json!({"id":Uuid::new_v4()}),
        json!({"userId": BOB}),
    ] {
        let response = fixture
            .send(Method::PATCH, &path, Some("alice-token"), Some(input))
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(read(response).await["code"], "invalid_model_config");
    }
    for input in [
        json!({}),
        json!({"name":"x","model":"m","baseUrl":"https://example.test","apiKey":null}),
        json!({"name":"x","model":"m","baseUrl":"https://example.test","userId":BOB}),
    ] {
        assert_eq!(
            fixture
                .send(
                    Method::POST,
                    "/api/model-configs",
                    Some("alice-token"),
                    Some(input)
                )
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        fixture
            .send(
                Method::GET,
                "/api/model-configs/not-a-uuid",
                Some("alice-token"),
                None
            )
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let response = fixture
        .send(
            Method::PATCH,
            &path,
            Some("alice-token"),
            Some(json!({"name":"x".repeat(9000)})),
        )
        .await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(read(response).await["code"], "payload_too_large");
    assert!(fixture.db.lock().unwrap().requests.is_empty());
    let local = fixture.create("alice-token", "").await;
    assert_eq!(local["hasApiKey"], false);
}

#[tokio::test]
async fn upstream_failures_and_corrupt_ciphertext_do_not_expose_secrets() {
    let fixture = Fixture::new().await;
    let summary = fixture.create("alice-token", KEY).await;
    let path = format!("/api/model-configs/{}", summary["id"].as_str().unwrap());
    for (upstream, expected) in [
        (StatusCode::SERVICE_UNAVAILABLE, StatusCode::BAD_GATEWAY),
        (StatusCode::UNAUTHORIZED, StatusCode::UNAUTHORIZED),
        (StatusCode::FORBIDDEN, StatusCode::UNAUTHORIZED),
        (StatusCode::TOO_MANY_REQUESTS, StatusCode::TOO_MANY_REQUESTS),
        (StatusCode::OK, StatusCode::BAD_GATEWAY),
    ] {
        fixture.db.lock().unwrap().failure = Some((upstream, format!("internal {KEY}")));
        let response = fixture
            .send(Method::GET, &path, Some("alice-token"), None)
            .await;
        assert_eq!(response.status(), expected);
        if expected == StatusCode::TOO_MANY_REQUESTS {
            assert_eq!(response.headers()[header::RETRY_AFTER], "60");
        }
        let body = read(response).await.to_string();
        assert!(!body.contains(KEY));
        assert!(!body.contains("internal"));
    }
    fixture.db.lock().unwrap().failure = None;
    fixture.db.lock().unwrap().rows[0]["api_key_encrypted"] = json!("invalid-encrypted-secret");
    let response = fixture
        .send(Method::GET, &path, Some("alice-token"), None)
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(
        !read(response)
            .await
            .to_string()
            .contains("invalid-encrypted-secret")
    );
    fixture.db.lock().unwrap().forced_row = Some(row(BOB, summary["id"].as_str().unwrap()));
    let response = fixture
        .send(Method::GET, &path, Some("alice-token"), None)
        .await;
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn cors_allows_patch_and_delete_only_for_configured_origins() {
    let fixture = Fixture::new().await;
    for origin in ["http://localhost:1420", "https://attacker.example"] {
        for method in ["PATCH", "DELETE"] {
            let response = fixture
                .app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(Method::OPTIONS)
                        .uri("/api/model-configs/00000000-0000-4000-8000-000000000001")
                        .header(header::ORIGIN, origin)
                        .header(header::ACCESS_CONTROL_REQUEST_METHOD, method)
                        .header(
                            header::ACCESS_CONTROL_REQUEST_HEADERS,
                            "authorization,content-type",
                        )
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
            let allowed = response.headers()[header::ACCESS_CONTROL_ALLOW_METHODS]
                .to_str()
                .unwrap();
            assert!(allowed.contains(method));
        }
    }
}
