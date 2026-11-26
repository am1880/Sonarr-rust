//! Client address rules: upstream `IPAddressExtensions` (local / CGNAT
//! ranges), `IPNetworkParser` (`TrustedNetworks` entries) and ASP.NET's
//! `ForwardedHeadersMiddleware` (`X-Forwarded-For` / `-Proto` / `-Host`
//! with `ForwardLimit = null`).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use axum::http::HeaderMap;

/// A CIDR network (`TrustedNetworks` entry).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpNetwork {
    pub addr: IpAddr,
    pub prefix: u8,
}

impl IpNetwork {
    /// Parses `"192.168.1.0/24"`, `"fd00::/8"` or a bare address (full-length
    /// prefix).
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let (addr, prefix) = match s.split_once('/') {
            Some((a, p)) => (a.trim(), Some(p.trim().parse::<u8>().ok()?)),
            None => (s, None),
        };
        let addr: IpAddr = addr.parse().ok()?;
        let addr = unmap(addr);
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = prefix.unwrap_or(max);
        (prefix <= max).then_some(Self { addr, prefix })
    }

    /// Parses upstream's comma-separated `TrustedNetworks` setting,
    /// skipping invalid entries (upstream logs and ignores them).
    pub fn parse_list(s: &str) -> Vec<Self> {
        s.split(',')
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .filter_map(|e| {
                let parsed = Self::parse(e);
                if parsed.is_none() {
                    tracing::warn!(
                        "Invalid trusted network '{e}', forwarded headers from it will not be trusted"
                    );
                }
                parsed
            })
            .collect()
    }

    /// Whether `ip` lies in this network.
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.addr, unmap(ip)) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                let mask = if self.prefix == 0 {
                    0
                } else {
                    u32::MAX << (32 - u32::from(self.prefix))
                };
                u32::from(net) & mask == u32::from(ip) & mask
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => {
                let mask = if self.prefix == 0 {
                    0
                } else {
                    u128::MAX << (128 - u32::from(self.prefix))
                };
                u128::from(net) & mask == u128::from(ip) & mask
            }
            _ => false,
        }
    }
}

/// Maps an IPv4-mapped IPv6 address (`::ffff:1.2.3.4`) back to IPv4.
pub fn unmap(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
        v4 => v4,
    }
}

/// Upstream `IsLocalAddress`: loopback, RFC 1918, IPv4 link-local, IPv6
/// link-local (`fe80::/10`), unique-local (`fc00::/7`) and site-local
/// (`fec0::/10`).
pub fn is_local_address(ip: IpAddr) -> bool {
    let ip = unmap(ip);
    if ip.is_loopback() {
        return true;
    }
    match ip {
        IpAddr::V4(v4) => is_local_ipv4(v4),
        IpAddr::V6(v6) => is_local_ipv6(v6),
    }
}

fn is_local_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    (a == 169 && b == 254)
        || a == 10
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 168)
}

fn is_local_ipv6(ip: Ipv6Addr) -> bool {
    let first = ip.segments()[0];
    let link_local = first & 0xffc0 == 0xfe80;
    let unique_local = first & 0xfe00 == 0xfc00;
    let site_local = first & 0xffc0 == 0xfec0;
    link_local || unique_local || site_local
}

/// Upstream `IsCgnatIpAddress`: `100.64.0.0/10` (IPv4 only).
pub fn is_cgnat_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            a == 100 && (64..=127).contains(&b)
        }
        IpAddr::V6(_) => false,
    }
}

/// The request's client as seen after ASP.NET's forwarded-headers
/// processing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClientInfo {
    /// Remote address after applying trusted `X-Forwarded-For` entries
    /// (IPv4-mapped addresses unmapped, as upstream `GetRemoteIP`).
    pub remote_ip: Option<IpAddr>,
    /// `X-Forwarded-For` entries that were not consumed. Upstream treats the
    /// client address as unknown (`IsClientAddressKnown == false`) while the
    /// header is still present.
    pub unconsumed_forwarded_for: bool,
    /// Scheme after `X-Forwarded-Proto` (`http` by default).
    pub scheme: String,
    /// Host after `X-Forwarded-Host`, else the `Host` header.
    pub host: Option<String>,
}

impl ClientInfo {
    /// `IsClientAddressKnown`.
    pub fn address_known(&self) -> bool {
        !self.unconsumed_forwarded_for
    }

    /// Applies forwarded headers: walking `X-Forwarded-For` right to left,
    /// each entry is accepted while the current remote address is loopback
    /// or in `trusted`. Stops (keeping the rest) at the first untrusted hop;
    /// an unparsable entry aborts processing with no changes, as ASP.NET
    /// does.
    pub fn resolve(
        peer: Option<SocketAddr>,
        headers: &HeaderMap,
        trusted: &[crate::net::IpNetwork],
    ) -> Self {
        let mut info = ClientInfo {
            remote_ip: peer.map(|p| unmap(p.ip())),
            unconsumed_forwarded_for: false,
            scheme: "http".to_string(),
            host: header_str(headers, "host").map(str::to_string),
        };

        let forwarded_for = header_values(headers, "x-forwarded-for");
        if forwarded_for.is_empty() {
            return info;
        }
        let protos = header_values(headers, "x-forwarded-proto");
        let hosts = header_values(headers, "x-forwarded-host");

        let mut current = info.remote_ip;
        let mut consumed = 0usize;
        let mut proto = None;
        let mut host = None;
        for (i, entry) in forwarded_for.iter().enumerate().rev() {
            let Some(ip) = current else { break };
            if !crate::config::is_trusted_proxy(ip, trusted) {
                break;
            }
            let Some(parsed) = parse_forwarded_ip(entry) else {
                // Unparsable entry: ASP.NET stops without applying anything.
                info.unconsumed_forwarded_for = true;
                return info;
            };
            current = Some(unmap(parsed));
            consumed += 1;
            // Proto/host entries align with the end of the list.
            let from_end = forwarded_for.len() - 1 - i;
            if let Some(p) = protos
                .len()
                .checked_sub(from_end + 1)
                .and_then(|j| protos.get(j))
            {
                proto = Some(p.clone());
            }
            if let Some(h) = hosts
                .len()
                .checked_sub(from_end + 1)
                .and_then(|j| hosts.get(j))
            {
                host = Some(h.clone());
            }
        }
        if consumed > 0 {
            info.remote_ip = current;
            if let Some(p) = proto {
                info.scheme = p;
            }
            if let Some(h) = host {
                info.host = Some(h);
            }
        }
        info.unconsumed_forwarded_for = consumed < forwarded_for.len();
        info
    }
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// All comma-separated values of every instance of a header.
fn header_values(headers: &HeaderMap, name: &str) -> Vec<String> {
    headers
        .get_all(name)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .collect()
}

/// Parses an `X-Forwarded-For` entry: `1.2.3.4`, `1.2.3.4:80`, `::1`,
/// `[::1]:80`.
fn parse_forwarded_ip(entry: &str) -> Option<IpAddr> {
    let entry = entry.trim();
    if let Ok(ip) = entry.parse::<IpAddr>() {
        return Some(ip);
    }
    if let Ok(sock) = entry.parse::<SocketAddr>() {
        return Some(sock.ip());
    }
    entry
        .strip_prefix('[')
        .and_then(|e| e.strip_suffix(']'))
        .and_then(|e| e.parse::<IpAddr>().ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    // Port of upstream `IPAddressExtensionsFixture`-style cases.
    #[test]
    fn local_addresses() {
        for local in [
            "127.0.0.1",
            "10.0.0.1",
            "10.255.255.255",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.0.1",
            "::1",
            "fe80::1",
            "fc00::1",
            "fd12:3456::1",
            "fec0::1",
            "::ffff:192.168.1.1",
        ] {
            assert!(is_local_address(ip(local)), "{local} should be local");
        }
        for public in [
            "1.1.1.1",
            "172.32.0.1",
            "172.15.0.1",
            "100.64.0.1",
            "2001:db8::1",
            "8.8.8.8",
        ] {
            assert!(
                !is_local_address(ip(public)),
                "{public} should not be local"
            );
        }
    }

    // Port of upstream `IPAddressExtensionsFixture`.
    #[test]
    fn upstream_ip_address_extensions_fixture() {
        for local in ["::1", "10.64.5.1", "127.0.0.1", "172.16.0.1", "192.168.5.1"] {
            assert!(is_local_address(ip(local)), "{local}");
        }
        for public in [
            "1.2.3.4",
            "172.55.0.1",
            "192.55.0.1",
            "100.64.0.1",
            "100.127.255.254",
        ] {
            assert!(!is_local_address(ip(public)), "{public}");
        }
        for cgnat in ["100.64.0.1", "100.127.255.254", "100.100.100.100"] {
            assert!(is_cgnat_address(ip(cgnat)), "{cgnat}");
        }
        for other in ["1.2.3.4", "192.168.5.1", "100.63.255.255", "100.128.0.0"] {
            assert!(!is_cgnat_address(ip(other)), "{other}");
        }
    }

    #[test]
    fn cgnat_addresses() {
        assert!(is_cgnat_address(ip("100.64.0.1")));
        assert!(is_cgnat_address(ip("100.127.255.255")));
        assert!(!is_cgnat_address(ip("100.128.0.1")));
        assert!(!is_cgnat_address(ip("100.63.0.1")));
    }

    #[test]
    fn networks() {
        let n = IpNetwork::parse("192.168.0.0/16").unwrap();
        assert!(n.contains(ip("192.168.4.5")));
        assert!(!n.contains(ip("192.169.0.1")));
        let one = IpNetwork::parse("10.1.2.3").unwrap();
        assert_eq!(one.prefix, 32);
        assert!(IpNetwork::parse("10.0.0.0/33").is_none());
        assert!(IpNetwork::parse("fd00::/8")
            .unwrap()
            .contains(ip("fd12::1")));
        assert_eq!(IpNetwork::parse_list("10.0.0.0/8, nope ,::1").len(), 2);
    }

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.append(*k, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn forwarded_for_from_loopback_proxy_is_consumed() {
        let peer: SocketAddr = "127.0.0.1:5000".parse().unwrap();
        let info = ClientInfo::resolve(
            Some(peer),
            &headers(&[
                ("x-forwarded-for", "203.0.113.9"),
                ("x-forwarded-proto", "https"),
            ]),
            &[],
        );
        assert_eq!(info.remote_ip, Some(ip("203.0.113.9")));
        assert!(info.address_known());
        assert_eq!(info.scheme, "https");
    }

    #[test]
    fn forwarded_for_from_untrusted_peer_is_left() {
        let peer: SocketAddr = "192.168.1.20:5000".parse().unwrap();
        let info = ClientInfo::resolve(
            Some(peer),
            &headers(&[("x-forwarded-for", "192.168.1.5")]),
            &[],
        );
        assert_eq!(info.remote_ip, Some(ip("192.168.1.20")));
        assert!(!info.address_known());
    }

    #[test]
    fn forwarded_chain_through_trusted_network() {
        let peer: SocketAddr = "172.18.0.2:5000".parse().unwrap();
        let trusted = IpNetwork::parse_list("172.18.0.0/16");
        let info = ClientInfo::resolve(
            Some(peer),
            &headers(&[("x-forwarded-for", "8.8.8.8, 172.18.0.5")]),
            &trusted,
        );
        // 172.18.0.5 is trusted too, so 8.8.8.8 is consumed as well.
        assert_eq!(info.remote_ip, Some(ip("8.8.8.8")));
        assert!(info.address_known());

        let info = ClientInfo::resolve(
            Some(peer),
            &headers(&[("x-forwarded-for", "10.0.0.1, 8.8.8.8")]),
            &trusted,
        );
        // 8.8.8.8 is not a trusted proxy: stop there.
        assert_eq!(info.remote_ip, Some(ip("8.8.8.8")));
        assert!(!info.address_known());
    }
}
