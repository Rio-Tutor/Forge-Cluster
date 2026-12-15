use std::{
    error::Error,
    sync::Arc,
    time::Duration,
};

use serde::Serialize;
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::Mutex,
    time::timeout,
};

/// Hard upper bound for one newline-delimited protocol message.
/// Legitimate registrations/results are a few KiB; anything larger is
/// treated as a protocol error instead of being buffered unboundedly.
pub(crate) const MAX_MESSAGE_BYTES: usize = 64 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const CONTROL_RESPONSE_TIMEOUT: Duration = Duration::from_secs(5);

type BoxError = Box<dyn Error + Send + Sync>;

async fn connect(address: &str) -> Result<TcpStream, BoxError> {
    match timeout(CONNECT_TIMEOUT, TcpStream::connect(address)).await {
        Ok(result) => Ok(result?),
        Err(_) => Err(format!("Timed out connecting to {address}").into()),
    }
}

/// Serialize `message` as one newline-delimited JSON line and flush it.
pub(crate) async fn write_message<W, T>(
    writer: &mut W,
    message: &T,
) -> Result<(), BoxError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let mut encoded = serde_json::to_vec(message)?;
    if encoded.len() > MAX_MESSAGE_BYTES {
        return Err(format!(
            "Outgoing message of {} bytes exceeds limit of {MAX_MESSAGE_BYTES} bytes",
            encoded.len()
        )
        .into());
    }
    encoded.push(b'\n');
    writer.write_all(&encoded).await?;
    writer.flush().await?;
    Ok(())
}

/// Read one newline-delimited message, enforcing `MAX_MESSAGE_BYTES`.
/// Returns the number of bytes read (0 on clean EOF).
///
/// FORGE uses one message per connection, so bytes buffered past the
/// first message by the caller's reader are not preserved.
pub(crate) async fn read_message_line<R>(
    reader: &mut R,
    buffer: &mut String,
) -> Result<usize, BoxError>
where
    R: AsyncBufRead + Unpin,
{
    buffer.clear();
    let mut limited = BufReader::new(reader.take((MAX_MESSAGE_BYTES + 1) as u64));
    let read = limited.read_line(buffer).await?;
    if buffer.len() > MAX_MESSAGE_BYTES {
        return Err(
            format!("Message exceeds maximum size of {MAX_MESSAGE_BYTES} bytes").into(),
        );
    }
    Ok(read)
}

async fn read_control_line<R>(reader: &mut R, buffer: &mut String) -> Result<(), BoxError>
where
    R: AsyncBufRead + Unpin,
{
    let read = match timeout(CONTROL_RESPONSE_TIMEOUT, read_message_line(reader, buffer)).await {
        Ok(result) => result?,
        Err(_) => return Err("Timed out waiting for master response".into()),
    };
    if read == 0 {
        return Err("Master closed the connection without a response".into());
    }
    Ok(())
}

use crate::{
    compute,
    discovery,
    forge_error, forge_warn,
    hardware,
    protocol::{
        Message, RegistrationResponse, TaskRequest, TaskResponse, WorkerHeartbeat,
        WorkerRegistration,
    },
    registry::DeviceRegistry,
    scheduler, worker,
};

/// Send a task and await its result. Connecting is bounded by
/// `CONNECT_TIMEOUT`; the caller owns the overall execution deadline
/// (the scheduler wraps this in its per-task timeout).
pub async fn send_task(
    worker_address: &str,
    task: TaskRequest,
) -> Result<TaskResponse, Box<dyn Error + Send + Sync>> {
    let mut stream = connect(worker_address).await?;
    let expected_task_id = task.task_id;
    let message = Message::RunTask(task);

    write_message(&mut stream, &message).await?;

    let mut reader = BufReader::new(stream);
    let mut response_line = String::new();
    if read_message_line(&mut reader, &mut response_line).await? == 0 {
        return Err("Worker closed the connection without a response".into());
    }

    match serde_json::from_str::<Message>(&response_line)? {
        Message::TaskResult(response) => {
            if response.task_id != expected_task_id {
                return Err(format!("Task ID mismatch: expected {}, received {}", expected_task_id, response.task_id).into());
            }
            Ok(response)
        }
        Message::TaskError(failure) => {
            if failure.task_id != expected_task_id {
                return Err(format!("Task ID mismatch in failure: expected {}, received {}", expected_task_id, failure.task_id).into());
            }
            Err(format!("Worker {} rejected task {}: {}", failure.worker, failure.task_id, failure.error).into())
        }
        Message::RunTask(_) => Err("Worker sent an unexpected task request".into()),
    }
}

pub async fn send_heartbeat(
    master_address: &str,
    worker_id: &str,
    hardware: hardware::HardwareInfo,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let mut stream = connect(master_address).await?;
    let heartbeat = WorkerHeartbeat::new(worker_id, hardware);
    write_message(&mut stream, &heartbeat).await?;
    let mut reader = BufReader::new(stream);
    let mut response_line = String::new();
    read_control_line(&mut reader, &mut response_line).await?;
    let response: RegistrationResponse = serde_json::from_str(&response_line)?;
    if !response.accepted {
        return Err(response.message.into());
    }
    Ok(())
}

pub async fn register_worker(
    master_address: &str,
    registration: &WorkerRegistration,
) -> Result<RegistrationResponse, Box<dyn Error + Send + Sync>> {
    let mut stream = connect(master_address).await?;
    write_message(&mut stream, registration).await?;

    let mut reader = BufReader::new(stream);
    let mut response_line = String::new();
    read_control_line(&mut reader, &mut response_line).await?;

    Ok(serde_json::from_str(&response_line)?)
}

/// Bind configuration for the master process.
#[derive(Debug, Clone)]
pub struct MasterConfig {
    /// Registration/heartbeat listener (workers connect here).
    pub registration_bind: String,
    /// The master's own compute task listener.
    pub task_bind: String,
}

impl MasterConfig {
    pub fn new(registration_bind: impl Into<String>) -> Self {
        Self {
            registration_bind: registration_bind.into(),
            task_bind: "0.0.0.0:7878".into(),
        }
    }

    pub fn with_task_bind(mut self, task_bind: impl Into<String>) -> Self {
        self.task_bind = task_bind.into();
        self
    }
}

/// Host part of the master's advertised task address. A wildcard
/// bind means "reachable on the LAN address"; a specific bind
/// (e.g. loopback for testing) is advertised as-is so the scheduler
/// connects to an address the task listener actually listens on.
fn advertised_host(task_bind: &str, lan_ip: std::net::IpAddr) -> String {
    match task_bind.rsplit_once(':') {
        Some((host, _))
            if !host.is_empty() && host != "0.0.0.0" && host != "::" && host != "[::]" =>
        {
            host.to_string()
        }
        _ => lan_ip.to_string(),
    }
}

/// Run the master registration listener and interactive scheduler console.
pub async fn run_master(
    bind_address: &str,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    run_master_with_config(MasterConfig::new(bind_address)).await
}

/// Run the master with explicit registration and compute-task binds.
/// The task bind is configurable so tests (and hosts already running a
/// worker on the default port) can place the master compute node
/// elsewhere.
pub async fn run_master_with_config(
    config: MasterConfig,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let listener = TcpListener::bind(&config.registration_bind).await?;
    let registration_address = listener.local_addr()?;
    let master_port = registration_address.port();
    tokio::spawn(async move {
        if let Err(error) = discovery::broadcast_master(master_port).await {
            forge_error!("FORGE discovery service stopped: {error}");
        }
    });

    let hardware_info = hardware::detect_hardware();
    let master_worker_name = format!(
        "FORGE Master ({})",
        hardware_info
            .device_model
            .as_deref()
            .or(hardware_info.cpu_model.as_deref())
            .unwrap_or("This machine")
    );

    // The master is also a compute node. It runs the same task server as
    // ordinary workers and registers its own hardware with the scheduler.
    let master_task_listener = TcpListener::bind(&config.task_bind).await?;
    let master_task_socket = master_task_listener.local_addr()?;
    println!("Master compute listener listening at: {master_task_socket}");
    let master_task_port = master_task_socket.port();
    let master_lan_ip = match discovery::local_ipv4_address().await {
        Ok(ip) => ip,
        Err(error) => {
            forge_warn!(
                "No LAN IPv4 address available ({error}); master self-registration will use loopback"
            );
            std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
        }
    };
    let master_task_address = format!(
        "{}:{master_task_port}",
        advertised_host(&config.task_bind, master_lan_ip)
    );
    let master_server_name = master_worker_name.clone();
    tokio::spawn(async move {
        if let Err(error) =
            worker::run_task_server_named(master_task_listener, master_server_name).await
        {
            forge_error!("Master compute server stopped: {error}");
        }
    });

    println!("Benchmarking master CPU...");
    let benchmark_score = compute::benchmark_cpu(500_000);
    let master_registration = WorkerRegistration {
        worker_id: format!("master-{}-{master_task_address}", hardware_info.architecture),
        worker_name: master_worker_name,
        task_address: master_task_address.clone(),
        benchmark_score,
        hardware: hardware_info,
    };

    let registry = Arc::new(Mutex::new(DeviceRegistry::new()));
    let api_registry = Arc::clone(&registry);
    let api_bind = std::env::var("FORGE_API_BIND")
        .unwrap_or_else(|_| "127.0.0.1:7880".to_string());
    tokio::spawn(async move {
        if let Err(error) = crate::api::run_api_server(&api_bind, api_registry).await {
            forge_error!("FORGE HTTP API stopped: {error}");
        }
    });
    let master_worker_id = master_registration.worker_id.clone();
    {
        let mut workers = registry.lock().await;
        workers.register_or_update(master_registration);
    }
    println!("Master compute node registered at {master_task_address}");
    println!("Master CPU benchmark: {benchmark_score} iterations/sec");

    // Keep the local master entry alive using the same liveness mechanism
    // used for remote workers.
    let master_heartbeat_registry = Arc::clone(&registry);
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
        loop {
            interval.tick().await;
            master_heartbeat_registry.lock().await.heartbeat(&master_worker_id);
        }
    });

    let cleanup_registry = Arc::clone(&registry);
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
        loop {
            interval.tick().await;
            let mut registry = cleanup_registry.lock().await;
            for worker_id in registry.remove_stale(std::time::Duration::from_secs(20)) {
                println!("Worker timed out and was removed: {worker_id}");
            }
        }
    });

    println!("========================================");
    println!("             FORGE MASTER");
    println!("========================================");
    println!("Worker registration listening at: {registration_address}");
    println!("LAN discovery beacon: UDP 7877");
    println!();
    println!("Commands:");
    println!("  list");
    println!("  list-json");
    println!("  sum-squares <limit> <chunk-size>");
    println!("  help");
    println!("  quit");
    println!();
    println!("Master is contributing compute. Waiting for remote workers...");

    let stdin = tokio::io::stdin();
    let mut commands = BufReader::new(stdin).lines();

    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, peer) = accepted?;
                let registry = Arc::clone(&registry);

                tokio::spawn(async move {
                    if let Err(error) = handle_registration(
                        stream,
                        registry,
                        &peer.to_string()
                    ).await {
                        forge_warn!("Registration from {peer} failed: {error}");
                    }
                });
            }

            command = commands.next_line() => {
                match command? {
                    Some(line) => {
                        let mut parts = line.split_whitespace();

                        match parts.next() {
                            Some("list") => {
                                let registry = registry.lock().await;
                                let workers = registry.snapshot();

                                if workers.is_empty() {
                                    println!("No workers are registered yet.");
                                } else {
                                    println!("REGISTERED WORKERS: {}", workers.len());
                                    for (index, worker) in workers.iter().enumerate() {
                                        let registration = &worker.registration;
                                        println!(
                                            "{}. {} | {} | {} | last seen {}s ago",
                                            index + 1,
                                            registration.worker_name,
                                            registration.task_address,
                                            registration.hardware.cpu_model.as_deref().unwrap_or("CPU unknown"),
                                            worker.last_seen_age.as_secs()
                                        );
                                        println!(
                                            "   ID: {} | {} | CPU benchmark: {} iterations/sec",
                                            registration.worker_id,
                                            registration.hardware.operating_system,
                                            registration.benchmark_score
                                        );
                                    }
                                }
                            }

                            // Machine-readable snapshot consumed by the desktop UI.
                            // Keep the JSON on one line so QProcess can parse it safely.
                            Some("list-json") => {
                                let workers = {
                                    let registry = registry.lock().await;
                                    registry.get_all()
                                };
                                match serde_json::to_string(&workers) {
                                    Ok(json) => println!("FORGE_STATUS_JSON:{json}"),
                                    Err(error) => eprintln!("Could not serialize worker status: {error}"),
                                }
                            }

                            Some("sum-squares") => {
                                let limit = parts.next().and_then(|value| value.parse::<i64>().ok());
                                let chunk_size = parts.next().and_then(|value| value.parse::<i64>().ok());

                                match (limit, chunk_size) {
                                    (Some(limit), Some(chunk_size)) => {
                                        let workers = {
                                            let registry = registry.lock().await;
                                            registry.get_all()
                                        };

                                        if workers.is_empty() {
                                            println!("No compute nodes are registered.");
                                        } else if let Err(error) = scheduler::run_sum_squares(
                                            workers,
                                            limit,
                                            chunk_size
                                        ).await {
                                            eprintln!("Computation failed: {error}");
                                        }
                                    }
                                    _ => println!("Usage: sum-squares <positive-limit> <positive-chunk-size>"),
                                }
                            }

                            Some("help") => {
                                println!("Available commands:");
                                println!("  list");
                                println!("  list-json");
                                println!("  sum-squares <limit> <chunk-size>");
                                println!("  help");
                                println!("  quit");
                            }

                            Some("quit") | Some("exit") => {
                                println!("Shutting down FORGE master.");
                                break;
                            }

                            Some(other) => println!("Unknown command: {other}. Type 'help'."),
                            None => {}
                        }
                    }
                    None => break,
                }
            }
        }
    }

    Ok(())
}

async fn handle_registration(
    stream: TcpStream,
    registry: Arc<Mutex<DeviceRegistry>>,
    peer: &str,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if read_message_line(&mut reader, &mut line).await? == 0 {
        return Err("Connection closed before registration data arrived".into());
    }

    let value: serde_json::Value = match serde_json::from_str(&line) {
        Ok(value) => value,
        Err(error) => {
            let response = RegistrationResponse {
                accepted: false,
                message: format!("Invalid message: {error}"),
            };
            write_message(reader.get_mut(), &response).await.ok();
            return Err(format!("Invalid message from {peer}: {error}").into());
        }
    };
    if value.get("kind").and_then(|v| v.as_str()) == Some("heartbeat") {
        let heartbeat: WorkerHeartbeat = serde_json::from_value(value)?;
        let known = if heartbeat.worker_id.trim().is_empty() {
            false
        } else {
            let mut registry = registry.lock().await;
            registry.heartbeat_with_hardware(&heartbeat.worker_id, heartbeat.hardware)
        };
        let response = RegistrationResponse {
            accepted: known,
            message: if known { "Heartbeat accepted".into() } else { "Worker must register again".into() },
        };
        write_message(reader.get_mut(), &response).await?;
        return Ok(());
    }

    let registration: WorkerRegistration = match serde_json::from_value(value) {
        Ok(registration) => registration,
        Err(error) => {
            let response = RegistrationResponse {
                accepted: false,
                message: format!("Invalid registration: {error}"),
            };
            write_message(reader.get_mut(), &response).await.ok();
            return Err(format!("Invalid registration from {peer}: {error}").into());
        }
    };
    let validation_error = registration.validate().err();

    let response = if let Some(message) = validation_error {
        RegistrationResponse {
            accepted: false,
            message,
        }
    } else {
        let mut registry = registry.lock().await;
        registry.register_or_update(registration.clone());
        let count = registry.count();

        println!();
        println!("========================================");
        println!("          WORKER REGISTRATION");
        println!("========================================");
        println!("Worker           : {}", registration.worker_name);
        println!("Worker ID        : {}", registration.worker_id);
        println!("Task address     : {}", registration.task_address);
        println!("Operating system : {}", registration.hardware.operating_system);
        println!(
            "Processor        : {}",
            registration.hardware.cpu_model.as_deref().unwrap_or("Not detected")
        );
        println!("Architecture     : {}", registration.hardware.architecture);
        println!("Logical cores    : {}", registration.hardware.logical_cores);

        if let Some(ram) = registration.hardware.total_ram_mb {
            println!("Total memory     : {:.2} GB", ram as f64 / 1024.0);
        } else {
            println!("Total memory     : Not detected");
        }

        println!("Connected from   : {peer}");
        println!("Registered workers: {count}");
        println!("========================================");

        RegistrationResponse {
            accepted: true,
            message: format!(
                "Worker {} registered successfully",
                registration.worker_name
            ),
        }
    };

    write_message(reader.get_mut(), &response).await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, duplex};

    #[tokio::test]
    async fn write_then_read_message_round_trips() {
        let (mut client, mut server) = duplex(64);
        let response = RegistrationResponse {
            accepted: true,
            message: "ok".into(),
        };
        write_message(&mut client, &response).await.unwrap();

        let mut reader = BufReader::new(&mut server);
        let mut line = String::new();
        let read = read_message_line(&mut reader, &mut line).await.unwrap();
        assert!(read > 0 && line.ends_with('\n'));
        let decoded: RegistrationResponse = serde_json::from_str(&line).unwrap();
        assert!(decoded.accepted);
    }

    #[tokio::test]
    async fn oversized_message_is_rejected() {
        let (mut client, mut server) = duplex(128 * 1024);
        let payload = "x".repeat(MAX_MESSAGE_BYTES + 10);
        let write = tokio::spawn(async move {
            let mut data = payload.into_bytes();
            data.push(b'\n');
            client.write_all(&data).await.unwrap();
        });
        let mut reader = BufReader::new(&mut server);
        let mut line = String::new();
        let result = read_message_line(&mut reader, &mut line).await;
        assert!(result.is_err(), "oversized message must be rejected");
        write.await.unwrap();
        let _ = server.read_to_end(&mut Vec::new()).await;
    }

    #[test]
    fn advertised_host_uses_lan_ip_only_for_wildcard_binds() {
        let lan: std::net::IpAddr = "192.0.2.5".parse().unwrap();
        assert_eq!(advertised_host("0.0.0.0:7878", lan), "192.0.2.5");
        assert_eq!(advertised_host(":7878", lan), "192.0.2.5");
        assert_eq!(advertised_host("127.0.0.1:17878", lan), "127.0.0.1");
        assert_eq!(advertised_host("192.168.1.9:7878", lan), "192.168.1.9");
    }

    #[tokio::test]
    async fn clean_eof_reads_zero_bytes() {
        let (client, server) = duplex(64);
        drop(client);
        let mut reader = BufReader::new(server);
        let mut line = String::new();
        assert_eq!(read_message_line(&mut reader, &mut line).await.unwrap(), 0);
    }
}
