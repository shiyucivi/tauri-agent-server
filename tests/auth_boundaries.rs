use agent_server::{Config, build_router};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
};
use tower::ServiceExt;

const USER_ID: &str = "e586d46e-ce6f-40cd-91f7-a64ae57e10ea";
const TOKEN: &str = "test-access-token";

struct RecordedRequest {
    method: Method,
    uri: String,
    headers: HeaderMap,
    body: Value,
}

#[derive(Clone)]
struct Upstream {
    session: (StatusCode, String),
    identity: (StatusCode, String),
    profiles: (StatusCode, String),
    logout: StatusCode,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
}

fn identity() -> Value {
    json!({"id": USER_ID, "email": "test@example.test", "role": "authenticated"})
}

fn session() -> Value {
    json!({
        "access_token": TOKEN, "refresh_token": "test-refresh-token",
        "expires_in": 3600, "token_type": "bearer", "user": identity()
    })
}

impl Default for Upstream {
    fn default() -> Self {
        Self {
            session: (StatusCode::OK, session().to_string()),
            identity: (StatusCode::OK, identity().to_string()),
            profiles: (
                StatusCode::OK,
                json!([{
                    "id": USER_ID, "email": "test@example.test", "display_name": "测试用户",
                    "created_at": "2026-11-29T00:00:00Z"
                }])
                .to_string(),
            ),
            logout: StatusCode::NO_CONTENT,
            requests: Arc::default(),
        }
    }
}

async fn mock_supabase(State(state): State<Upstream>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    assert_eq!(parts.headers["apikey"], "sb_publishable_test");
    let bytes = to_bytes(body, 16384).await.unwrap();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    let reply = match parts.uri.path() {
        "/auth/v1/token" => state.session,
        "/auth/v1/user" => state.identity,
        "/rest/v1/users" => state.profiles,
        "/auth/v1/logout" => (state.logout, String::new()),
        path => panic!("unexpected upstream path: {path}"),
    };
    state.requests.lock().unwrap().push(RecordedRequest {
        method: parts.method,
        uri: parts.uri.to_string(),
        headers: parts.headers,
        body,
    });
    (
        reply.0,
        [(header::CONTENT_TYPE, "application/json")],
        reply.1,
    )
        .into_response()
}

struct Fixture {
    app: Router,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Fixture {
    async fn new(state: Upstream) -> Self {
        let requests = state.requests.clone();
        let upstream = Router::new().fallback(mock_supabase).with_state(state);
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
        Self {
            app,
            requests,
            task,
        }
    }

    async fn send(&self, request: Request) -> Response {
        self.app.clone().oneshot(request).await.unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn post(path: &str, body: Value) -> Request {
    Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn authorized(method: Method, path: &str) -> Request {
    Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap()
}

async fn assert_error(response: Response, status: StatusCode, code: &str, message: &str) {
    assert_eq!(response.status(), status);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        response.headers()[header::X_CONTENT_TYPE_OPTIONS],
        "nosniff"
    );
    if status == StatusCode::TOO_MANY_REQUESTS {
        assert_eq!(response.headers()[header::RETRY_AFTER], "60");
    }
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 16384).await.unwrap()).unwrap();
    assert_eq!(body, json!({"code": code, "message": message}));
}

#[tokio::test]
async fn invalid_inputs_never_reach_supabase() {
    let fixture = Fixture::new(Upstream::default()).await;
    for (email, password) in [
        ("invalid".to_string(), "password".to_string()),
        (format!("{}@test", "a".repeat(250)), "password".into()),
        ("test@example.test".into(), String::new()),
        ("test@example.test".into(), "a".repeat(1025)),
    ] {
        assert_error(
            fixture
                .send(post(
                    "/api/auth/login",
                    json!({"email": email, "password": password}),
                ))
                .await,
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "请输入有效邮箱和密码。",
        )
        .await;
    }
    for token in [String::new(), "a".repeat(4097)] {
        assert_error(
            fixture
                .send(post("/api/auth/refresh", json!({"refresh_token": token})))
                .await,
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "登录已失效，请重新登录。",
        )
        .await;
    }
    assert!(fixture.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn malformed_sessions_are_rejected_before_loading_profiles() {
    let mut replies = vec!["not json".to_owned(), "{}".to_owned()];
    for (field, value) in [
        ("access_token", json!("")),
        ("refresh_token", json!("")),
        ("token_type", json!("Bearer")),
        ("expires_in", json!(0)),
        ("expires_in", json!(604801)),
    ] {
        let mut body = session();
        body[field] = value;
        replies.push(body.to_string());
    }
    for reply in replies {
        for (path, input) in [
            (
                "/api/auth/login",
                json!({"email": "test@example.test", "password": "password"}),
            ),
            ("/api/auth/refresh", json!({"refresh_token": "refresh"})),
        ] {
            let fixture = Fixture::new(Upstream {
                session: (StatusCode::OK, reply.clone()),
                ..Upstream::default()
            })
            .await;
            assert_error(
                fixture.send(post(path, input)).await,
                StatusCode::BAD_GATEWAY,
                "auth_unavailable",
                "认证服务暂时不可用，请稍后重试。",
            )
            .await;
            assert_eq!(fixture.requests.lock().unwrap().len(), 1);
        }
    }
}

#[tokio::test]
async fn invalid_identities_cannot_load_profiles() {
    for (field, value) in [("role", json!("anon")), ("email", Value::Null)] {
        let mut user = identity();
        user[field] = value;
        let mut login_session = session();
        login_session["user"] = user.clone();
        let fixture = Fixture::new(Upstream {
            session: (StatusCode::OK, login_session.to_string()),
            identity: (StatusCode::OK, user.to_string()),
            ..Upstream::default()
        })
        .await;
        for request in [
            post(
                "/api/auth/login",
                json!({"email": "test@example.test", "password": "password"}),
            ),
            authorized(Method::GET, "/api/auth/me"),
        ] {
            assert_error(
                fixture.send(request).await,
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "登录已失效，请重新登录。",
            )
            .await;
        }
        assert_eq!(fixture.requests.lock().unwrap().len(), 2);
    }
}

#[tokio::test]
async fn missing_or_unrelated_profiles_preserve_forbidden_error() {
    for profiles in [
        json!([]),
        json!([{
            "id": "00000000-0000-0000-0000-000000000001", "email": "other@example.test",
            "display_name": "其他用户", "created_at": "2026-11-29T00:00:00Z"
        }]),
    ] {
        let fixture = Fixture::new(Upstream {
            profiles: (StatusCode::OK, profiles.to_string()),
            ..Upstream::default()
        })
        .await;
        for request in [
            post(
                "/api/auth/login",
                json!({"email": "test@example.test", "password": "password"}),
            ),
            authorized(Method::GET, "/api/auth/me"),
        ] {
            assert_error(
                fixture.send(request).await,
                StatusCode::FORBIDDEN,
                "profile_missing",
                "用户资料尚未创建，请联系管理员。",
            )
            .await;
        }
        let requests = fixture.requests.lock().unwrap();
        for request in requests
            .iter()
            .filter(|request| request.uri.starts_with("/rest/"))
        {
            assert_eq!(request.method, Method::GET);
            assert_eq!(
                request.headers[header::AUTHORIZATION],
                format!("Bearer {TOKEN}")
            );
            assert!(request.uri.contains(&format!("id=eq.{USER_ID}")));
            assert!(
                request
                    .uri
                    .contains("select=id%2Cemail%2Cdisplay_name%2Ccreated_at")
            );
        }
    }
}

#[tokio::test]
async fn upstream_grant_statuses_keep_their_public_error_mapping() {
    for status in [
        StatusCode::BAD_REQUEST,
        StatusCode::UNAUTHORIZED,
        StatusCode::FORBIDDEN,
        StatusCode::UNPROCESSABLE_ENTITY,
        StatusCode::TOO_MANY_REQUESTS,
    ] {
        let fixture = Fixture::new(Upstream {
            session: (status, "internal details with secret credentials".into()),
            ..Upstream::default()
        })
        .await;
        for request in [
            post(
                "/api/auth/login",
                json!({"email": "test@example.test", "password": "password"}),
            ),
            post("/api/auth/refresh", json!({"refresh_token": "refresh"})),
        ] {
            let response = fixture.send(request).await;
            if status == StatusCode::TOO_MANY_REQUESTS {
                assert_error(
                    response,
                    status,
                    "rate_limited",
                    "请求过于频繁，请稍后重试。",
                )
                .await;
            } else {
                assert_error(
                    response,
                    StatusCode::UNAUTHORIZED,
                    "invalid_credentials",
                    "邮箱或密码不正确，或账号尚未完成验证。",
                )
                .await;
            }
        }
    }
}

#[tokio::test]
async fn upstream_failures_do_not_expose_details() {
    let failure = (
        StatusCode::SERVICE_UNAVAILABLE,
        "internal details with secret credentials".into(),
    );
    for state in [
        Upstream {
            session: failure.clone(),
            ..Upstream::default()
        },
        Upstream {
            profiles: failure.clone(),
            ..Upstream::default()
        },
        Upstream {
            profiles: (StatusCode::OK, "not json".into()),
            ..Upstream::default()
        },
    ] {
        let fixture = Fixture::new(state).await;
        assert_error(
            fixture
                .send(post(
                    "/api/auth/login",
                    json!({"email": "test@example.test", "password": "password"}),
                ))
                .await,
            StatusCode::BAD_GATEWAY,
            "auth_unavailable",
            "认证服务暂时不可用，请稍后重试。",
        )
        .await;
    }
    for reply in [failure, (StatusCode::OK, "not json".into())] {
        let fixture = Fixture::new(Upstream {
            identity: reply,
            ..Upstream::default()
        })
        .await;
        assert_error(
            fixture.send(authorized(Method::GET, "/api/auth/me")).await,
            StatusCode::BAD_GATEWAY,
            "auth_unavailable",
            "认证服务暂时不可用，请稍后重试。",
        )
        .await;
    }
}

#[tokio::test]
async fn logout_is_idempotent_for_revoked_sessions_but_reports_outages() {
    for status in [
        StatusCode::OK,
        StatusCode::NO_CONTENT,
        StatusCode::UNAUTHORIZED,
        StatusCode::FORBIDDEN,
        StatusCode::SERVICE_UNAVAILABLE,
    ] {
        let fixture = Fixture::new(Upstream {
            logout: status,
            ..Upstream::default()
        })
        .await;
        let response = fixture
            .send(authorized(Method::POST, "/api/auth/logout"))
            .await;
        if status == StatusCode::SERVICE_UNAVAILABLE {
            assert_error(
                response,
                StatusCode::BAD_GATEWAY,
                "auth_unavailable",
                "认证服务暂时不可用，请稍后重试。",
            )
            .await;
        } else {
            assert_eq!(response.status(), StatusCode::NO_CONTENT);
            assert!(
                to_bytes(response.into_body(), 16384)
                    .await
                    .unwrap()
                    .is_empty()
            );
        }
        let requests = fixture.requests.lock().unwrap();
        assert_eq!(requests[0].uri, "/auth/v1/logout?scope=local");
        assert_eq!(requests[0].method, Method::POST);
        assert_eq!(
            requests[0].headers[header::AUTHORIZATION],
            format!("Bearer {TOKEN}")
        );
    }
}

#[tokio::test]
async fn login_and_refresh_share_the_socket_peer_limit() {
    let fixture = Fixture::new(Upstream::default()).await;
    let peer: SocketAddr = "192.0.2.1:12345".parse().unwrap();
    for attempt in 0..11 {
        let mut request = if attempt % 2 == 0 {
            post(
                "/api/auth/login",
                json!({"email": " test@example.test ", "password": " password "}),
            )
        } else {
            post("/api/auth/refresh", json!({"refresh_token": "refresh"}))
        };
        request.extensions_mut().insert(ConnectInfo(peer));
        request.headers_mut().insert(
            "x-forwarded-for",
            format!("198.51.100.{attempt}").parse().unwrap(),
        );
        let response = fixture.send(request).await;
        if attempt < 10 {
            assert_eq!(response.status(), StatusCode::OK);
        } else {
            assert_error(
                response,
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                "请求过于频繁，请一分钟后重试。",
            )
            .await;
        }
    }
    // The blocked request never reaches Supabase (each successful grant also fetches a profile).
    assert_eq!(fixture.requests.lock().unwrap().len(), 20);
    {
        let requests = fixture.requests.lock().unwrap();
        assert_eq!(requests[0].body["email"], "test@example.test");
        assert_eq!(requests[0].body["password"], " password ");
        assert_eq!(requests[0].uri, "/auth/v1/token?grant_type=password");
        assert_eq!(requests[2].uri, "/auth/v1/token?grant_type=refresh_token");
    }
    let mut request = post("/api/auth/refresh", json!({"refresh_token": "refresh"}));
    request.extensions_mut().insert(ConnectInfo(
        "192.0.2.2:12345".parse::<SocketAddr>().unwrap(),
    ));
    assert_eq!(fixture.send(request).await.status(), StatusCode::OK);
    let mut request = authorized(Method::GET, "/api/auth/me");
    request.extensions_mut().insert(ConnectInfo(peer));
    assert_eq!(fixture.send(request).await.status(), StatusCode::OK);
    assert_eq!(
        fixture
            .send(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap()
            )
            .await
            .status(),
        StatusCode::OK
    );
}
