//! Small HTTP/JSON control API for the FORGE master.
//! This intentionally uses Tokio only, avoiding an additional web-framework dependency.

use std::{collections::HashMap, error::Error, net::SocketAddr, sync::Arc};

use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Mutex,
};

use crate::{
    hardware,
    network,
    protocol::{TaskRequest, TaskResponse},
    registry::DeviceRegistry,
};

const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_TRACKED_TASKS: usize = 1_000;

type SharedRegistry = Arc<Mutex<DeviceRegistry>>;
type SharedTasks = Arc<Mutex<HashMap<u64, ApiTask>>>;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum TaskState {
    Pending,
    /// The task has been dispatched to a worker and is awaiting its response.
    Running { worker: String },
    Completed { result: TaskResponse },
    Failed { error: String },
}

#[derive(Debug, Clone, Serialize)]
struct ApiTask {
    task_id: u64,
    state: TaskState,
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    status: &'static str,
    registered_workers: usize,
}

#[derive(Debug, Serialize)]
struct MetricsResponse {
    sampled_at_unix_ms: u128,
    master_hardware: hardware::HardwareInfo,
    registered_workers: Vec<crate::protocol::WorkerRegistration>,
}

#[derive(Debug, Deserialize)]
struct HttpRequest {
    method: String,
    path: String,
    body: Vec<u8>,
    authorization: Option<String>,
}

pub async fn run_api_server(
    bind_address: &str,
    registry: SharedRegistry,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let socket_address: SocketAddr = bind_address.parse()
        .map_err(|_| "FORGE_API_BIND must be a valid IP:port socket address")?;
    let api_token = std::env::var("FORGE_API_TOKEN")
        .ok()
        .filter(|token| !token.trim().is_empty());

    // A non-loopback listener is reachable by other devices. Never expose
    // task submission and cluster data over the LAN without a bearer token.
    if !socket_address.ip().is_loopback() && api_token.is_none() {
        return Err(
            "Refusing to expose the FORGE API beyond localhost without FORGE_API_TOKEN".into()
        );
    }

    let listener = TcpListener::bind(socket_address).await?;
    let tasks: SharedTasks = Arc::new(Mutex::new(HashMap::new()));
    println!("FORGE HTTP API listening at: http://{socket_address}");
    println!("API authentication: {}", if api_token.is_some() { "bearer token required" } else { "localhost only" });
    println!("API routes: GET /api/health, GET /api/workers, GET /api/metrics");
    println!("           POST /api/tasks, GET /api/tasks/<task_id>");

    loop {
        let (stream, peer) = listener.accept().await?;
        let registry = Arc::clone(&registry);
        let tasks = Arc::clone(&tasks);
        let api_token = api_token.clone();
        tokio::spawn(async move {
            if let Err(error) = handle_http(stream, registry, tasks, api_token).await {
                eprintln!("HTTP API request from {peer} failed: {error}");
            }
        });
    }
}

async fn handle_http(
    mut stream: TcpStream,
    registry: SharedRegistry,
    tasks: SharedTasks,
    api_token: Option<String>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let request = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        read_http_request(&mut stream),
    ).await??;

    if let Some(expected_token) = api_token.as_deref() {
        let expected_header = format!("Bearer {expected_token}");
        if request.authorization.as_deref() != Some(expected_header.as_str()) {
            return write_json(
                &mut stream,
                401,
                &serde_json::json!({"error": "missing or invalid bearer token"}),
            ).await;
        }
    }

    let (status, payload) = match (request.method.as_str(), request.path.as_str()) {
        ("OPTIONS", _) => (204, Vec::new()),
        ("GET", "/api/health") => {
            let count = registry.lock().await.count();
            (200, serde_json::to_vec(&HealthResponse {
                status: "ok", registered_workers: count,
            })?)
        }
        ("GET", "/api/workers") => {
            let workers = registry.lock().await.get_all();
            (200, serde_json::to_vec(&workers)?)
        }
        ("GET", "/api/tasks") => {
            let mut task_list: Vec<ApiTask> = tasks.lock().await.values().cloned().collect();
            task_list.sort_by_key(|task| task.task_id);
            (200, serde_json::to_vec(&task_list)?)
        }
        ("GET", "/api/metrics") => {
            let workers = registry.lock().await.get_all();
            let response = MetricsResponse {
                sampled_at_unix_ms: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?.as_millis(),
                master_hardware: hardware::detect_hardware(),
                registered_workers: workers,
            };
            (200, serde_json::to_vec(&response)?)
        }
        ("POST", "/api/tasks") => {
            let task: TaskRequest = match serde_json::from_slice(&request.body) {
                Ok(task) => task,
                Err(error) => return write_json(&mut stream, 400, &serde_json::json!({"error": error.to_string()})).await,
            };
            let task_id = task.task_id;
            {
                let mut store = tasks.lock().await;
                if store.contains_key(&task_id) {
                    return write_json(&mut stream, 409, &serde_json::json!({"error": "task_id already exists"})).await;
                }
                if store.len() >= MAX_TRACKED_TASKS {
                    return write_json(&mut stream, 429, &serde_json::json!({"error": "task history is full; restart the master to clear in-memory history"})).await;
                }
                store.insert(task_id, ApiTask { task_id, state: TaskState::Pending });
            }

            let worker_list = registry.lock().await.get_all();
            if worker_list.is_empty() {
                tasks.lock().await.insert(task_id, ApiTask {
                    task_id, state: TaskState::Failed { error: "No workers are registered".into() },
                });
            } else {
                let mut worker_list = worker_list;
                worker_list.sort_by_key(|worker| std::cmp::Reverse(
                    (worker.benchmark_score.max(1) as u128)
                        * (worker.hardware.logical_cores.max(1) as u128)
                ));
                let task_store = Arc::clone(&tasks);
                tokio::spawn(async move {
                    let mut last_error = "No worker accepted the task".to_string();
                    let mut completed = None;
                    for worker in worker_list {
                        let address = worker.task_address;

                        // Expose the currently attempted worker to API clients.
                        // Update this on each retry so clients never see a stale assignment.
                        task_store.lock().await.insert(task_id, ApiTask {
                            task_id,
                            state: TaskState::Running { worker: address.clone() },
                        });

                        let attempt = tokio::time::timeout(
                            std::time::Duration::from_secs(20),
                            network::send_task(&address, task.clone()),
                        ).await;
                        match attempt {
                            Ok(Ok(result)) => {
                                completed = Some(result);
                                break;
                            }
                            Ok(Err(error)) => {
                                last_error = format!("{address}: {error}");
                                eprintln!("API task {task_id} failed on {address}: {error}; trying another worker");
                            }
                            Err(_) => {
                                last_error = format!("{address}: task timed out after 20 seconds");
                                eprintln!("API task {task_id} timed out on {address}; trying another worker");
                            }
                        }
                    }
                    let state = match completed {
                        Some(result) => TaskState::Completed { result },
                        None => TaskState::Failed { error: last_error },
                    };
                    task_store.lock().await.insert(task_id, ApiTask { task_id, state });
                });
            }
            return write_json(&mut stream, 202, &serde_json::json!({
                "task_id": task_id,
                "status": "accepted",
                "result_url": format!("/api/tasks/{task_id}"),
            })).await;
        }
        ("GET", path) if path.starts_with("/api/tasks/") => {
            let id_text = &path["/api/tasks/".len()..];
            match id_text.parse::<u64>() {
                Ok(task_id) => match tasks.lock().await.get(&task_id).cloned() {
                    Some(task) => (200, serde_json::to_vec(&task)?),
                    None => (404, serde_json::to_vec(&serde_json::json!({"error": "task not found"}))?),
                },
                Err(_) => (400, serde_json::to_vec(&serde_json::json!({"error": "invalid task ID"}))?),
            }
        }
        _ => (404, serde_json::to_vec(&serde_json::json!({
            "error": "route not found",
            "routes": ["GET /api/health", "GET /api/workers", "GET /api/metrics", "GET /api/tasks", "POST /api/tasks", "GET /api/tasks/<task_id>"],
        }))?),
    };

    write_raw_json(&mut stream, status, &payload).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_task_state_exposes_the_current_worker() {
        let state = TaskState::Running {
            worker: "192.0.2.10:7878".into(),
        };
        let value = serde_json::to_value(state).unwrap();

        assert_eq!(value["status"], "running");
        assert_eq!(value["worker"], "192.0.2.10:7878");
    }

    #[test]
    fn pending_task_state_keeps_a_simple_status_shape() {
        let value = serde_json::to_value(TaskState::Pending).unwrap();
        assert_eq!(value["status"], "pending");
    }
}

async fn read_http_request(stream: &mut TcpStream) -> Result<HttpRequest, Box<dyn Error + Send + Sync>> {
    let mut header = Vec::new();
    let mut byte = [0_u8; 1];
    while header.len() < 16 * 1024 {
        if stream.read_exact(&mut byte).await.is_err() { break; }
        header.push(byte[0]);
        if header.ends_with(b"\r\n\r\n") { break; }
    }
    if !header.ends_with(b"\r\n\r\n") {
        return Err("Invalid or oversized HTTP headers".into());
    }
    let header_text = std::str::from_utf8(&header)?;
    let mut lines = header_text.split("\r\n");
    let mut request_line = lines.next().ok_or("Missing HTTP request line")?.split_whitespace();
    let method = request_line.next().ok_or("Missing HTTP method")?.to_string();
    let path = request_line.next().ok_or("Missing HTTP path")?.to_string();
    let mut content_length = 0_usize;
    let mut authorization = None;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse::<usize>()?;
            } else if name.eq_ignore_ascii_case("authorization") {
                authorization = Some(value.trim().to_string());
            }
        }
    }
    if content_length > MAX_BODY_BYTES { return Err("HTTP request body exceeds 64 KiB limit".into()); }
    let mut body = vec![0_u8; content_length];
    if content_length > 0 { stream.read_exact(&mut body).await?; }
    Ok(HttpRequest { method, path, body, authorization })
}

async fn write_json(
    stream: &mut TcpStream,
    status: u16,
    value: &serde_json::Value,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let payload = serde_json::to_vec(value)?;
    write_raw_json(stream, status, &payload).await
}

async fn write_raw_json(
    stream: &mut TcpStream,
    status: u16,
    payload: &[u8],
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let reason = match status {
        200 => "OK", 202 => "Accepted", 400 => "Bad Request",
        204 => "No Content", 401 => "Unauthorized", 404 => "Not Found",
        409 => "Conflict", 429 => "Too Many Requests",
        _ => "Internal Server Error",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
        payload.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(payload).await?;
    stream.shutdown().await?;
    Ok(())
}
