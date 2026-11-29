use agent_server::{Config, build_router};
use std::{net::SocketAddr, process::ExitCode};

#[tokio::main]
async fn main() -> ExitCode {
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("服务器配置无效：{error}");
            return ExitCode::FAILURE;
        }
    };
    let bind = config.bind;
    let app = match build_router(config) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("服务器初始化失败：{error}");
            return ExitCode::FAILURE;
        }
    };
    let listener = match tokio::net::TcpListener::bind(bind).await {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("无法监听 {bind}：{error}");
            return ExitCode::FAILURE;
        }
    };
    println!("Agent 登录服务已启动：http://{bind}");
    match axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("服务器运行失败：{error}");
            ExitCode::FAILURE
        }
    }
}
