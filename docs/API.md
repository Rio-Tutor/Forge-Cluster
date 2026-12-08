# FORGE Control API

The master starts a small HTTP/JSON API alongside its TCP worker services.

## Binding

By default the API listens on `127.0.0.1:7880`, so only applications on the master machine can reach it.

To allow a dashboard running on another machine on a trusted private LAN, set the bind address before starting the master:

```bash
FORGE_API_BIND=0.0.0.0:7880 cargo run -- master
```

This API currently has no authentication or TLS. Do not expose it to the public internet. Use it only on localhost or a trusted private network.

## Endpoints

- `GET /api/health`: API health and registered worker count.
- `GET /api/workers`: registered worker records.
- `GET /api/metrics`: master hardware and latest registered worker hardware reports, including CPU utilization where `/proc/stat` is available. CPU utilization is sampled over a short interval when each node reports its heartbeat.
- `GET /api/tasks`: task records retained by the current master process.
- `POST /api/tasks`: submit a compute task.
- `GET /api/tasks/{task_id}`: retrieve one task's state and result.

Browser clients can use CORS preflight (`OPTIONS`). JSON request bodies are limited to 64 KiB. Requests that do not complete within ten seconds are closed. Task history is held in memory and capped at 1,000 entries; restarting the master clears it.

## Submit a task

Addition:

```bash
curl -X POST http://127.0.0.1:7880/api/tasks \
  -H 'Content-Type: application/json' \
  -d '{"task_id":101,"operation":{"Add":{"a":20,"b":22}}}'
```

Multiplication:

```json
{"task_id":102,"operation":{"Multiply":{"a":6,"b":7}}}
```

Sum of squares:

```json
{"task_id":103,"operation":{"SumSquares":{"start":1,"end":1000}}}
```

The API responds with HTTP 202 and a result URL. Poll that URL until the state is `completed` or `failed`.

## Dispatch behavior

The API orders the registered workers by their current benchmark score multiplied by logical core count. It tries workers in that order, with a 20-second timeout per attempt, and moves to another worker if a connection or task attempt fails.

The current operation set is CPU-oriented. This API does not yet submit GPU tensor workloads.
