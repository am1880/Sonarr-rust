//! Binding the listeners as Kestrel does for upstream's
//! `http://{BindAddress}:{Port}` and `https://{BindAddress}:{SslPort}` URLs.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use socket2::{Domain, Protocol, Socket, Type};

/// Why the listener could not be bound.
#[derive(Debug, thiserror::Error)]
pub enum BindError {
    #[error("Failed to bind to address {scheme}://{addr}: address already in use.")]
    AddressInUse { scheme: &'static str, addr: String },

    #[error("Invalid BindAddress '{0}': expected '*' or an IP address")]
    InvalidBindAddress(String),

    #[error("Failed to bind to address {scheme}://{addr}: {source}")]
    Io {
        scheme: &'static str,
        addr: String,
        #[source]
        source: std::io::Error,
    },
}

/// Formats a socket address the way upstream logs URLs (`[::]:8989`).
pub fn display_addr(addr: &SocketAddr) -> String {
    match addr {
        SocketAddr::V4(a) => format!("{}:{}", a.ip(), a.port()),
        SocketAddr::V6(a) => format!("[{}]:{}", a.ip(), a.port()),
    }
}

/// Binds `bind_address` (`*` = every interface) on `port`.
///
/// `*` binds a dual-stack IPv6 socket (`[::]`, which also accepts IPv4),
/// falling back to `0.0.0.0` where IPv6 is unavailable (common in
/// containers), as Kestrel does for `http://*:port`.
#[cfg(test)]
pub fn bind(bind_address: &str, port: u16) -> Result<std::net::TcpListener, BindError> {
    bind_scheme("http", bind_address, port)
}

/// [`bind`] for the `scheme` listener (`http` or `https`, for messages).
pub fn bind_scheme(
    scheme: &'static str,
    bind_address: &str,
    port: u16,
) -> Result<std::net::TcpListener, BindError> {
    let trimmed = bind_address.trim();
    if trimmed.is_empty() || trimmed == "*" {
        let v6 = SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), port);
        return match bind_addr(scheme, v6, true) {
            Ok(listener) => Ok(listener),
            Err(BindError::Io { .. }) => bind_addr(
                scheme,
                SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port),
                false,
            ),
            Err(e) => Err(e),
        };
    }
    let ip: IpAddr = trimmed
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse()
        .map_err(|_| BindError::InvalidBindAddress(trimmed.to_string()))?;
    bind_addr(scheme, SocketAddr::new(ip, port), false)
}

fn bind_addr(
    scheme: &'static str,
    addr: SocketAddr,
    dual_stack: bool,
) -> Result<std::net::TcpListener, BindError> {
    let io = |source: std::io::Error| {
        let addr = display_addr(&addr);
        if source.kind() == std::io::ErrorKind::AddrInUse {
            BindError::AddressInUse { scheme, addr }
        } else {
            BindError::Io {
                scheme,
                addr,
                source,
            }
        }
    };
    let socket =
        Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP)).map_err(io)?;
    if addr.is_ipv6() {
        socket.set_only_v6(!dual_stack).map_err(io)?;
    }
    // As .NET on Unix: allow rebinding while old connections sit in TIME_WAIT
    // (it does not allow two listeners on one port on Linux).
    socket.set_reuse_address(true).map_err(io)?;
    socket.bind(&addr.into()).map_err(io)?;
    socket.listen(1024).map_err(io)?;
    socket.set_nonblocking(true).map_err(io)?;
    Ok(socket.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binds_any_and_detects_port_in_use() {
        let first = bind("*", 0).unwrap();
        let port = first.local_addr().unwrap().port();
        match bind("*", port) {
            Err(BindError::AddressInUse { scheme, addr }) => {
                assert_eq!(scheme, "http");
                assert!(addr.ends_with(&format!(":{port}")))
            }
            other => panic!("expected AddressInUse, got {other:?}"),
        }
        // IPv4 clients reach the `*` listener.
        std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    }

    #[test]
    fn binds_specific_addresses() {
        let l = bind("127.0.0.1", 0).unwrap();
        assert!(l.local_addr().unwrap().ip().is_loopback());
        assert!(matches!(
            bind("not-an-ip", 0),
            Err(BindError::InvalidBindAddress(_))
        ));
    }

    #[test]
    fn display_like_upstream() {
        assert_eq!(
            display_addr(&"[::]:8989".parse().unwrap()),
            "[::]:8989".to_string()
        );
        assert_eq!(display_addr(&"0.0.0.0:1".parse().unwrap()), "0.0.0.0:1");
    }
}
