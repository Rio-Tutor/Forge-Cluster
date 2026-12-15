# FORGE

**FORGE** is an experimental distributed-computing framework written in Rust. It coordinates a master process and CPU workers across separate devices, including Linux PCs and Android devices.

The current prototype includes IPv4 LAN master discovery, hardware profiling, worker registration and heartbeats, offline-worker expiry, CPU benchmarking, benchmark-weighted task distribution, task timeouts, retries, and TCP task execution across heterogeneous CPU architectures.

 > **Project status:** experimental developer preview on the development branch. Discovery, heartbeats, basic reconnection, benchmark-weighted scheduling, and bounded task retries are implemented but require cross-device testing. This is not production-ready.

## Features

- TCP-based master/worker communication using newline-delimited JSON messages.
- Worker registration with a hardware profile.
- Linux and Android hardware detection.
- CPU task execution through a backend abstraction.
- CPU throughput benchmark collected during worker startup.
- Benchmark-weighted chunk assignment across workers.
- Worker heartbeats every 5 seconds and stale-worker removal after 20 seconds.
- Worker re-registration when the master stops recognizing its heartbeat.
- Per-task timeout and up to three attempts, retrying on a different worker when one fails.
- Structured task-failure responses and task-ID validation at the coordinator.
- Bounded message sizes, connection/response timeouts, and registration validation on the wire.
- Bounded-concurrency task dispatch; a computation reports failure (with the failed tasks) instead of silently losing chunks.
- Unit tests across protocol, registry, scheduler, worker, discovery, and CPU backend, plus a subprocess end-to-end master/worker test.
- Concurrent task dispatch and result aggregation.
- Tested proof of concept with a Linux x86_64 PC and an Android ARM64 phone.
- Platform GPU adapter diagnostics and experimental GPU matrix multiplication on desktop backends.
- A bearer-token-protected HTTP control API for trusted private-LAN dashboards and the Android companion app.
- Initial native Android companion app built with Kotlin and Jetpack Compose.

## Architecture

- **Master:** accepts worker registrations, maintains an in-memory worker registry, and exposes an interactive scheduler console.
- **Worker:** listens for tasks, detects its hardware, optionally registers with a master, executes CPU operations, and returns results.
- **Protocol:** serializable Rust data structures encoded as JSON over TCP.
- **Scheduler:** divides the sum-of-squares range into fixed-size chunks and assigns them with smooth benchmark-weighted round-robin (at most 32 in flight). See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for protocol, lifecycle, and failure semantics.

Each device keeps its own CPU and RAM. FORGE distributes tasks over the network; it does not combine physical memory into one shared RAM pool.

## Requirements

- Rust toolchain with support for the Rust 2024 edition.
- Cargo.
- A local network connection between the master and each worker.
- TCP connectivity to the master registration port and to every worker task port.

Android builds can be run from Termux with a Rust toolchain installed.

## Build

```bash
git clone https://github.com/Rio-Tutor/Forge-Cluster.git
cd Forge-Cluster
cargo build --release
```

Run the development build with `cargo run`, or the optimized binary at `target/release/forge`.

## Run a cluster

The automatic mode uses UDP broadcast discovery on port `7877`. The master advertises its registration port; workers discover the master and determine their own LAN address for task traffic.

### 1. Start the master

On the PC:

```bash
cargo run --release -- master
```

The master listens for worker registrations on TCP port `7879` and broadcasts its presence over UDP port `7877`.

### 2. Start a worker on the PC

In a second terminal on the same PC:

```bash
cargo run --release -- worker
```

### 3. Start a worker on Android

In Termux:

```bash
cargo run --release -- worker
```

Workers search for a FORGE master automatically, then register their detected hardware profile and reachable task address.

### 4. Check workers and run a task

In the master console:

```text
list
sum-squares 1000000 10000
```

The master prints task assignments, worker responses, and the aggregated result. For the example above, the expected result is:

```text
333333833333500000
```

### Manual connection fallback

If UDP broadcast is blocked by the network, you can still provide addresses explicitly:

```bash
# Worker syntax:
cargo run --release -- worker 0.0.0.0:7878 <master-ip>:7879 <worker-ip>:7878
```

For a worker on the same machine as the master, use `127.0.0.1:7879` and `127.0.0.1:7878`.

## Network and firewall notes

FORGE currently uses TCP:

- Master registration and heartbeat listener: TCP `7879` by default.
- Master discovery beacon: UDP broadcast `7877`.
- Worker task listener: TCP `7878` by default.

Allow these ports only on the trusted local network, using your operating system's firewall. Do not expose FORGE worker or master ports directly to the public internet.

Automatic master discovery is implemented using IPv4 UDP broadcast on the local network. Networks that suppress client broadcasts may require the manual connection fallback. Address refresh after a master IP change is not guaranteed.

## Current limitations

- Worker registrations are held in memory and disappear when the master restarts.
- Automatic IPv4 LAN master discovery is implemented. UDP broadcast may be blocked by some Wi-Fi networks.
- Heartbeats and stale-worker expiry are implemented; reconnection to a master at a changed IP is not guaranteed.
- The scheduler still uses fixed-size chunks; a startup CPU microbenchmark multiplied by logical core count influences assignment weights, but does not yet provide live adaptive scheduling.
- Failed tasks are retried up to three attempts with a 20-second timeout, rotating to a different worker on retry. Task responses are checked against the submitted task ID, IDs are unique across runs of one master process, and any chunk that ultimately fails makes the whole computation report failure with the failed tasks listed. The demonstrated operations are deterministic and safe to retry; future side-effecting operations will need task deduplication before retries can be generalized.
- Vulkan GPU adapter diagnostics are available through `forge gpu-info`. This confirms whether the runtime exposes a Vulkan adapter, but GPU task execution and GPU-aware scheduling are not implemented yet.
- The current task set is small and experimental; `sum-squares` is the demonstrated distributed workload.
- Worker TCP registration and task ports do not yet have authentication or encryption. The HTTP control API supports bearer-token authentication, but currently uses plain HTTP. Keep all FORGE services on a trusted private network and do not expose them to the public internet.
- Linux and Android hardware detection are implemented. Other operating systems use a generic fallback profile and have not been validated as release targets.

## Roadmap

1. Validate discovery, heartbeat, and reconnection behavior across more networks and operating systems.
2. Dynamic chunk sizing and live workload monitoring.
3. Stronger task identity and deduplication for safe retries.
4. Persistent cluster state and richer diagnostics.
5. Implement and validate a Vulkan compute backend on Linux and Android.
6. Add GPU benchmarking and CPU/GPU-aware scheduling with safe CPU fallback.


## Android companion app

The native Android project lives in `android/` and uses Kotlin + Jetpack Compose.

The first app milestone connects to the master's HTTP API and displays cluster health, registered workers, CPU/GPU information, RAM, and benchmark scores. Open the `android/` directory in Android Studio with JDK 17.

For private-LAN access, configure `FORGE_API_TOKEN` and `FORGE_API_BIND=0.0.0.0:7880` on the master. See [docs/API.md](docs/API.md) for the authentication setup and network limitations.

The Android app is currently a cluster controller. Native Android worker mode, foreground-service lifecycle handling, and local compute integration are planned follow-ups; they are not implemented by this first UI milestone.

## Contributing

Issues and pull requests are welcome. The project is under active development, so APIs and protocol details may change between versions.

## License

Apache-2.0. See [LICENSE](LICENSE).


## Backend tests

```bash
cargo test
```

This runs unit tests for the CPU backend (arithmetic, invalid ranges,
overflow), protocol validation and message framing limits, the worker
registry, scheduler planning/weighted assignment/retry execution
(including against a real loopback task server and a dead port),
worker task serving, discovery parsing/timeout, and an end-to-end
test (`tests/cluster_e2e.rs`) that spawns real master and worker
binaries on ephemeral ports and verifies a distributed
`sum-squares 1000 100` result. These do not replace cross-device
integration tests on a real LAN.

Set `FORGE_LOG=warn` (or `error`/`debug`) to filter operational
diagnostics on stderr; the master console output is unaffected.

## GPU diagnostics

Run the following command on each device to check whether FORGE can see a Vulkan adapter:

```bash
cargo run -- gpu-info
```

This currently reports adapter and compute-limit information only. A detected adapter does not yet mean FORGE can execute distributed tasks on the GPU. GPU execution will be enabled only after the compute backend is implemented and validated on both Linux and Android.

## Master as a compute node

The master machine contributes CPU compute automatically. Starting `forge master`
starts both the coordinator and its own compute task server, benchmarks the
master CPU, and registers the master in the same worker registry used by
remote devices. Remote workers can then be scheduled alongside the master.

Default ports:
- TCP `7879`: master registration and heartbeat listener
- UDP `7877`: LAN discovery beacon
- TCP `7878`: master compute task server

Do not start a separate worker process on the same machine using the default
compute port while the master is running. The master already hosts that
machine's compute worker. Both binds are configurable if needed:
`forge master [registration-bind-ip:port] [master-task-bind-ip:port]`
(e.g. `forge master 0.0.0.0:7879 127.0.0.1:17878` for testing).

## Local AI inference (first milestone)

FORGE can send a prompt to a locally running server that implements the OpenAI-compatible chat-completions API, such as `llama.cpp`'s `llama-server`. The model runtime handles tokenization and generation; FORGE handles the client request. This first milestone is single-runtime inference, not distributed model execution.

Start a model server bound to loopback on port 8080, then run:

```bash
cargo run -- ai run <model-id> "Explain how FORGE works"
```

For a server on another trusted host, supply its base URL:

```bash
cargo run -- ai run http://127.0.0.1:8080 <model-id> "Hello from FORGE"
```

If the server requires a bearer token, set `FORGE_AI_API_KEY` in the environment. Keep the inference server on loopback or a trusted private network; do not expose an unauthenticated model endpoint to the public internet. The initial client uses non-streaming responses and a 512-token output limit. Model discovery, worker registration of AI capabilities, streaming, and cluster routing are follow-up milestones.
