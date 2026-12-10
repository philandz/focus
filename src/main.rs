use std::{net::SocketAddr, sync::Arc};

use axum::{routing::get, Json, Router};
use focus::config::FocusConfig;
use focus::handler::FocusHandler;
use focus::manager::biz::FocusBiz;
use focus::manager::client::IdentityClient;
use focus::manager::repository::FocusRepository;
use focus::pb::service::focus::focus_service_server::FocusServiceServer;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    let rust_log = std::env::var("RUST_LOG").ok();
    philand_logging::init("focus", rust_log.as_deref().or(Some("focus=debug")));
    let app_info = philand_application::from_env_with_prefix("FOCUS_APP");
    tracing::info!("starting {}", app_info.user_agent());

    let config = FocusConfig::from_env()?;
    let repo = FocusRepository::new(&config.database_url)
        .await
        .map_err(|e| anyhow::anyhow!("Failed to init repository: {e}"))?;
    let identity = Arc::new(IdentityClient::connect_lazy(&config.identity_grpc_url)?);
    let city = matches!(
        std::env::var("FEATURE_FOCUS_CITY")
            .unwrap_or_default()
            .trim(),
        "1" | "true"
    );
    tracing::info!("Focus City {}", if city { "on" } else { "off" });
    let biz = Arc::new(FocusBiz::new(repo, identity).with_city(city));

    let grpc_addr: SocketAddr = format!("{}:{}", config.grpc_host, config.grpc_port).parse()?;
    let grpc_server = tonic::transport::Server::builder()
        .add_service(FocusServiceServer::new(FocusHandler::new(biz)))
        .serve(grpc_addr);
    tracing::info!("gRPC server listening on {}", grpc_addr);

    let http_addr: SocketAddr = format!("{}:{}", config.http_host, config.http_port).parse()?;
    let http_app = Router::new().route("/health", get(health_check));
    let http_listener = tokio::net::TcpListener::bind(http_addr).await?;
    tracing::info!("HTTP server listening on {}", http_addr);

    tokio::select! {
        res = grpc_server => { if let Err(e) = res { tracing::error!("gRPC error: {}", e); } }
        res = axum::serve(http_listener, http_app) => { if let Err(e) = res { tracing::error!("HTTP error: {}", e); } }
    }
    Ok(())
}

async fn health_check() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok", "service": "focus" }))
}
