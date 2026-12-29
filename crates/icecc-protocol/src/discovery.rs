// SPDX-License-Identifier: GPL-2.0-only
//! UDP scheduler discovery.

use crate::{BROAD_BUFLEN, DEFAULT_PORT, MIN_PROTOCOL_VERSION, PROTOCOL_VERSION};
use anyhow::{Result, bail};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use tokio::net::UdpSocket;
use tokio::time::{Duration, Instant, timeout};

/// Info about a discovered scheduler.
#[derive(Debug, Clone)]
pub struct SchedulerInfo {
    pub address: SocketAddr,
    pub netname: String,
    pub protocol_version: u32,
}

/// Maximum number of broadcast attempts before giving up.
pub const MAX_DISCOVERY_ATTEMPTS: usize = 3;

/// Header of a protocol >= 38 discovery reply: 1 marker byte, then
/// big-endian version, start-time high and start-time low (`u32` each).
/// The netname follows at this offset.
const DISCOVERY_HEADER_LEN: usize = 13;
const NETNAME_OFFSET: usize = DISCOVERY_HEADER_LEN;

/// Parse a raw UDP discovery reply. Pure: no I/O.
///
/// `data` is the full datagram as received. `requested_netname` is
/// compared (case-sensitively, as before) against the packet's netname
/// when non-empty; an empty request accepts any netname.
/// `source` is the address the datagram came from; the returned
/// `SchedulerInfo` uses `source`'s IP with `port` (the scheduler port,
/// not the source's ephemeral port).
///
/// Only protocol >= 38 replies are accepted: the marker byte must be
/// the request byte (`PROTOCOL_VERSION`) plus 3, the embedded
/// big-endian version must be at least [`MIN_PROTOCOL_VERSION`], and
/// the netname must be NUL-terminated within the packet. Older formats
/// (`+1`/`+2` markers, native-endian version, different netname
/// offset/lengths) are rejected rather than misparsed.
pub fn parse_discovery_response(
    data: &[u8],
    requested_netname: &str,
    source: SocketAddr,
    port: u16,
) -> Result<SchedulerInfo> {
    if data.len() < DISCOVERY_HEADER_LEN + 1 {
        bail!(
            "discovery response too short: {} bytes (need at least {})",
            data.len(),
            DISCOVERY_HEADER_LEN + 1
        );
    }

    let expected_marker = (PROTOCOL_VERSION as u8).wrapping_add(3);
    if data[0] != expected_marker {
        bail!(
            "scheduler protocol too old (pre-v38): marker byte {} != {}",
            data[0],
            expected_marker
        );
    }

    let remote_version = u32::from_be_bytes([data[1], data[2], data[3], data[4]]);
    if remote_version < MIN_PROTOCOL_VERSION {
        bail!(
            "scheduler protocol version {} too old (minimum {})",
            remote_version,
            MIN_PROTOCOL_VERSION
        );
    }

    let Some(nul_offset) = data[NETNAME_OFFSET..].iter().position(|&b| b == 0) else {
        bail!("discovery response netname not NUL-terminated");
    };
    let discovered_netname =
        std::str::from_utf8(&data[NETNAME_OFFSET..NETNAME_OFFSET + nul_offset])?.to_owned();

    if !requested_netname.is_empty() && discovered_netname != requested_netname {
        bail!(
            "scheduler netname '{}' doesn't match requested '{}'",
            discovered_netname,
            requested_netname
        );
    }

    Ok(SchedulerInfo {
        address: SocketAddr::new(source.ip(), port),
        netname: discovered_netname,
        protocol_version: remote_version,
    })
}

/// Discover an icecc scheduler via UDP broadcast on [`DEFAULT_PORT`].
///
/// If `scheduler_addr` is Some, skip discovery and return that address directly.
/// Otherwise broadcast and wait for a reply.
pub async fn discover_scheduler(
    netname: &str,
    scheduler_addr: Option<SocketAddr>,
    timeout_secs: u64,
) -> Result<SchedulerInfo> {
    discover_scheduler_with_port(netname, scheduler_addr, timeout_secs, DEFAULT_PORT).await
}

/// Like [`discover_scheduler`], but broadcast to / report `port` instead
/// of [`DEFAULT_PORT`].
///
/// The overall wait is bounded by `timeout_secs`. The broadcast is
/// retried up to [`MAX_DISCOVERY_ATTEMPTS`] times, splitting the
/// remaining time between attempts. Malformed or mismatched replies
/// are logged and ignored: waiting continues until a valid reply
/// arrives or the deadline passes, instead of bailing on the first
/// bad packet.
pub async fn discover_scheduler_with_port(
    netname: &str,
    scheduler_addr: Option<SocketAddr>,
    timeout_secs: u64,
    port: u16,
) -> Result<SchedulerInfo> {
    if let Some(addr) = scheduler_addr {
        return Ok(SchedulerInfo {
            address: addr,
            netname: netname.to_string(),
            protocol_version: PROTOCOL_VERSION,
        });
    }

    let total = Duration::from_secs(timeout_secs);
    if total.is_zero() {
        bail!("scheduler discovery timed out");
    }

    let socket = UdpSocket::bind("0.0.0.0:0").await?;
    socket.set_broadcast(true)?;

    let broadcast_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), port);
    let discovery_packet = [PROTOCOL_VERSION as u8];
    let deadline = Instant::now() + total;

    for attempt in 0..MAX_DISCOVERY_ATTEMPTS {
        if Instant::now() >= deadline {
            break;
        }
        // Split the remaining time across the attempts left, so a
        // retry actually re-broadcasts before the deadline.
        let remaining = deadline.saturating_duration_since(Instant::now());
        let attempts_left = (MAX_DISCOVERY_ATTEMPTS - attempt) as u32;
        let attempt_deadline = Instant::now() + remaining / attempts_left;

        socket.send_to(&discovery_packet, broadcast_addr).await?;

        let mut buf = [0u8; BROAD_BUFLEN];
        while Instant::now() < attempt_deadline {
            let wait = attempt_deadline.saturating_duration_since(Instant::now());
            match timeout(wait, socket.recv_from(&mut buf)).await {
                Ok(Ok((len, src))) => {
                    match parse_discovery_response(&buf[..len], netname, src, port) {
                        Ok(info) => return Ok(info),
                        Err(e) => {
                            log::warn!("ignoring bad discovery reply from {}: {}", src, e);
                            // Keep waiting for a valid reply.
                        }
                    }
                }
                Ok(Err(e)) => {
                    log::warn!("discovery recv error: {}", e);
                    break;
                }
                Err(_) => break, // attempt slice elapsed; retry broadcast
            }
        }
    }

    bail!("scheduler discovery timed out")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    fn source() -> SocketAddr {
        "192.168.1.10:8765".parse().unwrap()
    }

    /// Well-formed protocol >= 38 reply: marker `PROTOCOL_VERSION + 3`,
    /// big-endian version, zero start time, NUL-terminated netname.
    fn make_valid_packet(netname: &str, version: u32) -> Vec<u8> {
        let mut buf = vec![0u8; BROAD_BUFLEN];
        buf[0] = (PROTOCOL_VERSION as u8) + 3;
        buf[1..5].copy_from_slice(&version.to_be_bytes());
        buf[NETNAME_OFFSET..NETNAME_OFFSET + netname.len()].copy_from_slice(netname.as_bytes());
        buf
    }

    #[test]
    fn short_packet_rejected() {
        assert!(parse_discovery_response(&[], "ICECREAM", source(), DEFAULT_PORT).is_err());
        assert!(
            parse_discovery_response(&[47, 0, 0, 0, 44], "ICECREAM", source(), DEFAULT_PORT)
                .is_err()
        );
        // Header only, no room for a NUL-terminated netname.
        let mut buf = make_valid_packet("ICECREAM", PROTOCOL_VERSION);
        buf.truncate(DISCOVERY_HEADER_LEN);
        assert!(parse_discovery_response(&buf, "ICECREAM", source(), DEFAULT_PORT).is_err());
    }

    #[test]
    fn pre_v38_rejected() {
        // `+2` marker: protocol 36/37 layout (native-endian version).
        let mut buf = make_valid_packet("ICECREAM", PROTOCOL_VERSION);
        buf[0] = (PROTOCOL_VERSION as u8) + 2;
        assert!(parse_discovery_response(&buf, "ICECREAM", source(), DEFAULT_PORT).is_err());

        // `+1` marker: protocol <= 32 layout.
        let mut buf = make_valid_packet("ICECREAM", PROTOCOL_VERSION);
        buf[0] = (PROTOCOL_VERSION as u8) + 1;
        assert!(parse_discovery_response(&buf, "ICECREAM", source(), DEFAULT_PORT).is_err());
    }

    #[test]
    fn old_version_rejected() {
        let buf = make_valid_packet("ICECREAM", MIN_PROTOCOL_VERSION - 1);
        assert!(parse_discovery_response(&buf, "ICECREAM", source(), DEFAULT_PORT).is_err());
    }

    #[test]
    fn netname_mismatch_rejected() {
        let buf = make_valid_packet("OTHER", PROTOCOL_VERSION);
        assert!(parse_discovery_response(&buf, "ICECREAM", source(), DEFAULT_PORT).is_err());
    }

    #[test]
    fn missing_nul_netname_rejected() {
        let mut buf = vec![b'A'; BROAD_BUFLEN];
        buf[0] = (PROTOCOL_VERSION as u8) + 3;
        buf[1..5].copy_from_slice(&PROTOCOL_VERSION.to_be_bytes());
        assert!(parse_discovery_response(&buf, "ICECREAM", source(), DEFAULT_PORT).is_err());
    }

    #[test]
    fn truncated_netname_rejected() {
        let mut buf = make_valid_packet("ICECREAM", PROTOCOL_VERSION);
        // Cut off inside the netname, before its NUL terminator.
        buf.truncate(NETNAME_OFFSET + 3);
        assert!(parse_discovery_response(&buf, "ICECREAM", source(), DEFAULT_PORT).is_err());
    }

    #[test]
    fn valid_packet_accepted() {
        let buf = make_valid_packet("ICECREAM", PROTOCOL_VERSION);
        let info = parse_discovery_response(&buf, "ICECREAM", source(), 9999).unwrap();
        assert_eq!(info.address.ip().to_string(), "192.168.1.10");
        assert_eq!(info.address.port(), 9999);
        assert_eq!(info.netname, "ICECREAM");
        assert_eq!(info.protocol_version, PROTOCOL_VERSION);
    }
}
