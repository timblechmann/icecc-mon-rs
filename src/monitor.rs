// SPDX-License-Identifier: GPL-2.0-only
//! Async monitor task: connects to scheduler, receives messages, sends events.

use crate::model::MonitorEvent;
use compact_str::CompactString;
use icecc_protocol::connection::SchedulerConnection;
use icecc_protocol::connection::TcpSchedulerConnection;
use icecc_protocol::messages::Message;
use std::future::Future;
use std::net::SocketAddr;
use tokio::sync::mpsc;
use tokio::time::{Duration, sleep};

/// Parse statmsg "Key:Value\n..." into key-value pairs.
///
/// Splits on the first `:` only, so values may contain `:`.
/// `str::lines` strips CRLF line endings; lines without `:` (including
/// blank lines) are skipped.
fn parse_stats(statmsg: &str) -> Vec<(CompactString, CompactString)> {
    let mut pairs = Vec::new();
    for line in statmsg.lines() {
        if let Some((k, v)) = line.split_once(':') {
            pairs.push((CompactString::new(k), CompactString::new(v)));
        }
    }
    pairs
}

/// Translate a scheduler message into a monitor event, if it carries
/// monitor-relevant data. Pure: no I/O.
///
/// `Ping`, `End`, and non-monitor messages (e.g. `MonLogin`) return
/// `None`; the receive loop handles `Ping`/`End` before calling this.
pub fn message_to_event(msg: Message) -> Option<MonitorEvent> {
    match msg {
        Message::MonStats { host_id, statmsg } => Some(MonitorEvent::HostStats {
            host_id,
            attrs: parse_stats(&statmsg),
        }),
        Message::MonGetCs {
            filename,
            job_id,
            client_id,
            ..
        } => Some(MonitorEvent::JobPending {
            job_id,
            client_id,
            filename,
        }),
        Message::MonJobBegin {
            job_id, host_id, ..
        } => Some(MonitorEvent::JobBegin { job_id, host_id }),
        Message::MonJobDone {
            job_id,
            exitcode,
            real_msec,
            user_msec,
            sys_msec,
            pfaults,
            in_compressed,
            in_uncompressed,
            out_compressed,
            out_uncompressed,
            flags,
        } => Some(MonitorEvent::JobDone {
            job_id,
            exitcode,
            real_msec,
            user_msec,
            sys_msec,
            pfaults,
            in_compressed,
            in_uncompressed,
            out_compressed,
            out_uncompressed,
            flags,
        }),
        Message::MonLocalJobBegin {
            host_id,
            job_id,
            file,
            ..
        } => Some(MonitorEvent::LocalJobBegin {
            job_id,
            host_id,
            filename: file,
        }),
        Message::JobLocalDone { job_id } => Some(MonitorEvent::JobDone {
            job_id,
            exitcode: 0,
            real_msec: 0,
            user_msec: 0,
            sys_msec: 0,
            pfaults: 0,
            in_compressed: 0,
            in_uncompressed: 0,
            out_compressed: 0,
            out_uncompressed: 0,
            flags: 0,
        }),
        Message::Ping | Message::MonLogin | Message::End => None,
    }
}

/// Next reconnect delay: double, capped at 30s.
fn next_backoff_secs(delay_secs: u64) -> u64 {
    delay_secs.saturating_mul(2).min(30)
}

/// Outcome of one connect-and-receive attempt. Distinguishes failures
/// before a connection was established from failures after, so the
/// backoff can be reset on a successful connection.
enum AttemptOutcome {
    /// Connection established, then `End` received cleanly.
    Ended,
    /// Discovery or connection factory failed; never connected.
    ConnectFailed(anyhow::Error),
    /// Connection established, then receiving failed.
    RecvFailed(anyhow::Error),
}

/// Run the monitor loop. Reconnects on failure.
pub async fn run_monitor(
    scheduler_addr: Option<SocketAddr>,
    netname: &str,
    tx: mpsc::UnboundedSender<MonitorEvent>,
) {
    run_monitor_with_factory(
        scheduler_addr,
        netname,
        tx,
        TcpSchedulerConnection::connect,
        None,
    )
    .await;
}

/// Monitor loop with an injected connection factory.
///
/// `factory` is called with the discovered scheduler address and must
/// return a future resolving to a connection or an error. Backoff
/// between attempts is 1s, 2s, 4s, capped at 30s, and resets after a
/// successful connection. `max_attempts: None` loops forever; `Some(n)`
/// stops after `n` failed attempts.
pub async fn run_monitor_with_factory<F, Fut, C>(
    scheduler_addr: Option<SocketAddr>,
    netname: &str,
    tx: mpsc::UnboundedSender<MonitorEvent>,
    mut factory: F,
    max_attempts: Option<usize>,
) where
    F: FnMut(SocketAddr) -> Fut,
    Fut: Future<Output = anyhow::Result<C>>,
    C: SchedulerConnection,
{
    let mut delay_secs: u64 = 1;
    let mut failed_attempts: usize = 0;

    loop {
        let error: Option<anyhow::Error> = match connect_and_monitor_with_factory(
            scheduler_addr,
            netname,
            &tx,
            &mut factory,
        )
        .await
        {
            AttemptOutcome::Ended => {
                // Clean disconnect: reset backoff and reconnect.
                delay_secs = 1;
                let _ = tx.send(MonitorEvent::Disconnected);
                let _ = tx.send(MonitorEvent::Log(format!(
                    "reconnecting in {delay_secs}s..."
                )));
                sleep(Duration::from_secs(delay_secs)).await;
                delay_secs = next_backoff_secs(delay_secs);
                None
            }
            AttemptOutcome::ConnectFailed(e) => Some(e),
            AttemptOutcome::RecvFailed(e) => {
                // Connection was established: reset backoff.
                delay_secs = 1;
                Some(e)
            }
        };

        if let Some(e) = error {
            let _ = tx.send(MonitorEvent::Error(format!("{e}")));
            let _ = tx.send(MonitorEvent::Disconnected);
            failed_attempts += 1;
            if max_attempts.is_some_and(|n| failed_attempts >= n) {
                break;
            }
            let _ = tx.send(MonitorEvent::Log(format!(
                "reconnecting in {delay_secs}s..."
            )));
            sleep(Duration::from_secs(delay_secs)).await;
            delay_secs = next_backoff_secs(delay_secs);
        }
    }
}

async fn connect_and_monitor_with_factory<F, Fut, C>(
    scheduler_addr: Option<SocketAddr>,
    netname: &str,
    tx: &mpsc::UnboundedSender<MonitorEvent>,
    mut factory: F,
) -> AttemptOutcome
where
    F: FnMut(SocketAddr) -> Fut,
    Fut: Future<Output = anyhow::Result<C>>,
    C: SchedulerConnection,
{
    // Discover scheduler
    let info = match icecc_protocol::discover_scheduler(netname, scheduler_addr, 5).await {
        Ok(info) => info,
        Err(e) => return AttemptOutcome::ConnectFailed(e),
    };

    let _ = tx.send(MonitorEvent::Log(format!(
        "connecting to scheduler at {}",
        info.address
    )));

    let mut conn = match factory(info.address).await {
        Ok(conn) => conn,
        Err(e) => return AttemptOutcome::ConnectFailed(e),
    };

    if tx
        .send(MonitorEvent::Connected {
            scheduler_name: CompactString::from(info.address.to_string()),
            netname: CompactString::from(info.netname.as_str()),
        })
        .is_err()
    {
        return AttemptOutcome::RecvFailed(anyhow::anyhow!("monitor event channel closed"));
    }

    // Message receive loop
    loop {
        let msg = match conn.recv_message().await {
            Ok(msg) => msg,
            Err(e) => return AttemptOutcome::RecvFailed(e),
        };
        match msg {
            Message::End => {
                let _ = tx.send(MonitorEvent::Log("received End message".into()));
                return AttemptOutcome::Ended;
            }
            Message::Ping => {
                // Ignore keepalive
            }
            msg => {
                let msg_debug = format!("{msg:?}");
                match message_to_event(msg) {
                    Some(event) => {
                        if tx.send(event).is_err() {
                            return AttemptOutcome::RecvFailed(anyhow::anyhow!(
                                "monitor event channel closed"
                            ));
                        }
                    }
                    None => {
                        let _ =
                            tx.send(MonitorEvent::Log(format!("ignoring message: {msg_debug}")));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;
    use icecc_protocol::messages::Language;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::pin::Pin;

    /// Hand-written `SchedulerConnection` fake: yields queued messages,
    /// then fails. `MockSchedulerConnection` is only generated inside
    /// the icecc-protocol crate's own tests and is not importable here,
    /// and this crate has no `async-trait` dependency, so the trait
    /// method is implemented with a manually boxed future.
    struct FakeConnection {
        messages: VecDeque<Message>,
    }

    impl SchedulerConnection for FakeConnection {
        fn recv_message<'life0, 'async_trait>(
            &'life0 mut self,
        ) -> Pin<Box<dyn Future<Output = anyhow::Result<Message>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            let result = match self.messages.pop_front() {
                Some(msg) => Ok(msg),
                None => Err(anyhow!("fake connection exhausted")),
            };
            Box::pin(async move { result })
        }
    }

    fn test_addr() -> SocketAddr {
        "127.0.0.1:8765".parse().unwrap()
    }

    fn drain(rx: &mut mpsc::UnboundedReceiver<MonitorEvent>) -> Vec<MonitorEvent> {
        let mut events = Vec::new();
        while let Ok(event) = rx.try_recv() {
            events.push(event);
        }
        events
    }

    fn log_messages(events: &[MonitorEvent]) -> Vec<&str> {
        events
            .iter()
            .filter_map(|e| match e {
                MonitorEvent::Log(msg) => Some(msg.as_str()),
                _ => None,
            })
            .collect()
    }

    fn error_messages(events: &[MonitorEvent]) -> Vec<&str> {
        events
            .iter()
            .filter_map(|e| match e {
                MonitorEvent::Error(msg) => Some(msg.as_str()),
                _ => None,
            })
            .collect()
    }

    fn is_disconnected(event: &MonitorEvent) -> bool {
        matches!(event, MonitorEvent::Disconnected)
    }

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

    #[test]
    fn test_parse_stats_value_containing_colon_preserved() {
        let m = parse_stats("Note:a:b:c\nPlatform:x86_64:unknown-linux-gnu\n");
        assert_eq!(m.len(), 2);
        assert_eq!(
            m[0],
            (CompactString::new("Note"), CompactString::new("a:b:c"))
        );
        assert_eq!(
            m[1],
            (
                CompactString::new("Platform"),
                CompactString::new("x86_64:unknown-linux-gnu")
            )
        );
    }

    #[test]
    fn test_parse_stats_crlf_input() {
        let m = parse_stats("Name:myhost\r\nMaxJobs:4\r\nSpeed:100\r\n");
        assert_eq!(m.len(), 3);
        assert_eq!(m[0].1, "myhost");
        assert_eq!(m[1].1, "4");
        assert_eq!(m[2].1, "100");
    }

    #[test]
    fn test_parse_stats_blank_lines_skipped() {
        let m = parse_stats("\nName:myhost\n\nNoColonLine\nMaxJobs:4\n\n");
        assert_eq!(m.len(), 2);
        assert_eq!(
            m[0],
            (CompactString::new("Name"), CompactString::new("myhost"))
        );
        assert_eq!(
            m[1],
            (CompactString::new("MaxJobs"), CompactString::new("4"))
        );
    }

    #[test]
    fn test_message_to_event_mon_stats() {
        let event = message_to_event(Message::MonStats {
            host_id: 7,
            statmsg: "Name:h1\nMaxJobs:4\n".into(),
        })
        .expect("MonStats maps to an event");
        match event {
            MonitorEvent::HostStats { host_id, attrs } => {
                assert_eq!(host_id, 7);
                assert_eq!(attrs.len(), 2);
                assert_eq!(
                    attrs[0],
                    (CompactString::new("Name"), CompactString::new("h1"))
                );
                assert_eq!(
                    attrs[1],
                    (CompactString::new("MaxJobs"), CompactString::new("4"))
                );
            }
            other => panic!("expected HostStats, got {other:?}"),
        }
    }

    #[test]
    fn test_message_to_event_mon_get_cs_ignores_lang() {
        let event = message_to_event(Message::MonGetCs {
            filename: "test.cpp".into(),
            lang: Language::Cxx,
            job_id: 42,
            client_id: 9,
        })
        .expect("MonGetCs maps to an event");
        match event {
            MonitorEvent::JobPending {
                job_id,
                client_id,
                filename,
            } => {
                assert_eq!(job_id, 42);
                assert_eq!(client_id, 9);
                assert_eq!(filename, "test.cpp");
            }
            other => panic!("expected JobPending, got {other:?}"),
        }
    }

    #[test]
    fn test_message_to_event_mon_job_begin() {
        let event = message_to_event(Message::MonJobBegin {
            job_id: 10,
            start_time: 1234,
            host_id: 3,
        })
        .expect("MonJobBegin maps to an event");
        match event {
            MonitorEvent::JobBegin { job_id, host_id } => {
                assert_eq!(job_id, 10);
                assert_eq!(host_id, 3);
            }
            other => panic!("expected JobBegin, got {other:?}"),
        }
    }

    #[test]
    fn test_message_to_event_mon_job_done_forwards_all_stats() {
        let event = message_to_event(Message::MonJobDone {
            job_id: 11,
            exitcode: 1,
            real_msec: 1000,
            user_msec: 800,
            sys_msec: 50,
            pfaults: 7,
            in_compressed: 500,
            in_uncompressed: 1000,
            out_compressed: 200,
            out_uncompressed: 400,
            flags: 3,
        })
        .expect("MonJobDone maps to an event");
        match event {
            MonitorEvent::JobDone {
                job_id,
                exitcode,
                real_msec,
                user_msec,
                sys_msec,
                pfaults,
                in_compressed,
                in_uncompressed,
                out_compressed,
                out_uncompressed,
                flags,
            } => {
                assert_eq!(job_id, 11);
                assert_eq!(exitcode, 1);
                assert_eq!(real_msec, 1000);
                assert_eq!(user_msec, 800);
                assert_eq!(sys_msec, 50);
                assert_eq!(pfaults, 7);
                assert_eq!(in_compressed, 500);
                assert_eq!(in_uncompressed, 1000);
                assert_eq!(out_compressed, 200);
                assert_eq!(out_uncompressed, 400);
                assert_eq!(flags, 3);
            }
            other => panic!("expected JobDone, got {other:?}"),
        }
    }

    #[test]
    fn test_message_to_event_mon_local_job_begin() {
        let event = message_to_event(Message::MonLocalJobBegin {
            host_id: 5,
            job_id: 20,
            start_time: 42,
            file: "main.c".into(),
        })
        .expect("MonLocalJobBegin maps to an event");
        match event {
            MonitorEvent::LocalJobBegin {
                job_id,
                host_id,
                filename,
            } => {
                assert_eq!(job_id, 20);
                assert_eq!(host_id, 5);
                assert_eq!(filename, "main.c");
            }
            other => panic!("expected LocalJobBegin, got {other:?}"),
        }
    }

    #[test]
    fn test_message_to_event_job_local_done_zero_stats_except_job_id() {
        let event = message_to_event(Message::JobLocalDone { job_id: 33 })
            .expect("JobLocalDone maps to an event");
        match event {
            MonitorEvent::JobDone {
                job_id,
                exitcode,
                real_msec,
                user_msec,
                sys_msec,
                pfaults,
                in_compressed,
                in_uncompressed,
                out_compressed,
                out_uncompressed,
                flags,
            } => {
                assert_eq!(job_id, 33);
                assert_eq!(exitcode, 0);
                assert_eq!(real_msec, 0);
                assert_eq!(user_msec, 0);
                assert_eq!(sys_msec, 0);
                assert_eq!(pfaults, 0);
                assert_eq!(in_compressed, 0);
                assert_eq!(in_uncompressed, 0);
                assert_eq!(out_compressed, 0);
                assert_eq!(out_uncompressed, 0);
                assert_eq!(flags, 0);
            }
            other => panic!("expected JobDone, got {other:?}"),
        }
    }

    #[test]
    fn test_message_to_event_non_monitor_messages_are_none() {
        assert!(message_to_event(Message::Ping).is_none());
        assert!(message_to_event(Message::MonLogin).is_none());
        assert!(message_to_event(Message::End).is_none());
    }

    #[test]
    fn test_next_backoff_doubles_and_caps_at_30() {
        let mut delay = 1u64;
        let mut sequence = Vec::new();
        for _ in 0..7 {
            sequence.push(delay);
            delay = next_backoff_secs(delay);
        }
        assert_eq!(sequence, vec![1, 2, 4, 8, 16, 30, 30]);
    }

    #[tokio::test]
    async fn test_factory_connect_error_emits_error_then_disconnected() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        run_monitor_with_factory(
            Some(test_addr()),
            "ICECREAM",
            tx,
            |_addr| async { Err::<FakeConnection, _>(anyhow!("boom")) },
            Some(1),
        )
        .await;

        let events = drain(&mut rx);
        assert_eq!(error_messages(&events), vec!["boom"]);
        assert_eq!(events.iter().filter(|e| is_disconnected(e)).count(), 1);
        // Error, not the old "monitor error:" Log prefix.
        assert!(
            log_messages(&events)
                .iter()
                .all(|m| !m.contains("monitor error:"))
        );
        // Final attempt: no reconnect announcement.
        assert!(
            log_messages(&events)
                .iter()
                .all(|m| !m.contains("reconnecting"))
        );
    }

    #[tokio::test]
    async fn test_factory_success_then_recv_error_emits_events_and_error() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let messages = VecDeque::from(vec![
            Message::MonStats {
                host_id: 1,
                statmsg: "Name:h1\n".into(),
            },
            Message::Ping,
            Message::MonLogin,
        ]);
        run_monitor_with_factory(
            Some(test_addr()),
            "ICECREAM",
            tx,
            move |_addr| {
                let messages = messages.clone();
                async move { Ok::<FakeConnection, anyhow::Error>(FakeConnection { messages }) }
            },
            Some(1),
        )
        .await;

        let events = drain(&mut rx);
        assert!(matches!(
            events.first(),
            Some(MonitorEvent::Log(msg)) if msg.contains("connecting to scheduler")
        ));
        assert!(
            events
                .iter()
                .any(|e| matches!(e, MonitorEvent::Connected { .. }))
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, MonitorEvent::HostStats { host_id: 1, .. }))
        );
        // Ping is silent; MonLogin is logged as ignored.
        assert_eq!(
            log_messages(&events),
            vec![
                "connecting to scheduler at 127.0.0.1:8765",
                "ignoring message: MonLogin"
            ]
        );
        assert_eq!(error_messages(&events), vec!["fake connection exhausted"]);
        assert_eq!(events.iter().filter(|e| is_disconnected(e)).count(), 1);
    }

    #[tokio::test]
    async fn test_backoff_resets_after_successful_connection() {
        enum FakeOutcome {
            ConnectError(&'static str),
            Connection(VecDeque<Message>),
        }

        let outcomes = RefCell::new(VecDeque::from(vec![
            FakeOutcome::ConnectError("first"),
            FakeOutcome::Connection(VecDeque::new()),
            FakeOutcome::ConnectError("third"),
        ]));
        let factory = move |_addr: SocketAddr| {
            let outcome = outcomes
                .borrow_mut()
                .pop_front()
                .expect("unexpected extra factory call");
            async move {
                match outcome {
                    FakeOutcome::ConnectError(msg) => Err(anyhow!(msg)),
                    FakeOutcome::Connection(messages) => Ok(FakeConnection { messages }),
                }
            }
        };

        let (tx, mut rx) = mpsc::unbounded_channel();
        run_monitor_with_factory(Some(test_addr()), "ICECREAM", tx, factory, Some(3)).await;

        let events = drain(&mut rx);
        assert_eq!(
            error_messages(&events),
            vec!["first", "fake connection exhausted", "third"]
        );
        assert_eq!(events.iter().filter(|e| is_disconnected(e)).count(), 3);
        // First failure delays 1s; the successful (then dropped) connection
        // resets backoff, so the recv failure also delays 1s, not 2s.
        // Final attempt announces no reconnect.
        assert_eq!(
            log_messages(&events)
                .iter()
                .filter(|m| m.contains("reconnecting"))
                .copied()
                .collect::<Vec<_>>(),
            vec!["reconnecting in 1s...", "reconnecting in 1s..."]
        );
    }
}
