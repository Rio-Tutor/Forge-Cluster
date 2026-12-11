# FORGE Android

Native Android companion app built with Kotlin and Jetpack Compose.

## Current milestone

- Connect to a FORGE master HTTP API.
- Read master health and registered workers.
- Display worker CPU, GPU, RAM, address, and CPU benchmark.
- Refresh the cluster snapshot manually.

This first milestone is the cluster controller. Native Android worker execution and background-service lifecycle integration are separate follow-up work; this app does not claim to execute compute tasks locally yet.

## Open and build

1. Open the `android/` directory in Android Studio.
2. Use JDK 17 and allow Gradle to sync.
3. Run the `app` configuration on an Android 8.0+ device.

The project uses Android Gradle Plugin 8.7.3 and Kotlin 2.0.21.

## Connect to a master on your private LAN

On the master machine, set a strong random API token and bind the API to the LAN:

```bash
export FORGE_API_TOKEN='replace-with-a-long-random-secret'
export FORGE_API_BIND='0.0.0.0:7880'
cargo run -- master
```

Find the master's private IPv4 address and enter `http://MASTER_PRIVATE_IP:7880` in the app. Paste the same token into the app. Requests use `Authorization: Bearer <token>`.

**Network safety:** the current LAN API uses HTTP, not TLS. Use it only on a trusted private network, keep the token secret, and never forward port 7880 to the public internet. The master refuses non-loopback API binding unless `FORGE_API_TOKEN` is set.

If the API is bound to localhost (the default), other devices cannot connect. Do not disable the machine firewall globally; allow the FORGE API only on the trusted private network if needed.

## Next Android milestones

- Native worker mode using the shared Rust compute core.
- Explicit start/stop controls and foreground-service notification.
- Task submission and task history.
- Secure pairing and encrypted transport before supporting untrusted networks.
