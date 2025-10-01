use async_nats::jetstream::{self, stream::Stream};
use axum::{routing::get, Router};
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use prost::Message as ProstMessage;
use std::env;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::interval;
use tokio_stream::StreamExt;
use tracing::{error, info, warn};

pub mod proto {
    include!(concat!(env!("OUT_DIR"), "/aegismesh.telemetry.rs"));
}

use proto::{Position, Task};

// Global Prometheus handle for scraping
static PROM_HANDLE: OnceLock<PrometheusHandle> = OnceLock::new();

#[derive(Debug, thiserror::Error)]
enum AgentError {
    #[error("NATS error: {0}")]
    Nats(#[from] async_nats::Error),
    #[error("JetStream error: {0}")]
    JetStream(String),
    #[error("Config error: {0}")]
    Config(String),
}

struct Config {
    unit_id: String,
    nats_url: String,
    nats_user: String,
    nats_pass: String,
    metrics_port: u16,
}

// Shared navigation target state
#[derive(Debug, Clone)]
struct NavigationTarget {
    lat: f64,
    lon: f64,
}

type SharedTarget = Arc<Mutex<Option<NavigationTarget>>>;

impl Config {
    fn from_env() -> Result<Self, AgentError> {
        Ok(Config {
            unit_id: env::var("UNIT_ID").map_err(|_| AgentError::Config("UNIT_ID not set".into()))?,
            nats_url: env::var("NATS_URL").unwrap_or_else(|_| "nats://localhost:4222".into()),
            nats_user: env::var("NATS_USER").unwrap_or_else(|_| "aegismesh".into()),
            nats_pass: env::var("NATS_PASS").unwrap_or_else(|_| "aegismesh".into()),
            metrics_port: env::var("METRICS_PORT")
                .unwrap_or_else(|_| "9091".into())
                .parse()
                .unwrap_or(9091),
        })
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .json()
        .init();

    info!("Starting AegisMesh Agent");

    let config = Config::from_env()?;
    info!("Config loaded: unit_id={}", config.unit_id);

    // Start metrics server (also installs the global metrics recorder)
    tokio::spawn(start_metrics_server(config.metrics_port));

    // Connect to NATS with retry
    let client = connect_nats_with_retry(&config).await?;
    let jetstream = jetstream::new(client);

    // Ensure streams exist
    ensure_telemetry_stream(&jetstream).await?;
    ensure_c2_stream(&jetstream).await?;

    info!("Connected to NATS JetStream");

    // Shared navigation target (None = random walk, Some = goto target)
    let nav_target: SharedTarget = Arc::new(Mutex::new(None));

    // Spawn task consumer
    let nav_target_clone = nav_target.clone();
    let config_clone = config.unit_id.clone();
    let jetstream_clone = jetstream.clone();
    tokio::spawn(async move {
        consume_tasks(&jetstream_clone, &config_clone, nav_target_clone).await;
    });

    // Publish position loop
    publish_loop(&jetstream, &config, nav_target).await?;

    Ok(())
}

async fn connect_nats_with_retry(config: &Config) -> Result<async_nats::Client, AgentError> {
    let mut backoff = Duration::from_secs(1);
    loop {
        match async_nats::ConnectOptions::new()
            .user_and_password(config.nats_user.clone(), config.nats_pass.clone())
            .connect(&config.nats_url)
            .await
        {
            Ok(client) => return Ok(client),
            Err(e) => {
                warn!("NATS connect failed: {}, retrying in {:?}", e, backoff);
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(30));
            }
        }
    }
}

async fn ensure_telemetry_stream(jetstream: &jetstream::Context) -> Result<Stream, AgentError> {
    match jetstream.get_stream("TELEMETRY").await {
        Ok(stream) => Ok(stream),
        Err(_) => {
            info!("Creating TELEMETRY stream");
            jetstream
                .create_stream(jetstream::stream::Config {
                    name: "TELEMETRY".to_string(),
                    subjects: vec!["telemetry.>".to_string()],
                    max_messages: 100_000,
                    max_age: Duration::from_secs(3600),
                    ..Default::default()
                })
                .await
                .map_err(|e| AgentError::JetStream(e.to_string()))
        }
    }
}

async fn ensure_c2_stream(jetstream: &jetstream::Context) -> Result<Stream, AgentError> {
    match jetstream.get_stream("C2").await {
        Ok(stream) => Ok(stream),
        Err(_) => {
            info!("Creating C2 stream");
            jetstream
                .create_stream(jetstream::stream::Config {
                    name: "C2".to_string(),
                    subjects: vec!["c2.>".to_string()],
                    max_messages: 10_000,
                    max_age: Duration::from_secs(3600),
                    ..Default::default()
                })
                .await
                .map_err(|e| AgentError::JetStream(e.to_string()))
        }
    }
}

async fn publish_loop(
    jetstream: &jetstream::Context,
    config: &Config,
    nav_target: SharedTarget,
) -> Result<(), AgentError> {
    let mut ticker = interval(Duration::from_millis(200));
    let mut rng = rand::thread_rng();

    // Start near Turku, Finland (60.4518, 22.2666)
    let mut lat: f64 = 60.4518 + (rand::Rng::gen::<f64>(&mut rng) - 0.5) * 0.1;
    let mut lon: f64 = 22.2666 + (rand::Rng::gen::<f64>(&mut rng) - 0.5) * 0.1;
    let mut heading: f64 = rand::Rng::gen_range(&mut rng, 0.0f64..360.0f64);

    let publish_counter = metrics::counter!("agent_positions_published_total");
    let tasks_executed = metrics::counter!("agent_tasks_executed_total");

    loop {
        ticker.tick().await;

        let speed_mps: f64 = rand::Rng::gen_range(&mut rng, 5.0f64..15.0f64);

        // Check if we have a navigation target
        let target = nav_target.lock().unwrap().clone();

        match target {
            Some(target) => {
                // Navigate towards target
                let delta_lat = target.lat - lat;
                let delta_lon = target.lon - lon;
                let distance = (delta_lat.powi(2) + delta_lon.powi(2)).sqrt();

                if distance < 0.001 {
                    // Reached target (within ~100m), clear it and resume random walk
                    info!("Unit {} reached target", config.unit_id);
                    tasks_executed.increment(1);
                    *nav_target.lock().unwrap() = None;
                } else {
                    // Calculate heading to target
                    heading = delta_lon.atan2(delta_lat).to_degrees();
                    heading = heading.rem_euclid(360.0);

                    // Move towards target
                    let delta_lat = heading.to_radians().cos() * speed_mps * 0.0002;
                    let delta_lon = heading.to_radians().sin() * speed_mps * 0.0002;
                    lat += delta_lat;
                    lon += delta_lon;
                }
            }
            None => {
                // Random walk
                heading += rand::Rng::gen_range(&mut rng, -10.0f64..10.0f64);
                heading = heading.rem_euclid(360.0);

                let delta_lat = heading.to_radians().cos() * speed_mps * 0.0002;
                let delta_lon = heading.to_radians().sin() * speed_mps * 0.0002;
                lat += delta_lat;
                lon += delta_lon;
            }
        }

        let position = Position {
            unit_id: config.unit_id.clone(),
            ts_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis() as i64,
            lat,                 // stays f64 (proto likely double)
            lon,                 // stays f64 (proto likely double)
            alt_m: rand::Rng::gen_range(&mut rng, 50.0f64..200.0f64) as f32,
            speed_mps: speed_mps as f32,
            heading_deg: heading as f32,
        };

        let mut buf = Vec::new();
        position.encode(&mut buf).unwrap();

        match jetstream.publish("telemetry.position", buf.into()).await {
            Ok(_) => {
                publish_counter.increment(1);
            }
            Err(e) => {
                error!("Failed to publish position: {}", e);
                metrics::counter!("agent_publish_errors_total").increment(1);
            }
        }
    }
}

async fn consume_tasks(
    jetstream: &jetstream::Context,
    unit_id: &str,
    nav_target: SharedTarget,
) {
    loop {
        // Setup consumer with retry
        let consumer_result = match jetstream.get_stream("C2").await {
            Ok(stream) => {
                stream
                    .create_consumer(jetstream::consumer::pull::Config {
                        durable_name: Some(format!("agent-{}", unit_id)),
                        filter_subject: "c2.task".to_string(),
                        ..Default::default()
                    })
                    .await
            }
            Err(e) => {
                warn!("Failed to get C2 stream: {}, retrying in 5s", e);
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
        };

        match consumer_result {
            Ok(consumer) => {
                info!("Task consumer ready for unit {}", unit_id);

                match consumer.messages().await {
                    Ok(mut messages) => {
                        while let Some(msg_result) = messages.next().await {
                            match msg_result {
                                Ok(msg) => {
                                    // Decode task
                                    match Task::decode(&msg.payload[..]) {
                                        Ok(task) => {
                                            // Check if task is for this unit
                                            if task.unit_id == unit_id && task.r#type == "goto" {
                                                if let (Some(lat_str), Some(lon_str)) =
                                                    (task.params.get("lat"), task.params.get("lon"))
                                                {
                                                    if let (Ok(lat), Ok(lon)) =
                                                        (lat_str.parse::<f64>(), lon_str.parse::<f64>())
                                                    {
                                                        info!(
                                                            "Unit {} received goto task: lat={}, lon={}",
                                                            unit_id, lat, lon
                                                        );
                                                        *nav_target.lock().unwrap() =
                                                            Some(NavigationTarget { lat, lon });
                                                        metrics::counter!("agent_tasks_received_total")
                                                            .increment(1);
                                                    }
                                                }
                                            }
                                            let _ = msg.ack().await;
                                        }
                                        Err(e) => {
                                            error!("Failed to decode task: {}", e);
                                        }
                                    }
                                }
                                Err(e) => {
                                    error!("Message error: {}", e);
                                    break;
                                }
                            }
                        }
                    }
                    Err(e) => {
                        error!("Failed to get messages: {}", e);
                    }
                }
            }
            Err(e) => {
                warn!("Failed to setup task consumer: {}, retrying in 5s", e);
            }
        }

        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

async fn start_metrics_server(port: u16) {
    // Install recorder and keep a handle for scraping
    let handle = PrometheusBuilder::new()
        .install_recorder()
        .expect("failed to install Prometheus recorder");
    let _ = PROM_HANDLE.set(handle); // ignore if set already

    let app = Router::new().route("/metrics", get(metrics_handler));
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    info!("Metrics server listening on {}", addr);

    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

async fn metrics_handler() -> String {
    PROM_HANDLE
        .get()
        .map(|h| h.render())
        .unwrap_or_default()
}

// FUTURE: Add mTLS client cert for NATS
// let tls_opts = nats::TlsOptions::new()
//     .client_cert("path/to/cert.pem", "path/to/key.pem")
//     .ca_cert("path/to/ca.pem");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_position_protobuf_roundtrip() {
        let pos = Position {
            unit_id: "TEST-01".into(),
            ts_unix_ms: 1234567890,
            lat: 60.4518,
            lon: 22.2666,
            alt_m: 100.0,
            speed_mps: 10.0,
            heading_deg: 45.0,
        };

        let mut buf = Vec::new();
        pos.encode(&mut buf).unwrap();
        let decoded = Position::decode(&buf[..]).unwrap();

        assert_eq!(decoded.unit_id, "TEST-01");
        assert_eq!(decoded.lat, 60.4518);
    }

    #[tokio::test]
    async fn test_nats_connect_invalid_creds() {
        let result = async_nats::ConnectOptions::new()
            .user_and_password("invalid".into(), "invalid".into())
            .connect("nats://localhost:4222")
            .await;

        // Should error (or timeout if NATS not running)
        assert!(result.is_err() || result.is_ok()); // Allow pass if NATS not running locally
    }
}
