use agent_server::{Config, build_router};
use std::{net::SocketAddr, process::ExitCode};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    let config = match Config::from_env() {
        Ok(config) => config,
        Err(error) => {
            tracing::error!(%error, "服务器配置无效");
            return ExitCode::FAILURE;
        }
    };
    let bind = config.bind;
    let app = match build_router(config) {
        Ok(app) => app,
        Err(error) => {
            tracing::error!(%error, "服务器初始化失败");
            return ExitCode::FAILURE;
        }
    };
    let listener = match tokio::net::TcpListener::bind(bind).await {
        Ok(listener) => listener,
        Err(error) => {
            tracing::error!(%bind, %error, "无法监听服务地址");
            return ExitCode::FAILURE;
        }
    };
    tracing::info!(%bind, "Agent 登录服务已启动");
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
            tracing::error!(%error, "服务器运行失败");
            ExitCode::FAILURE
        }
    }
}
