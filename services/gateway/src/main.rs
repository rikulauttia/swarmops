use anyhow::Result;
use async_nats::jetstream::{self, consumer::PullConsumer};
use axum::{
    extract::State,
    response::{sse::Event, IntoResponse, Sse},
    routing::{get, post},
    Json, Router,
};
use futures::stream::Stream;
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use prost::Message as ProstMessage;
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::env;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;
use tokio_stream::StreamExt as _;
use tonic::{Request, Response, Status};
use tracing::{error, info, warn};

pub mod proto {
    tonic::include_proto!("aegismesh.telemetry");
}

use proto::{
    gateway_server::{Gateway as GatewayTrait, GatewayServer},
    Position, Task, TaskResponse,
};

#[derive(Clone)]
struct AppState {
    jetstream: jetstream::Context,
    position_tx: broadcast::Sender<Position>,
    metrics: PrometheusHandle,
}

struct GatewayService {
    state: Arc<AppState>,
}

#[tonic::async_trait]
impl GatewayTrait for GatewayService {
    async fn send_task(&self, request: Request<Task>) -> Result<Response<TaskResponse>, Status> {
        let task = request.into_inner();
        info!("Received task: {:?}", task);

        let mut buf = Vec::new();
        task.encode(&mut buf)
            .map_err(|e| Status::internal(e.to_string()))?;

        match self
            .state
            .jetstream
            .publish("c2.task", buf.into())
            .await
        {
            Ok(_) => {
                metrics::counter!("gateway_tasks_sent_total").increment(1);
                Ok(Response::new(TaskResponse {
                    task_id: task.task_id,
                    accepted: true,
                    message: "Task queued".to_string(),
                }))
            }
            Err(e) => {
                error!("Failed to publish task: {}", e);
                Err(Status::internal("Failed to queue task"))
            }
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .json()
        .init();

    info!("Starting AegisMesh Gateway");

    let nats_url = env::var("NATS_URL").unwrap_or_else(|_| "nats://localhost:4222".into());
    let nats_user = env::var("NATS_USER").unwrap_or_else(|_| "aegismesh".into());
    let nats_pass = env::var("NATS_PASS").unwrap_or_else(|_| "aegismesh".into());

    let metrics_handle = PrometheusBuilder::new()
        .install_recorder()
        .expect("failed to install Prometheus recorder");

    let client = connect_nats_with_retry(&nats_url, &nats_user, &nats_pass).await?;
    let jetstream = jetstream::new(client);

    ensure_streams(&jetstream).await?;
    info!("Connected to NATS JetStream");

    let (position_tx, _) = broadcast::channel::<Position>(1000);

    let state = Arc::new(AppState {
        jetstream: jetstream.clone(),
        position_tx: position_tx.clone(),
        metrics: metrics_handle.clone(),
    });

    {
        let js = jetstream.clone();
        let tx = position_tx.clone();
        tokio::spawn(async move {
            if let Err(e) = consume_positions(js, tx).await {
                error!("position consumer crashed: {e:#}");
            }
        });
    }

    let app = Router::new()
        .route("/metrics", get(metrics_handler))
        .route("/sse/position", get(sse_position_handler))
        .route("/api/task", post(rest_task_handler))
        .with_state(state.clone());

    let http_addr = SocketAddr::from(([0, 0, 0, 0], 8080));
    info!("HTTP server listening on {}", http_addr);

    let grpc_addr = SocketAddr::from(([0, 0, 0, 0], 9090));
    info!("gRPC server listening on {}", grpc_addr);

    let grpc_service = GatewayService { state: state.clone() };
    tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(GatewayServer::new(grpc_service))
            .serve(grpc_addr)
            .await
            .unwrap();
    });

    axum::Server::bind(&http_addr)
        .serve(app.into_make_service())
        .await?;

    Ok(())
}

async fn connect_nats_with_retry(
    url: &str,
    user: &str,
    pass: &str,
) -> Result<async_nats::Client> {
    let mut backoff = Duration::from_secs(1);
    loop {
        match async_nats::ConnectOptions::new()
            .user_and_password(user.into(), pass.into())
            .connect(url)
            .await
        {
            Ok(client) => return Ok(client),
            Err(e) => {
                warn!("NATS connect failed: {e}, retrying in {backoff:?}");
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(30));
            }
        }
    }
}

async fn ensure_streams(jetstream: &jetstream::Context) -> Result<()> {
    if jetstream.get_stream("TELEMETRY").await.is_err() {
        info!("Creating TELEMETRY stream");
        jetstream
            .create_stream(jetstream::stream::Config {
                name: "TELEMETRY".to_string(),
                subjects: vec!["telemetry.>".to_string()],
                max_messages: 100_000,
                max_age: Duration::from_secs(3600),
                ..Default::default()
            })
            .await?;
    }

    if jetstream.get_stream("C2").await.is_err() {
        info!("Creating C2 stream");
        jetstream
            .create_stream(jetstream::stream::Config {
                name: "C2".to_string(),
                subjects: vec!["c2.>".to_string()],
                max_messages: 10_000,
                max_age: Duration::from_secs(3600),
                ..Default::default()
            })
            .await?;
    }

    Ok(())
}

async fn consume_positions(
    jetstream: jetstream::Context,
    tx: broadcast::Sender<Position>,
) -> Result<()> {
    loop {
        match setup_consumer(&jetstream).await {
            Ok(consumer) => {
                info!("Position consumer ready");
                if let Err(e) = consume_loop(&consumer, &tx).await {
                    error!("Consumer loop error: {e:#}");
                }
            }
            Err(e) => {
                error!("Failed to setup consumer: {e:#}");
            }
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

async fn setup_consumer(jetstream: &jetstream::Context) -> Result<PullConsumer> {
    let stream = jetstream.get_stream("TELEMETRY").await?;

    let consumer = stream
        .create_consumer(jetstream::consumer::pull::Config {
            durable_name: Some("gateway-position".to_string()),
            filter_subject: "telemetry.position".to_string(),
            ..Default::default()
        })
        .await?;

    Ok(consumer)
}

async fn consume_loop(
    consumer: &PullConsumer,
    tx: &broadcast::Sender<Position>,
) -> Result<()> {
    let mut messages = consumer.messages().await?;

    while let Some(msg) = messages.next().await {
        match msg {
            Ok(msg) => {
                match Position::decode(&msg.payload[..]) {
                    Ok(position) => {
                        metrics::counter!("gateway_positions_received_total").increment(1);
                        let _ = tx.send(position);
                        let _ = msg.ack().await;
                    }
                    Err(e) => {
                        error!("Failed to decode position: {e}");
                    }
                }
            }
            Err(e) => {
                error!("Message error: {e}");
            }
        }
    }

    Ok(())
}

async fn sse_position_handler(
    State(state): State<Arc<AppState>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let mut rx = state.position_tx.subscribe();

    let stream = async_stream::stream! {
        loop {
            match rx.recv().await {
                Ok(position) => {
                    #[derive(Serialize)]
                    struct PositionJson {
                        unit_id: String,
                        ts_unix_ms: i64,
                        lat: f64,
                        lon: f64,
                        alt_m: f32,
                        speed_mps: f32,
                        heading_deg: f32,
                    }

                    let pos_json = PositionJson {
                        unit_id: position.unit_id,
                        ts_unix_ms: position.ts_unix_ms,
                        lat: position.lat,
                        lon: position.lon,
                        alt_m: position.alt_m,
                        speed_mps: position.speed_mps,
                        heading_deg: position.heading_deg,
                    };

                    if let Ok(json) = serde_json::to_string(&pos_json) {
                        yield Ok(Event::default().data(json));
                    }
                }
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    warn!("SSE client lagged {} messages", n);
                }
                Err(_) => break,
            }
        }
    };

    Sse::new(stream).keep_alive(
        axum::response::sse::KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keep-alive"),
    )
}

#[derive(Deserialize)]
struct RestTask {
    unit_id: String,
    #[serde(rename = "type")]
    task_type: String,
    params: std::collections::HashMap<String, String>,
}

#[derive(Serialize)]
struct TaskResponseJson {
    task_id: String,
    accepted: bool,
    message: String,
}

async fn rest_task_handler(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<RestTask>,
) -> impl IntoResponse {
    let task = Task {
        task_id: uuid::Uuid::new_v4().to_string(),
        unit_id: payload.unit_id,
        r#type: payload.task_type,
        params: payload.params,
    };

    let task_id = task.task_id.clone();

    let mut buf = Vec::new();
    if let Err(e) = task.encode(&mut buf) {
        return (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() }))
        ).into_response();
    }

    if let Err(e) = state.jetstream.publish("c2.task", buf.into()).await {
        return (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": format!("publish failed: {e}") }))
        ).into_response();
    }

    metrics::counter!("gateway_tasks_sent_total").increment(1);

    Json(TaskResponseJson {
        task_id,
        accepted: true,
        message: "Task queued".to_string(),
    }).into_response()
}

async fn metrics_handler(State(state): State<Arc<AppState>>) -> String {
    state.metrics.render()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_task_protobuf() {
        let task = Task {
            task_id: "test-123".into(),
            unit_id: "UAV-01".into(),
            r#type: "goto".into(),
            params: std::collections::HashMap::from([
                ("lat".into(), "60.45".into()),
                ("lon".into(), "22.26".into()),
            ]),
        };

        let mut buf = Vec::new();
        task.encode(&mut buf).unwrap();
        let decoded = Task::decode(&buf[..]).unwrap();

        assert_eq!(decoded.task_id, "test-123");
        assert_eq!(decoded.params.get("lat").unwrap(), "60.45");
    }
}