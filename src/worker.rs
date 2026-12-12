use std::{error::Error, time::Duration};

use tokio::{
    io::BufReader,
    net::{TcpListener, TcpStream},
};

use crate::{
    compute,
    discovery,
    forge_warn,
    network,
    protocol::{Message, TaskError, TaskResponse, WorkerRegistration},
};

const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);
const RECONNECT_MIN_DELAY: Duration = Duration::from_secs(3);
const RECONNECT_MAX_DELAY: Duration = Duration::from_secs(30);
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(60);

/// Exponential reconnect backoff, capped.
fn next_reconnect_delay(current: Duration) -> Duration {
    (current * 2).min(RECONNECT_MAX_DELAY)
}

pub async fn run_worker(
    bind_address: &str,
    master_address: Option<&str>,
    advertised_address: Option<&str>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let listener = TcpListener::bind(bind_address).await?;
    let hardware = crate::hardware::detect_hardware();

    let (master, advertised) = match (master_address, advertised_address) {
        (Some(master), Some(advertised)) => (master.to_string(), advertised.to_string()),
        (None, None) => {
            let worker_port = listener.local_addr()?.port();
            let (master, advertised) =
                discovery::discover_master_with_timeout(worker_port, DISCOVERY_TIMEOUT)
                    .await?;
            (master.to_string(), advertised.to_string())
        }
        _ => return Err("Provide both master and advertised worker addresses, or neither for automatic discovery".into()),
    };

    let worker_name = hardware
        .device_model
        .clone()
        .or_else(|| hardware.cpu_model.clone())
        .unwrap_or_else(|| "FORGE Worker".to_string());
    let worker_id = format!("{}-{}-{}", hardware.architecture, worker_name.replace(' ', "_"), advertised);
    println!("Benchmarking CPU...");
    let benchmark_score = compute::benchmark_cpu(500_000);
    println!("CPU benchmark: {benchmark_score} iterations/sec");
    let registration = WorkerRegistration {
        worker_id: worker_id.clone(),
        worker_name,
        task_address: advertised.to_string(),
        benchmark_score,
        hardware: hardware.clone(),
    };

    println!("Registering with FORGE master at {master}...");
    let response = network::register_worker(&master, &registration).await?;
    if !response.accepted {
        return Err(format!("Master rejected worker registration: {}", response.message).into());
    }
    println!("Registration successful: {}", response.message);

    let task_worker_name = registration.worker_name.clone();
    let heartbeat_master = master.clone();
    let heartbeat_worker = worker_id.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(HEARTBEAT_INTERVAL);
        let mut reconnect_delay = RECONNECT_MIN_DELAY;
        loop {
            interval.tick().await;
            let current_hardware = crate::hardware::detect_hardware();
            if let Err(error) =
                network::send_heartbeat(&heartbeat_master, &heartbeat_worker, current_hardware)
                    .await
            {
                forge_warn!("Heartbeat failed; attempting to reconnect: {error}");
                loop {
                    tokio::time::sleep(reconnect_delay).await;
                    match network::register_worker(&heartbeat_master, &registration).await {
                        Ok(response) if response.accepted => {
                            println!("Reconnected to FORGE master.");
                            reconnect_delay = RECONNECT_MIN_DELAY;
                            break;
                        }
                        Ok(response) => {
                            forge_warn!(
                                "Master rejected re-registration: {}",
                                response.message
                            );
                        }
                        Err(error) => {
                            forge_warn!("Reconnect attempt failed: {error}");
                        }
                    }
                    reconnect_delay = next_reconnect_delay(reconnect_delay);
                }
            }
        }
    });

    println!("========================================");
    println!("          FORGE WORKER REPORT");
    println!("========================================");
    println!("Operating system : {}", hardware.operating_system);
    println!("Device           : {}", hardware.device_model.as_deref().unwrap_or("Not detected"));
    println!("Processor        : {}", hardware.cpu_model.as_deref().unwrap_or("Not detected"));
    println!("Architecture     : {}", hardware.architecture);
    println!("Logical cores    : {}", hardware.logical_cores);

    if let Some(total_ram) = hardware.total_ram_mb {
        println!("Total memory     : {:.2} GB", total_ram as f64 / 1024.0);
    } else {
        println!("Total memory     : Not detected");
    }

    if let Some(available_ram) = hardware.available_ram_mb {
        println!("Available memory : {:.2} GB", available_ram as f64 / 1024.0);
    } else {
        println!("Available memory : Not detected");
    }

    if let Some(soc) = hardware.soc_model.as_deref() {
        println!("SoC              : {soc}");
    }
    if let Some(version) = hardware.android_version.as_deref() {
        println!("Android version  : {version}");
    }
    if let Some(gpu) = hardware.gpu_model.as_deref() {
        println!("GPU               : {gpu}");
    }
    if let Some(gpu) = hardware.gpu_egl.as_deref() {
        println!("GPU (EGL)        : {gpu}");
    }
    if let Some(gpu) = hardware.gpu_vulkan.as_deref() {
        println!("GPU (Vulkan)     : {gpu}");
    }

    if hardware.cpu_clusters.is_empty() {
        println!("CPU clusters     : Not available");
    } else {
        println!("CPU clusters:");
        for cluster in &hardware.cpu_clusters {
            let frequency = cluster.max_frequency_khz
                .map(|value| format!("{:.2} GHz", value as f64 / 1_000_000.0))
                .unwrap_or_else(|| "frequency unknown".to_string());
            println!("  - Cluster {}: {} cores, {}", cluster.cluster_id, cluster.core_count, frequency);
        }
    }

    println!("========================================");
    println!("Worker listening at: {}", listener.local_addr()?);
    println!("Advertised address : {advertised}");

    run_task_server_named(listener, task_worker_name).await
}

/// Serve compute requests on an already-bound TCP listener.
/// The master uses this same task server so it can compute as well.
pub async fn run_task_server(
    listener: TcpListener,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    run_task_server_named(listener, "FORGE CPU Worker").await
}

/// Like `run_task_server`, but reports `worker_name` in task results so
/// the coordinator's output identifies the actual device.
pub async fn run_task_server_named(
    listener: TcpListener,
    worker_name: impl Into<String>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let worker_name: String = worker_name.into();
    loop {
        let (stream, peer) = listener.accept().await?;
        println!("Accepted compute task from {peer}");

        let connection_name = worker_name.clone();
        tokio::spawn(async move {
            if let Err(error) = handle_connection(stream, connection_name).await {
                forge_warn!("Worker request failed: {error}");
            }
        });
    }
}

async fn handle_connection(
    stream: TcpStream,
    worker_name: String,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();

    if network::read_message_line(&mut reader, &mut request_line).await? == 0 {
        return Ok(());
    }

    // An unparsable message carries no trustworthy task_id to echo back
    // in a TaskError, so it is logged and the connection closed.
    let message: Message = match serde_json::from_str(&request_line) {
        Ok(message) => message,
        Err(error) => {
            crate::forge_warn!("Dropping unparsable task message: {error}");
            return Ok(());
        }
    };

    let response = match message {
        Message::RunTask(task) => {
            // Run CPU-bound compute off the async reactor so a large
            // chunk cannot stall networking tasks.
            let outcome = match task.validate() {
                Ok(()) => {
                    let operation = task.operation.clone();
                    match tokio::task::spawn_blocking(move || compute::execute(operation))
                        .await
                    {
                        Ok(result) => result,
                        Err(error) => Err(format!("compute task failed to run: {error}")),
                    }
                }
                Err(error) => Err(error),
            };
            match outcome {
                Ok(result) => Message::TaskResult(TaskResponse {
                    task_id: task.task_id,
                    result,
                    worker: worker_name.clone(),
                }),
                Err(error) => Message::TaskError(TaskError {
                    task_id: task.task_id,
                    worker: worker_name.clone(),
                    error,
                }),
            }
        }

        Message::TaskResult(_) | Message::TaskError(_) => {
            crate::forge_warn!("Worker received a result message instead of a task; closing connection");
            return Ok(());
        }
    };

    network::write_message(reader.get_mut(), &response).await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Operation, TaskRequest};

    #[test]
    fn reconnect_backoff_doubles_and_is_capped() {
        assert_eq!(next_reconnect_delay(Duration::from_secs(3)), Duration::from_secs(6));
        assert_eq!(next_reconnect_delay(Duration::from_secs(12)), Duration::from_secs(24));
        assert_eq!(next_reconnect_delay(Duration::from_secs(24)), RECONNECT_MAX_DELAY);
        assert_eq!(next_reconnect_delay(Duration::from_secs(60)), RECONNECT_MAX_DELAY);
    }

    #[tokio::test]
    async fn named_task_server_reports_its_worker_name() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = tokio::spawn(run_task_server_named(listener, "Test Device"));

        let response = network::send_task(
            &address,
            TaskRequest {
                task_id: 42,
                operation: Operation::SumSquares { start: 1, end: 4 },
            },
        )
        .await
        .unwrap();
        assert_eq!(response.task_id, 42);
        assert_eq!(response.result, 30);
        assert_eq!(response.worker, "Test Device");
        server.abort();
    }

    #[tokio::test]
    async fn invalid_operation_returns_structured_task_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = tokio::spawn(run_task_server(listener));

        let result = network::send_task(
            &address,
            TaskRequest {
                task_id: 7,
                operation: Operation::SumSquares { start: 5, end: 2 },
            },
        )
        .await;
        let error = result.unwrap_err().to_string();
        assert!(error.contains("rejected task 7"), "{error}");
        server.abort();
    }
}
