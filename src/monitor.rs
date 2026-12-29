// SPDX-License-Identifier: GPL-2.0-only
//! Async monitor task: connects to scheduler, receives messages, sends events.

use crate::model::MonitorEvent;
use compact_str::CompactString;
use icecc_protocol::connection::SchedulerConnection;
use icecc_protocol::connection::TcpSchedulerConnection;
use icecc_protocol::messages::Message;
use std::net::SocketAddr;
use tokio::sync::mpsc;
use tokio::time::{Duration, sleep};

/// Parse statmsg "Key:Value\n..." into key-value pairs.
fn parse_stats(statmsg: &str) -> Vec<(CompactString, CompactString)> {
    let mut pairs = Vec::new();
    for line in statmsg.lines() {
        if let Some((k, v)) = line.split_once(':') {
            pairs.push((CompactString::new(k), CompactString::new(v)));
        }
    }
    pairs
}

/// Run the monitor loop. Reconnects on failure.
pub async fn run_monitor(
    scheduler_addr: Option<SocketAddr>,
    netname: &str,
    tx: mpsc::UnboundedSender<MonitorEvent>,
) {
    loop {
        let result = connect_and_monitor(scheduler_addr, netname, &tx).await;
        if let Err(e) = result {
            let _ = tx.send(MonitorEvent::Log(format!("monitor error: {}", e)));
        }
        let _ = tx.send(MonitorEvent::Disconnected);
        let _ = tx.send(MonitorEvent::Log("reconnecting in 5s...".into()));
        sleep(Duration::from_secs(5)).await;
    }
}

async fn connect_and_monitor(
    scheduler_addr: Option<SocketAddr>,
    netname: &str,
    tx: &mpsc::UnboundedSender<MonitorEvent>,
) -> anyhow::Result<()> {
    // Discover scheduler
    let info = icecc_protocol::discover_scheduler(netname, scheduler_addr, 5).await?;

    let _ = tx.send(MonitorEvent::Log(format!(
        "connecting to scheduler at {}",
        info.address
    )));

    let mut conn = TcpSchedulerConnection::connect(info.address).await?;

    tx.send(MonitorEvent::Connected {
        scheduler_name: CompactString::from(info.address.to_string()),
        netname: CompactString::from(info.netname.as_str()),
    })?;

    // Message receive loop
    loop {
        let msg = conn.recv_message().await?;
        match msg {
            Message::MonStats { host_id, statmsg } => {
                let attrs = parse_stats(&statmsg);
                tx.send(MonitorEvent::HostStats { host_id, attrs })?;
            }
            Message::MonGetCs {
                filename,
                job_id,
                client_id,
                ..
            } => {
                tx.send(MonitorEvent::JobPending {
                    job_id,
                    client_id,
                    filename,
                })?;
            }
            Message::MonJobBegin {
                job_id, host_id, ..
            } => {
                tx.send(MonitorEvent::JobBegin { job_id, host_id })?;
            }
            Message::MonJobDone { job_id, .. } => {
                tx.send(MonitorEvent::JobDone { job_id })?;
            }
            Message::MonLocalJobBegin {
                host_id,
                job_id,
                file,
                ..
            } => {
                tx.send(MonitorEvent::LocalJobBegin {
                    job_id,
                    host_id,
                    filename: file,
                })?;
            }
            Message::JobLocalDone { job_id } => {
                tx.send(MonitorEvent::JobDone { job_id })?;
            }
            Message::End => {
                let _ = tx.send(MonitorEvent::Log("received End message".into()));
                return Ok(());
            }
            Message::Ping => {
                // Ignore keepalive
            }
            _ => {
                let _ = tx.send(MonitorEvent::Log(format!("ignoring message: {:?}", msg)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_stats() {
        let s = "Name:myhost\nMaxJobs:4\nSpeed:100\nIP:10.0.0.1\n";
        let m = parse_stats(s);
        assert_eq!(m[0].1, "myhost");
        assert_eq!(m[1].1, "4");
        assert_eq!(m[2].1, "100");
        assert_eq!(m[3].1, "10.0.0.1");
    }

    #[test]
    fn test_parse_stats_empty() {
        let m = parse_stats("");
        assert!(m.is_empty());
    }
}
