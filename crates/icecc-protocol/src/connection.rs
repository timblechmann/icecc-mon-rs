// SPDX-License-Identifier: GPL-2.0-only
//! TCP connection to icecc scheduler with monitor protocol.

use crate::messages::Message;
use crate::{MAX_MSG_SIZE, MIN_PROTOCOL_VERSION, PROTOCOL_VERSION};
use anyhow::{Result, bail};
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::{Duration, timeout as tokio_timeout};

/// Default timeout for connecting and for each read/write during the
/// handshake and message reception.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// Trait for receiving messages from a scheduler.
/// Enables mocking in tests.
#[cfg_attr(test, mockall::automock)]
#[async_trait::async_trait]
pub trait SchedulerConnection: Send {
    /// Receive the next message from the scheduler.
    async fn recv_message(&mut self) -> Result<Message>;
}

/// Real TCP connection to an icecc scheduler.
#[derive(Debug)]
pub struct TcpSchedulerConnection {
    stream: TcpStream,
    protocol: u32,
    read_timeout: Duration,
}

impl TcpSchedulerConnection {
    /// Connect to scheduler, perform 2-round handshake, send MonLoginMsg.
    /// Uses [`DEFAULT_TIMEOUT`] for the connect and handshake I/O.
    pub async fn connect(addr: SocketAddr) -> Result<Self> {
        Self::connect_with_timeout(addr, DEFAULT_TIMEOUT).await
    }

    /// Like [`Self::connect`], but with `timeout` applied to the TCP
    /// connect and to each handshake read/write. The same timeout is
    /// stored and applied to subsequent [`SchedulerConnection::recv_message`]
    /// calls.
    pub async fn connect_with_timeout(addr: SocketAddr, timeout: Duration) -> Result<Self> {
        let mut stream = tokio_timeout(timeout, TcpStream::connect(addr))
            .await
            .map_err(|_| {
                anyhow::anyhow!("timed out connecting to {} after {:?}", addr, timeout)
            })??;

        let agreed = perform_handshake(&mut stream, timeout).await?;

        log::info!("connected to scheduler, protocol version {}", agreed);

        let login = Message::MonLogin;
        let framed = login.encode_framed();
        write_all_with_timeout(&mut stream, &framed, timeout).await?;

        Ok(Self {
            stream,
            protocol: agreed,
            read_timeout: timeout,
        })
    }

    /// Get negotiated protocol version.
    pub fn protocol_version(&self) -> u32 {
        self.protocol
    }

    /// Timeout applied to [`SchedulerConnection::recv_message`].
    pub fn read_timeout(&self) -> Duration {
        self.read_timeout
    }

    /// Read one framed message, bounded by `self.read_timeout`.
    async fn recv_message_inner(&mut self) -> Result<Message> {
        let mut len_buf = [0u8; 4];
        self.stream.read_exact(&mut len_buf).await?;
        let len = u32::from_be_bytes(len_buf);

        if len == 0 {
            bail!("zero-length message");
        }
        if len > MAX_MSG_SIZE {
            bail!("message too large: {} bytes", len);
        }

        let mut payload = vec![0u8; len as usize];
        self.stream.read_exact(&mut payload).await?;

        Message::decode(&payload)
    }
}

#[async_trait::async_trait]
impl SchedulerConnection for TcpSchedulerConnection {
    async fn recv_message(&mut self) -> Result<Message> {
        tokio_timeout(self.read_timeout, self.recv_message_inner())
            .await
            .map_err(|_| {
                anyhow::anyhow!("timed out reading message after {:?}", self.read_timeout)
            })?
    }
}

/// Pure version negotiation: the agreed version is the older of the
/// two, and must be at least [`MIN_PROTOCOL_VERSION`].
fn negotiate_version(remote_version: u32) -> Result<u32> {
    let agreed = remote_version.min(PROTOCOL_VERSION);
    if agreed < MIN_PROTOCOL_VERSION {
        bail!(
            "negotiated protocol version {} too old (minimum {})",
            agreed,
            MIN_PROTOCOL_VERSION
        );
    }
    Ok(agreed)
}

/// Two-round version handshake. Each read/write is bounded by
/// `timeout`. Returns the agreed protocol version.
async fn perform_handshake(stream: &mut TcpStream, timeout: Duration) -> Result<u32> {
    let mut buf = [0u8; 4];

    // Round 1: send our version, read remote version.
    write_all_with_timeout(stream, &PROTOCOL_VERSION.to_le_bytes(), timeout).await?;
    read_exact_with_timeout(stream, &mut buf, timeout).await?;
    let agreed = negotiate_version(u32::from_le_bytes(buf))?;

    // Round 2: write agreed version, read remote confirmation.
    write_all_with_timeout(stream, &agreed.to_le_bytes(), timeout).await?;
    read_exact_with_timeout(stream, &mut buf, timeout).await?;
    let remote_agreed = u32::from_le_bytes(buf);

    if remote_agreed != agreed {
        bail!(
            "protocol version mismatch: us={} remote={}",
            agreed,
            remote_agreed
        );
    }

    Ok(agreed)
}

async fn read_exact_with_timeout(
    stream: &mut TcpStream,
    buf: &mut [u8],
    timeout: Duration,
) -> Result<()> {
    tokio_timeout(timeout, stream.read_exact(buf))
        .await
        .map_err(|_| anyhow::anyhow!("timed out reading from scheduler after {:?}", timeout))??;
    Ok(())
}

async fn write_all_with_timeout(
    stream: &mut TcpStream,
    buf: &[u8],
    timeout: Duration,
) -> Result<()> {
    tokio_timeout(timeout, stream.write_all(buf))
        .await
        .map_err(|_| anyhow::anyhow!("timed out writing to scheduler after {:?}", timeout))??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    async fn read_u32_le(sock: &mut TcpStream) -> u32 {
        let mut buf = [0u8; 4];
        sock.read_exact(&mut buf).await.unwrap();
        u32::from_le_bytes(buf)
    }

    async fn write_u32_le(sock: &mut TcpStream, value: u32) {
        sock.write_all(&value.to_le_bytes()).await.unwrap();
    }

    /// Answer both handshake rounds with `remote_version`, confirm
    /// with `confirm`, then consume the MonLogin the client sends.
    async fn serve_handshake_and_consume_login(
        sock: &mut TcpStream,
        remote_version: u32,
        confirm: u32,
    ) {
        let client_ver = read_u32_le(sock).await;
        assert_eq!(client_ver, PROTOCOL_VERSION);
        write_u32_le(sock, remote_version).await;
        let agreed = read_u32_le(sock).await;
        assert_eq!(agreed, remote_version.min(PROTOCOL_VERSION));
        write_u32_le(sock, confirm).await;

        let mut len_buf = [0u8; 4];
        sock.read_exact(&mut len_buf).await.unwrap();
        let len = u32::from_be_bytes(len_buf);
        let mut payload = vec![0u8; len as usize];
        sock.read_exact(&mut payload).await.unwrap();
        assert_eq!(Message::decode(&payload).unwrap(), Message::MonLogin);
    }

    #[tokio::test]
    async fn test_connect_and_recv() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            serve_handshake_and_consume_login(&mut sock, PROTOCOL_VERSION, PROTOCOL_VERSION).await;

            let stats = Message::MonStats {
                host_id: 1,
                statmsg: "Name:testhost\nMaxJobs:4\n".into(),
            };
            let framed = stats.encode_framed();
            sock.write_all(&framed).await.unwrap();

            let end = Message::End.encode_framed();
            sock.write_all(&end).await.unwrap();
        });

        let mut conn = TcpSchedulerConnection::connect(addr).await.unwrap();
        assert_eq!(conn.protocol_version(), PROTOCOL_VERSION);

        let msg = conn.recv_message().await.unwrap();
        assert_eq!(
            msg,
            Message::MonStats {
                host_id: 1,
                statmsg: "Name:testhost\nMaxJobs:4\n".into()
            }
        );

        let msg = conn.recv_message().await.unwrap();
        assert_eq!(msg, Message::End);

        server.await.unwrap();
    }

    #[test]
    fn negotiate_version_accepts_and_caps() {
        assert_eq!(
            negotiate_version(PROTOCOL_VERSION).unwrap(),
            PROTOCOL_VERSION
        );
        assert_eq!(
            negotiate_version(PROTOCOL_VERSION + 5).unwrap(),
            PROTOCOL_VERSION
        );
        assert_eq!(
            negotiate_version(MIN_PROTOCOL_VERSION).unwrap(),
            MIN_PROTOCOL_VERSION
        );
    }

    #[test]
    fn negotiate_version_rejects_too_old() {
        assert!(negotiate_version(MIN_PROTOCOL_VERSION - 1).is_err());
        assert!(negotiate_version(0).is_err());
    }

    #[tokio::test]
    async fn version_mismatch_rejected() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = read_u32_le(&mut sock).await;
            write_u32_le(&mut sock, PROTOCOL_VERSION).await;
            let _ = read_u32_le(&mut sock).await;
            // Confirm with a different version than the client agreed.
            write_u32_le(&mut sock, PROTOCOL_VERSION + 1).await;
        });

        let err = TcpSchedulerConnection::connect_with_timeout(addr, Duration::from_secs(2))
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("mismatch"),
            "unexpected error: {err}"
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn too_old_version_rejected() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = read_u32_le(&mut sock).await;
            write_u32_le(&mut sock, MIN_PROTOCOL_VERSION - 1).await;
        });

        let err = TcpSchedulerConnection::connect_with_timeout(addr, Duration::from_secs(2))
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("too old"),
            "unexpected error: {err}"
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn oversize_frame_rejected() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            serve_handshake_and_consume_login(&mut sock, PROTOCOL_VERSION, PROTOCOL_VERSION).await;
            // Length prefix only: client must reject before reading a payload.
            sock.write_all(&(MAX_MSG_SIZE + 1).to_be_bytes())
                .await
                .unwrap();
        });

        let mut conn = TcpSchedulerConnection::connect(addr).await.unwrap();
        let err = conn.recv_message().await.unwrap_err();
        assert!(
            err.to_string().contains("too large"),
            "unexpected error: {err}"
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn truncated_frame_rejected() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            serve_handshake_and_consume_login(&mut sock, PROTOCOL_VERSION, PROTOCOL_VERSION).await;
            sock.write_all(&16u32.to_be_bytes()).await.unwrap();
            sock.write_all(&[1, 2, 3]).await.unwrap();
            // Dropping `sock` closes the connection mid-frame.
        });

        let mut conn = TcpSchedulerConnection::connect(addr).await.unwrap();
        assert!(conn.recv_message().await.is_err());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn zero_length_frame_rejected() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            serve_handshake_and_consume_login(&mut sock, PROTOCOL_VERSION, PROTOCOL_VERSION).await;
            sock.write_all(&0u32.to_be_bytes()).await.unwrap();
        });

        let mut conn = TcpSchedulerConnection::connect(addr).await.unwrap();
        let err = conn.recv_message().await.unwrap_err();
        assert!(
            err.to_string().contains("zero-length"),
            "unexpected error: {err}"
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn recv_message_times_out() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            serve_handshake_and_consume_login(&mut sock, PROTOCOL_VERSION, PROTOCOL_VERSION).await;
            // Never reply; client must give up on its own timeout.
            tokio::time::sleep(Duration::from_secs(30)).await;
        });

        let mut conn =
            TcpSchedulerConnection::connect_with_timeout(addr, Duration::from_millis(200))
                .await
                .unwrap();
        let started = tokio::time::Instant::now();
        assert!(conn.recv_message().await.is_err());
        assert!(started.elapsed() < Duration::from_secs(2));
        server.abort();
    }
}
