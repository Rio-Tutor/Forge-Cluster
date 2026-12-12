use std::{
    error::Error,
    net::{IpAddr, SocketAddr},
    time::Duration,
};

use tokio::{net::UdpSocket, time::timeout};

use crate::forge_warn;

const DISCOVERY_PORT: u16 = 7877;
const BEACON_PREFIX: &str = "FORGE_DISCOVERY_V1";
pub(crate) const DEFAULT_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(60);

/// Parse a discovery beacon (`FORGE_DISCOVERY_V1|<master-port>`),
/// returning the advertised master TCP port if valid.
fn parse_beacon(message: &str) -> Option<u16> {
    let port_text = message.strip_prefix(&format!("{BEACON_PREFIX}|"))?;
    match port_text.trim().parse::<u16>() {
        Ok(port) if port != 0 => Some(port),
        _ => None,
    }
}

/// Wait for a FORGE master beacon and return its TCP address plus this
/// device's LAN address as seen on the route back to that master.
/// Gives up after `DEFAULT_DISCOVERY_TIMEOUT` so a worker started with
/// no reachable master fails loudly instead of hanging silently.
pub async fn discover_master(
    worker_port: u16,
) -> Result<(SocketAddr, SocketAddr), Box<dyn Error + Send + Sync>> {
    discover_master_with_timeout(worker_port, DEFAULT_DISCOVERY_TIMEOUT).await
}

pub async fn discover_master_with_timeout(
    worker_port: u16,
    max_wait: Duration,
) -> Result<(SocketAddr, SocketAddr), Box<dyn Error + Send + Sync>> {
    let socket = UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)).await?;
    println!("Searching for FORGE masters on UDP port {DISCOVERY_PORT}...");

    let search = async {
        let mut buffer = [0_u8; 256];
        loop {
            let (length, source) = socket.recv_from(&mut buffer).await?;
            let Ok(message) = std::str::from_utf8(&buffer[..length]) else {
                continue;
            };
            let Some(master_port) = parse_beacon(message) else {
                continue;
            };

            let master_address = SocketAddr::new(source.ip(), master_port);
            let route = UdpSocket::bind("0.0.0.0:0").await?;
            route.connect(master_address).await?;
            let local_ip = route.local_addr()?.ip();

            if local_ip.is_unspecified() {
                continue;
            }
            // Loopback is accepted: a master and worker on the same host
            // advertise 127.0.0.1 to each other.

            let worker_address = SocketAddr::new(local_ip, worker_port);
            println!("Master discovered at {master_address}");
            return Ok((master_address, worker_address));
        }
    };

    match timeout(max_wait, search).await {
        Ok(result) => result,
        Err(_) => Err(format!(
            "No FORGE master beacon received within {}s on UDP port {DISCOVERY_PORT}; \
             check the master is running on this network or pass master/worker addresses manually",
            max_wait.as_secs()
        )
        .into()),
    }
}

/// Broadcast the master's presence repeatedly so workers can find it
/// without being configured with its IP address.
pub async fn broadcast_master(
    master_port: u16,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let socket = UdpSocket::bind("0.0.0.0:0").await?;
    socket.set_broadcast(true)?;
    let destination = SocketAddr::new(IpAddr::V4(std::net::Ipv4Addr::BROADCAST), DISCOVERY_PORT);
    let beacon = format!("{BEACON_PREFIX}|{master_port}");
    let mut interval = tokio::time::interval(Duration::from_secs(2));

    loop {
        interval.tick().await;
        if let Err(error) = socket.send_to(beacon.as_bytes(), destination).await {
            forge_warn!("FORGE discovery beacon failed: {error}");
        }
    }
}

/// Determine the local IPv4 address used by the default network interface.
pub async fn local_ipv4_address() -> Result<IpAddr, Box<dyn Error + Send + Sync>> {
    let socket = UdpSocket::bind("0.0.0.0:0").await?;
    // A UDP connect to a unicast documentation address selects the default
    // route without sending a packet or requiring broadcast-socket permission.
    socket.connect("192.0.2.1:9").await?;
    let address = socket.local_addr()?.ip();
    if address.is_unspecified() || address.is_loopback() {
        return Err("Could not determine a usable LAN IPv4 address".into());
    }
    Ok(address)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_beacon() {
        assert_eq!(parse_beacon("FORGE_DISCOVERY_V1|7879"), Some(7879));
        assert_eq!(parse_beacon("FORGE_DISCOVERY_V1|17879\n"), Some(17879));
    }

    #[test]
    fn rejects_malformed_beacons() {
        assert_eq!(parse_beacon(""), None);
        assert_eq!(parse_beacon("OTHER_V1|7879"), None);
        assert_eq!(parse_beacon("FORGE_DISCOVERY_V1|"), None);
        assert_eq!(parse_beacon("FORGE_DISCOVERY_V1|notaport"), None);
        assert_eq!(parse_beacon("FORGE_DISCOVERY_V1|0"), None);
        assert_eq!(parse_beacon("FORGE_DISCOVERY_V1|99999"), None);
    }

    #[tokio::test]
    async fn discovery_times_out_when_no_master_beacons() {
        let result =
            discover_master_with_timeout(7878, Duration::from_millis(150)).await;
        let error = result.unwrap_err();
        assert!(
            error.to_string().contains("No FORGE master beacon"),
            "{error}"
        );
    }
}
