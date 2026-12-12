# FORGE architecture

FORGE is a single-binary Rust program that runs as a **master**
(coordinator + compute node) and/or **worker** (compute node) on each
device. All communication is newline-delimited JSON over TCP, plus a
UDP broadcast discovery beacon. There is no authentication or
encryption; FORGE is intended for a trusted LAN only.

## Components

| Module | Responsibility |
| --- | --- |
| `src/main.rs` | CLI dispatch: `master`, `worker`, `gpu-info`. |
| `src/lib.rs` | Library target so modules are testable from `tests/`. |
| `src/network.rs` | Master registration listener, master console, client helpers (`register_worker`, `send_heartbeat`, `send_task`), and the shared message framing used by both sides. |
| `src/discovery.rs` | UDP beacon broadcast (port 7877) and worker-side master search with a 60s timeout. |
| `src/registry.rs` | In-memory worker registry keyed by worker ID (`BTreeMap`, so iteration is sorted/deterministic). |
| `src/scheduler.rs` | Chunk planning, benchmark-weighted assignment, bounded-concurrency execution, retries, result aggregation. |
| `src/worker.rs` | Worker lifecycle: discovery/manual addressing, benchmarking, registration, heartbeat + reconnect, task server. |
| `src/protocol.rs` | Wire types (`Message`, `WorkerRegistration`, `TaskRequest`, `TaskResponse`, `TaskError`, heartbeat) and validation. |
| `src/compute/` | `ComputeBackend` trait and the CPU backend (checked arithmetic only). |
| `src/hardware/` | Platform hardware detection (Linux, Android, generic fallback). |
| `src/gpu.rs` | Vulkan adapter diagnostics only; no GPU execution yet. |
| `src/diagnostics.rs` | `FORGE_LOG`-filtered stderr logging (`error`/`warn`/`info`/`debug`, default `info`). The master console's user-facing output stays on stdout. |

## Ports

- UDP 7877: master discovery beacon (`FORGE_DISCOVERY_V1|<registration-port>`).
- TCP 7879 (default): master registration + heartbeat listener.
- TCP 7878 (default): worker task server; the master also runs one here
  as a compute node. Both master binds are configurable:
  `forge master [registration-bind] [task-bind]`.

## Protocol and framing

- One JSON message per TCP connection, terminated by `\n`
  (`src/network.rs::{read,write}_message_line`). Messages are capped
  at 64 KiB in both directions; oversized input is rejected instead
  of buffered unboundedly.
- Connects time out after 5s; registration/heartbeat responses time
  out after 5s. Task execution deadlines (20s) are owned by the
  scheduler.
- `TaskRequest.task_id` is validated on every response (`TaskResult`
  and `TaskError`); mismatches are treated as task failures.
- Registrations are validated before entering the registry
  (non-empty ID/name, `host:port` task address with non-zero port).
  Invalid registrations/heartbeats get `accepted: false` responses
  with a reason instead of a silently dropped connection.
- Newer fields are added with `#[serde(default)]` so older workers
  remain decodable by newer masters.

## Worker lifecycle

1. Bind the task listener; in automatic mode, listen for a discovery
   beacon (loopback beacons are accepted so master+worker can run on
   one host) and advertise the LAN address on the route to the master.
   In manual mode both addresses are given on the command line.
2. Detect hardware, benchmark the CPU (500k iterations), register.
3. Heartbeat every 5s. On failure, re-register with exponential
   backoff (3s doubling, capped at 30s) until accepted, then resume
   heartbeating. The task server keeps serving throughout.
4. The master expires workers not seen for 20s. A worker that
   re-registers from the same task address under a new ID replaces
   the old registry entry (no double-scheduling of a restarted
   device).

## Scheduling and failure semantics

- `sum-squares <limit> <chunk-size>` splits `1..=limit` into
  fixed-size chunks. Planning is a pure, overflow-safe function.
- Chunk weights come from `benchmark_score × logical_cores`,
  normalized so the fastest worker has weight 8 (minimum 1), expanded
  via **smooth weighted round-robin** so equal workers alternate.
- Task IDs are allocated from a process-wide monotonic counter, so
  IDs are unique across computations in one master run (a
  prerequisite for future deduplication; they reset on master
  restart because the registry is in-memory).
- At most 32 chunks are in flight at once (`JoinSet` refill loop);
  chunk execution runs on `spawn_blocking` worker threads.
- Each chunk gets up to 3 attempts with a 20s timeout and backoff.
  Retries rotate to a *different* worker address, so one dead worker
  cannot doom a chunk when others are healthy.
- **No silent loss:** every chunk outcome is collected. The
  computation succeeds only if all chunks succeeded; otherwise the
  master reports completed/failed counts and the failed tasks after
  draining all jobs. Partial sums are never presented as a result.
- Retries are only safe for the current deterministic, side-effect
  free operations (`Add`, `Multiply`, `SumSquares`). Side-effecting
  operations will need idempotency/deduplication before being
  scheduled with retries.

## Decisions and limitations

- Registry, task IDs, and benchmark scores are in-memory; a master
  restart loses cluster state until workers re-register (heartbeat
  failure drives re-registration automatically).
- If the master changes IP, workers keep retrying the old address;
  automatic re-discovery is not implemented yet.
- Master self-registration falls back to loopback when no LAN IPv4
  route exists, so a master can still run on isolated hosts.
- GPU support is diagnostics-only (`forge gpu-info`); scheduling is
  CPU-only. The empty top-level `gpu/` directory is an unrelated
  placeholder and is not part of the build.
- `src/device.rs` (an early, unused duplicate of the registry/protocol
  types) was removed during backend completion; `WorkerRegistration`
  + `DeviceRegistry` supersede it.

## Testing

- `cargo test` — unit tests per module (protocol validation/framing,
  registry, scheduler planning/execution against a real loopback task
  server and a dead port, worker task server, discovery parsing and
  timeout, CPU backend arithmetic/overflow).
- `tests/cluster_e2e.rs` — subprocess end-to-end test: real master +
  worker binaries on ephemeral loopback ports register, compute
  `sum-squares 1000 100 = 333833500`, list 2 workers, and shut down.
- Cross-device (PC/Android, real LAN) validation remains manual; see
  the README roadmap.
