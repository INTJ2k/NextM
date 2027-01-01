//! Name lookups and HTTP the way this process reaches the network: through
//! the link program when there is one (PengVIn, [`crate::link`]), directly
//! otherwise. Without a link everything here is what it was before.

use std::io;
use std::net::SocketAddr;

/// `host:port`'s addresses (blocking).
#[cfg(unix)]
pub(crate) fn lookup(host_port: &str) -> io::Result<impl Iterator<Item = SocketAddr>> {
    crate::link::lookup(host_port).map(Vec::into_iter)
}

/// `host:port`'s addresses (blocking).
#[cfg(not(unix))]
pub(crate) fn lookup(host_port: &str) -> io::Result<impl Iterator<Item = SocketAddr>> {
    std::net::ToSocketAddrs::to_socket_addrs(host_port)
}

/// `host:port`'s addresses (within a Tokio runtime).
#[cfg(unix)]
pub(crate) async fn lookup_host(host_port: &str) -> io::Result<impl Iterator<Item = SocketAddr>> {
    crate::link::lookup_async(host_port).await.map(Vec::into_iter)
}

/// `host:port`'s addresses (within a Tokio runtime).
#[cfg(not(unix))]
pub(crate) async fn lookup_host(host_port: &str) -> io::Result<impl Iterator<Item = SocketAddr>> {
    tokio::net::lookup_host(host_port).await
}

/// An HTTP agent's configuration, carried by the link when there is one.
pub(crate) trait ThroughLink {
    fn through_link(self) -> Self;
}

impl ThroughLink for ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    /// With a link, its `CONNECT` proxy; otherwise the configuration as it
    /// was (ureq's own proxy from the environment included).
    fn through_link(self) -> Self {
        #[cfg(unix)]
        if let Some(proxy) = crate::link::proxy() {
            return self.proxy(Some(proxy));
        }
        self
    }
}
