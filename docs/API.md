# FORGE Control API

The master starts a small HTTP/JSON API alongside its TCP worker services.

## Binding and authentication

By default the API listens on `127.0.0.1:7880`, so only applications on the master machine can reach it. Localhost access does not require a token unless `FORGE_API_TOKEN` is configured.

To allow the Android companion app or a dashboard on another device to connect over a trusted private LAN, set a strong token and bind the API:

```bash
export FORGE_API_TOKEN='replace-with-a-long-random-secret'
export FORGE_API_BIND='0.0.0.0:7880'
cargo run -- master
```

Every request must then include:

```http
Authorization: Bearer replace-with-a-long-random-secret
```

The master refuses a non-loopback bind unless `FORGE_API_TOKEN` is set. The token is read when the master starts. Keep it private and do not commit it to source control.

**Transport limitation:** the current API uses plain HTTP, not TLS. Use it only on a trusted private network. Do not forward port 7880 to the public internet. Encrypted transport and secure device pairing are required before using the API on untrusted networks.

## Endpoints

- `GET /api/health`: API health and registered worker count.
- `GET /api/workers`: registered worker records.
- `GET /api/metrics`: master hardware and latest registered worker hardware reports.
- `GET /api/tasks`: task records retained by the current master process.
- `POST /api/tasks`: submit a compute task.
- `GET /api/tasks/{task_id}`: retrieve one task's state and result.

JSON request bodies are limited to 64 KiB. Requests that do not complete within ten seconds are closed. Task history is held in memory and capped at 1,000 entries; restarting the master clears it.

## Submit a task

Addition:

```bash
curl -X POST http://127.0.0.1:7880/api/tasks \
  -H 'Authorization: Bearer replace-with-a-long-random-secret' \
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

When authentication is enabled, include the bearer header on every request. The API responds with HTTP 202 and a result URL. Poll that URL until the state is `completed` or `failed`.

## Dispatch behavior

The API orders the registered workers by their current benchmark score multiplied by logical core count. It tries workers in that order, with a 20-second timeout per attempt, and moves to another worker if a connection or task attempt fails.

The current operation set is CPU-oriented. This API does not yet submit GPU tensor workloads.
