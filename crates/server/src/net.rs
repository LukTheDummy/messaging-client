use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use axum::extract::connect_info::Connected;
use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use axum::serve::{IncomingStream, Listener};
use socket2::{Domain, Protocol, SockRef, Socket, TcpKeepalive, Type};
use tokio::net::{TcpListener, TcpStream};
use tracing::warn;

use crate::AppContext;

/// Managed TCP listener tuned for port-forwarded / NAT environments:
/// large listen backlog (1024), `SO_REUSEADDR`, `TCP_NODELAY`, OS TCP keepalive probes,
/// and resilient transient-accept error handling.
pub struct ManagedTcpListener {
    inner: TcpListener,
    tcp_keepalive_secs: u64,
}

impl ManagedTcpListener {
    pub async fn bind(addr: &str, tcp_keepalive_secs: u64) -> io::Result<Self> {
        let mut addrs = tokio::net::lookup_host(addr).await?;
        let mut last_err = None;
        for sock_addr in addrs.by_ref() {
            match bind_socket2(sock_addr) {
                Ok(listener) => {
                    return Ok(Self {
                        inner: listener,
                        tcp_keepalive_secs: tcp_keepalive_secs.max(5),
                    });
                }
                Err(err) => last_err = Some(err),
            }
        }
        Err(last_err.unwrap_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Could not resolve bind address '{addr}'"),
            )
        }))
    }

    pub fn from_tokio(listener: TcpListener, tcp_keepalive_secs: u64) -> Self {
        Self {
            inner: listener,
            tcp_keepalive_secs: tcp_keepalive_secs.max(5),
        }
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.inner.local_addr()
    }

    fn configure_stream(&self, stream: &TcpStream) {
        let _ = stream.set_nodelay(true);
        let sock_ref = SockRef::from(stream);
        let keepalive = TcpKeepalive::new()
            .with_time(Duration::from_secs(self.tcp_keepalive_secs))
            .with_interval(Duration::from_secs(10));
        let _ = sock_ref.set_tcp_keepalive(&keepalive);
    }
}

fn bind_socket2(addr: SocketAddr) -> io::Result<TcpListener> {
    let socket = Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP))?;
    if addr.is_ipv6() {
        let _ = socket.set_only_v6(false);
    }
    socket.set_reuse_address(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&addr.into())?;
    socket.listen(1024)?;
    let std_listener: std::net::TcpListener = socket.into();
    TcpListener::from_std(std_listener)
}

impl Listener for ManagedTcpListener {
    type Io = TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            match self.inner.accept().await {
                Ok((stream, addr)) => {
                    self.configure_stream(&stream);
                    return (stream, addr);
                }
                Err(err) => {
                    if !is_transient_accept_error(&err) {
                        warn!(error = %err, "TCP accept error; retrying");
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.inner.local_addr()
    }
}

fn is_transient_accept_error(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::Interrupted
            | io::ErrorKind::WouldBlock
    )
}

/// Connection info adapter for `ManagedTcpListener`.
#[derive(Clone, Copy, Debug)]
pub struct PeerAddr(pub SocketAddr);

impl<'a> Connected<IncomingStream<'a, ManagedTcpListener>> for PeerAddr {
    fn connect_info(target: IncomingStream<'a, ManagedTcpListener>) -> Self {
        Self(*target.remote_addr())
    }
}

/// Extracts the caller's client IP address from `ConnectInfo<PeerAddr>` or `ConnectInfo<SocketAddr>`,
/// optionally honoring `X-Forwarded-For` / `X-Real-IP` when `trust_proxy = true`.
/// Falls back to `127.0.0.1` in `tower::ServiceExt::oneshot` test contexts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientIp(pub IpAddr);

impl FromRequestParts<AppContext> for ClientIp {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppContext,
    ) -> Result<Self, Self::Rejection> {
        let peer_ip = parts
            .extensions
            .get::<ConnectInfo<PeerAddr>>()
            .map(|ci| ci.0 .0.ip())
            .or_else(|| {
                parts
                    .extensions
                    .get::<ConnectInfo<SocketAddr>>()
                    .map(|ci| ci.0.ip())
            })
            .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));

        if state.settings.trust_proxy {
            if let Some(xff) = parts
                .headers
                .get("x-forwarded-for")
                .and_then(|v| v.to_str().ok())
            {
                for part in xff.split(',') {
                    if let Ok(ip) = part.trim().parse::<IpAddr>() {
                        return Ok(ClientIp(ip));
                    }
                }
            }
            if let Some(real_ip) = parts
                .headers
                .get("x-real-ip")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<IpAddr>().ok())
            {
                return Ok(ClientIp(real_ip));
            }
        }

        Ok(ClientIp(peer_ip))
    }
}
