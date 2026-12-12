use std::{
    error::Error,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

use tokio::{
    task::JoinSet,
    time::{Duration, timeout},
};

use crate::{
    forge_warn, network,
    protocol::{Operation, TaskRequest, WorkerRegistration},
};

const MAX_ATTEMPTS: usize = 3;
const TASK_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_CONCURRENCY: usize = 8;
const MAX_WEIGHT: usize = 8;
const RETRY_BACKOFF_BASE: Duration = Duration::from_millis(300);

/// In-flight chunk limit scaled by cluster size (2 per worker,
/// clamped to [1, MAX_CONCURRENCY]) so small clusters are not flooded.
fn in_flight_limit(worker_count: usize) -> usize {
    (worker_count * 2).clamp(1, MAX_CONCURRENCY)
}

/// Process-wide monotonic task-ID allocator. IDs stay unique across
/// separate computations in this master process (they reset if the
/// master restarts; persistence is future work). Uniqueness is a
/// prerequisite for deduplicating retried side-effecting tasks.
static NEXT_TASK_ID: AtomicU64 = AtomicU64::new(1);

fn allocate_task_ids(count: u64) -> u64 {
    NEXT_TASK_ID.fetch_add(count, Ordering::Relaxed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PlannedChunk {
    task_id: u64,
    start: i64,
    end: i64,
}

/// Split `1..=limit` into disjoint consecutive chunks with consecutive
/// task IDs starting at `first_task_id`. Pure and overflow-safe:
/// `limit == i64::MAX` with a huge chunk yields one chunk and stops
/// instead of computing `end + 1`.
fn plan_chunks(limit: i64, chunk_size: i64, first_task_id: u64) -> Result<Vec<PlannedChunk>, String> {
    if limit < 1 || chunk_size < 1 {
        return Err("Limit and chunk size must be positive".into());
    }
    let mut chunks = Vec::new();
    let mut start = 1_i64;
    let mut task_id = first_task_id;
    loop {
        let end = start.saturating_add(chunk_size - 1).min(limit);
        chunks.push(PlannedChunk { task_id, start, end });
        if end == limit {
            break;
        }
        start = end + 1;
        task_id += 1;
    }
    Ok(chunks)
}

fn effective_score(worker: &WorkerRegistration) -> u128 {
    (worker.benchmark_score.max(1) as u128) * (worker.hardware.logical_cores.max(1) as u128)
}

/// Benchmark-weighted round-robin weights normalized so the fastest
/// worker gets `MAX_WEIGHT` and every worker gets at least 1.
fn worker_weights(workers: &[WorkerRegistration]) -> Vec<usize> {
    let max_score = workers.iter().map(effective_score).max().unwrap_or(1).max(1);
    workers
        .iter()
        .map(|worker| {
            ((effective_score(worker) as f64 / max_score as f64) * MAX_WEIGHT as f64)
                .ceil()
                .clamp(1.0, MAX_WEIGHT as f64) as usize
        })
        .collect()
}

/// Expand weights into a smooth weighted round-robin rotation:
/// equal-weight workers alternate instead of receiving one contiguous
/// block of chunks each, while per-cycle counts match the weights.
fn weighted_addresses(workers: &[WorkerRegistration], weights: &[usize]) -> Vec<String> {
    let total: i64 = weights.iter().sum::<usize>() as i64;
    if total == 0 || workers.is_empty() {
        return Vec::new();
    }
    let mut current = vec![0_i64; workers.len()];
    let mut rotation = Vec::with_capacity(total as usize);
    for _ in 0..total {
        let mut best = 0_usize;
        for (index, weight) in weights.iter().enumerate() {
            current[index] += *weight as i64;
            if current[index] > current[best] {
                best = index;
            }
        }
        current[best] -= total;
        rotation.push(workers[best].task_address.clone());
    }
    rotation
}

fn distinct_addresses(workers: &[WorkerRegistration]) -> Vec<String> {
    let mut addresses: Vec<String> = Vec::new();
    for worker in workers {
        if !addresses.contains(&worker.task_address) {
            addresses.push(worker.task_address.clone());
        }
    }
    addresses
}

/// Address to try for `attempt` (0-based). Attempt 0 uses the planned
/// address; later attempts rotate to other distinct workers so a dead
/// worker does not doom the chunk.
fn retry_address(workers: &[WorkerRegistration], preferred: &str, attempt: usize) -> String {
    if attempt == 0 {
        return preferred.to_string();
    }
    let distinct = distinct_addresses(workers);
    if distinct.is_empty() {
        return preferred.to_string();
    }
    let preferred_index = distinct
        .iter()
        .position(|address| address == preferred)
        .unwrap_or(0);
    distinct[(preferred_index + attempt) % distinct.len()].clone()
}

#[derive(Debug, Clone)]
struct Assignment {
    address: String,
    task: TaskRequest,
}

fn plan_assignments(
    workers: &[WorkerRegistration],
    limit: i64,
    chunk_size: i64,
    first_task_id: u64,
) -> Result<Vec<Assignment>, String> {
    if workers.is_empty() {
        return Err("No workers provided".into());
    }
    let weights = worker_weights(workers);
    let rotation = weighted_addresses(workers, &weights);
    let chunks = plan_chunks(limit, chunk_size, first_task_id)?;
    Ok(chunks
        .into_iter()
        .enumerate()
        .map(|(index, chunk)| Assignment {
            address: rotation[index % rotation.len()].clone(),
            task: TaskRequest {
                task_id: chunk.task_id,
                operation: Operation::SumSquares {
                    start: chunk.start,
                    end: chunk.end,
                },
            },
        })
        .collect())
}

type JobResult = Result<(String, crate::protocol::TaskResponse, Duration, usize), String>;
type JobSet = JoinSet<JobResult>;

fn spawn_assignment(jobs: &mut JobSet, workers: Arc<Vec<WorkerRegistration>>, assignment: Assignment) {
    let preferred = assignment.address;
    let task = assignment.task;
    jobs.spawn(async move {
        let started = Instant::now();
        let mut last_error: Option<String> = None;
        for attempt in 1..=MAX_ATTEMPTS {
            let address = retry_address(&workers, &preferred, attempt - 1);
            match timeout(
                TASK_TIMEOUT,
                network::send_task(&address, task.clone()),
            )
            .await
            {
                Ok(Ok(response)) => {
                    return Ok((address, response, started.elapsed(), attempt));
                }
                Ok(Err(error)) => {
                    last_error =
                        Some(format!("attempt {attempt} via {address}: {error}"));
                }
                Err(_) => {
                    last_error = Some(format!(
                        "attempt {attempt} via {address}: task timed out after {} seconds",
                        TASK_TIMEOUT.as_secs()
                    ));
                }
            }
            if attempt < MAX_ATTEMPTS {
                tokio::time::sleep(RETRY_BACKOFF_BASE * attempt as u32).await;
            }
        }
        Err(format!(
            "Task {} failed after {MAX_ATTEMPTS} attempts: {}",
            task.task_id,
            last_error.unwrap_or_else(|| "unknown error".into())
        ))
    });
}

/// Execute assignments with bounded concurrency. Every chunk is
/// accounted for: the total is returned only if all chunks succeeded;
/// otherwise an error naming the completed/failed counts (and the
/// failed tasks) is returned after all jobs have drained.
async fn execute_assignments(
    workers: Vec<WorkerRegistration>,
    assignments: Vec<Assignment>,
) -> Result<(i64, usize, Duration), String> {
    let total_tasks = assignments.len();
    let limit = in_flight_limit(workers.len());
    let workers = Arc::new(workers);
    let mut pending = assignments.into_iter();
    let mut jobs: JobSet = JoinSet::new();
    let computation_started = Instant::now();

    while jobs.len() < limit {
        match pending.next() {
            Some(assignment) => spawn_assignment(&mut jobs, Arc::clone(&workers), assignment),
            None => break,
        }
    }

    let mut total = 0_i64;
    let mut completed = 0_usize;
    let mut total_attempts = 0_usize;
    let mut failed: Vec<String> = Vec::new();

    while let Some(job) = jobs.join_next().await {
        match job {
            Ok(Ok((address, response, elapsed, attempts))) => match total.checked_add(response.result) {
                Some(new_total) => {
                    total = new_total;
                    completed += 1;
                    total_attempts += attempts;
                    println!(
                        "Task {} completed by {} at {} | attempts: {} | elapsed: {} ms | partial result: {}",
                        response.task_id,
                        response.worker,
                        address,
                        attempts,
                        elapsed.as_millis(),
                        response.result
                    );
                }
                None => {
                    total_attempts += attempts;
                    let message = format!(
                        "final result overflow adding task {} result {}",
                        response.task_id, response.result
                    );
                    forge_warn!("{message}");
                    failed.push(message);
                }
            },
            Ok(Err(message)) => {
                total_attempts += MAX_ATTEMPTS;
                forge_warn!("{message}");
                failed.push(message);
            }
            Err(join_error) => {
                let message = format!("task job did not complete: {join_error}");
                forge_warn!("{message}");
                failed.push(message);
            }
        }
        while jobs.len() < limit {
            match pending.next() {
                Some(assignment) => {
                    spawn_assignment(&mut jobs, Arc::clone(&workers), assignment)
                }
                None => break,
            }
        }
    }

    if failed.is_empty() {
        Ok((total, total_attempts, computation_started.elapsed()))
    } else {
        let shown = failed.len().min(10);
        Err(format!(
            "computation incomplete: {completed}/{total_tasks} tasks completed, {} failed (first {}: {})",
            failed.len(),
            shown,
            failed[..shown].join("; ")
        ))
    }
}

pub async fn run_sum_squares(
    workers: Vec<WorkerRegistration>,
    limit: i64,
    chunk_size: i64,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    if workers.is_empty() {
        return Err("No workers provided".into());
    }
    if limit < 1 || chunk_size < 1 {
        return Err("Limit and chunk size must be positive".into());
    }

    let weights = worker_weights(&workers);
    for (worker, weight) in workers.iter().zip(&weights) {
        println!(
            "Worker {} score={} iterations/sec x {} cores, weight={weight}",
            worker.worker_name, worker.benchmark_score, worker.hardware.logical_cores
        );
    }

    let chunk_count = ((limit - 1) / chunk_size + 1) as u64;
    let first_task_id = allocate_task_ids(chunk_count);
    let assignments = plan_assignments(&workers, limit, chunk_size, first_task_id)
        .map_err(std::io::Error::other)?;

    println!("FORGE PERFORMANCE-AWARE SCHEDULER");
    println!(
        "Workers: {} | Chunks: {} | Max in-flight tasks: {}",
        workers.len(),
        assignments.len(),
        in_flight_limit(workers.len())
    );

    let chunk_total = assignments.len();
    match execute_assignments(workers, assignments).await {
        Ok((total, total_attempts, elapsed)) => {
            println!("\nFORGE COMPUTATION COMPLETE");
            println!("Tasks completed: {chunk_total}");
            println!("Total attempts: {total_attempts}");
            println!("Total elapsed: {} ms", elapsed.as_millis());
            println!("Sum of squares from 1 to {limit}: {total}");
            Ok(())
        }
        Err(message) => Err(message.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::HardwareInfo;

    fn worker(id: &str, address: &str, score: u64, cores: usize) -> WorkerRegistration {
        WorkerRegistration {
            worker_id: id.into(),
            worker_name: id.into(),
            task_address: address.into(),
            benchmark_score: score,
            hardware: HardwareInfo {
                operating_system: "Linux".into(),
                device_model: None,
                cpu_model: Some("Test CPU".into()),
                soc_model: None,
                android_version: None,
                architecture: "x86_64".into(),
                logical_cores: cores,
                cpu_usage_percent: None,
                cpu_clusters: Vec::new(),
                total_ram_mb: None,
                available_ram_mb: None,
                gpu_model: None,
                gpu_egl: None,
                gpu_vulkan: None,
            },
        }
    }

    #[test]
    fn plan_chunks_partitions_range_exactly() {
        let chunks = plan_chunks(10, 3, 100).unwrap();
        assert_eq!(
            chunks,
            vec![
                PlannedChunk { task_id: 100, start: 1, end: 3 },
                PlannedChunk { task_id: 101, start: 4, end: 6 },
                PlannedChunk { task_id: 102, start: 7, end: 9 },
                PlannedChunk { task_id: 103, start: 10, end: 10 },
            ]
        );
    }

    #[test]
    fn plan_chunks_has_no_trailing_empty_chunk_on_exact_multiple() {
        let chunks = plan_chunks(9, 3, 1).unwrap();
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks.last().unwrap().end, 9);
    }

    #[test]
    fn plan_chunks_handles_huge_ranges_without_overflow() {
        let chunks = plan_chunks(i64::MAX, i64::MAX, 5).unwrap();
        assert_eq!(
            chunks,
            vec![PlannedChunk {
                task_id: 5,
                start: 1,
                end: i64::MAX
            }]
        );
        assert_eq!(plan_chunks(5, 100, 1).unwrap().len(), 1);
    }

    #[test]
    fn plan_chunks_rejects_non_positive_inputs() {
        assert!(plan_chunks(0, 1, 1).is_err());
        assert!(plan_chunks(10, 0, 1).is_err());
        assert!(plan_chunks(-3, 1, 1).is_err());
    }

    #[test]
    fn weights_put_fastest_worker_at_max_and_slowest_at_one() {
        let workers = vec![
            worker("fast", "192.0.2.1:7878", 400, 1),
            worker("mid", "192.0.2.2:7878", 100, 1),
            worker("slow", "192.0.2.3:7878", 1, 1),
        ];
        assert_eq!(worker_weights(&workers), vec![8, 2, 1]);
        assert!(worker_weights(&[]).is_empty());
    }

    #[test]
    fn weighted_rotation_preserves_counts_and_interleaves() {
        let workers = vec![
            worker("fast", "192.0.2.1:7878", 800, 1),
            worker("slow", "192.0.2.2:7878", 100, 1),
        ];
        let rotation = weighted_addresses(&workers, &[8, 1]);
        assert_eq!(rotation.len(), 9);
        assert_eq!(
            rotation.iter().filter(|a| a.as_str() == "192.0.2.1:7878").count(),
            8
        );
        assert_eq!(
            rotation.iter().filter(|a| a.as_str() == "192.0.2.2:7878").count(),
            1
        );
        // Equal weights alternate rather than forming contiguous blocks.
        let equal = weighted_addresses(&workers, &[2, 2]);
        assert_eq!(
            equal,
            vec![
                "192.0.2.1:7878".to_string(),
                "192.0.2.2:7878".to_string(),
                "192.0.2.1:7878".to_string(),
                "192.0.2.2:7878".to_string()
            ]
        );
    }

    #[test]
    fn retry_address_rotates_to_other_workers() {
        let workers = vec![
            worker("a", "192.0.2.1:7878", 1, 1),
            worker("b", "192.0.2.2:7878", 1, 1),
            worker("c", "192.0.2.3:7878", 1, 1),
        ];
        assert_eq!(retry_address(&workers, "192.0.2.2:7878", 0), "192.0.2.2:7878");
        assert_eq!(retry_address(&workers, "192.0.2.2:7878", 1), "192.0.2.3:7878");
        assert_eq!(retry_address(&workers, "192.0.2.2:7878", 2), "192.0.2.1:7878");
        let single = vec![worker("only", "192.0.2.9:7878", 1, 1)];
        assert_eq!(retry_address(&single, "192.0.2.9:7878", 2), "192.0.2.9:7878");
    }

    #[test]
    fn plan_assignments_covers_range_with_unique_ids() {
        let workers = vec![
            worker("a", "192.0.2.1:7878", 100, 1),
            worker("b", "192.0.2.2:7878", 100, 1),
        ];
        let assignments = plan_assignments(&workers, 10, 3, 50).unwrap();
        assert_eq!(assignments.len(), 4);
        let ids: Vec<u64> = assignments.iter().map(|a| a.task.task_id).collect();
        assert_eq!(ids, vec![50, 51, 52, 53]);
        let addresses: Vec<&str> = assignments.iter().map(|a| a.address.as_str()).collect();
        assert_eq!(
            addresses,
            vec![
                "192.0.2.1:7878",
                "192.0.2.2:7878",
                "192.0.2.1:7878",
                "192.0.2.2:7878"
            ]
        );
    }

    #[test]
    fn allocate_task_ids_never_overlaps_previous_block() {
        let first = allocate_task_ids(3);
        let second = allocate_task_ids(2);
        assert_eq!(second, first + 3);
    }

    #[tokio::test]
    async fn execute_assignments_against_real_task_server() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = tokio::spawn(crate::worker::run_task_server(listener));

        let workers = vec![worker("w1", &address, 100, 1)];
        let assignments = vec![
            Assignment {
                address: address.clone(),
                task: TaskRequest {
                    task_id: 1,
                    operation: Operation::SumSquares { start: 1, end: 10 },
                },
            },
            Assignment {
                address,
                task: TaskRequest {
                    task_id: 2,
                    operation: Operation::SumSquares { start: 11, end: 20 },
                },
            },
        ];
        let (total, attempts, _elapsed) =
            execute_assignments(workers, assignments).await.unwrap();
        // 1^2+..+10^2 = 385; 11^2+..+20^2 = 2485.
        assert_eq!(total, 385 + 2485);
        assert_eq!(attempts, 2);
        server.abort();
    }

    #[test]
    fn in_flight_limit_scales_with_workers_and_is_capped() {
        assert_eq!(in_flight_limit(0), 1);
        assert_eq!(in_flight_limit(1), 2);
        assert_eq!(in_flight_limit(3), 6);
        assert_eq!(in_flight_limit(100), MAX_CONCURRENCY);
    }

    #[tokio::test]
    async fn unreachable_worker_fails_chunk_visibly_not_silently() {
        // Port 1 on loopback refuses connections; all attempts fail.
        let workers = vec![worker("dead", "127.0.0.1:1", 100, 1)];
        let assignments = vec![Assignment {
            address: "127.0.0.1:1".into(),
            task: TaskRequest {
                task_id: 99,
                operation: Operation::SumSquares { start: 1, end: 3 },
            },
        }];
        let error = execute_assignments(workers, assignments).await.unwrap_err();
        assert!(error.contains("0/1 tasks completed"), "{error}");
        assert!(error.contains("Task 99 failed"), "{error}");
    }
}
