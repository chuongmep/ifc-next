//! The reverse proxies whose `X-Forwarded-For` is believed
//! (`--trusted-proxies`), and the client's address behind them.

use super::request::text;
use axum::http::HeaderMap;
use serde::Deserialize;
use std::net::IpAddr;
use std::str::FromStr;

/// An address (`10.0.0.5`), or a network (`10.0.0.0/24`, `fd00::/64`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Network {
    addr: IpAddr,
    /// The leading bits of `addr` that an address of the network shares.
    prefix: u8,
}

impl Network {
    fn contains(&self, ip: IpAddr) -> bool {
        let shared_bits = match (self.addr, ip) {
            (IpAddr::V4(a), IpAddr::V4(b)) => (a.to_bits() ^ b.to_bits()).leading_zeros(),
            (IpAddr::V6(a), IpAddr::V6(b)) => (a.to_bits() ^ b.to_bits()).leading_zeros(),
            _ => return false,
        };
        shared_bits >= u32::from(self.prefix)
    }
}

impl FromStr for Network {
    type Err = String;

    fn from_str(s: &str) -> Result<Network, String> {
        let bad = || format!("{s:?}: an address (10.0.0.5) or a network (10.0.0.0/24)");
        let (addr, prefix) = s.split_once('/').map_or((s, None), |(a, p)| (a, Some(p)));
        let addr: IpAddr = addr.parse().map_err(|_| bad())?;
        let bits = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = prefix.map_or(Ok(bits), str::parse).map_err(|_| bad())?;
        if prefix > bits {
            return Err(bad());
        }
        Ok(Network { addr, prefix })
    }
}

/// The proxies besides those on this machine, which are always believed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(try_from = "Vec<String>")]
pub struct TrustedProxies(Vec<Network>);

impl TryFrom<Vec<String>> for TrustedProxies {
    type Error = String;

    fn try_from(list: Vec<String>) -> Result<TrustedProxies, String> {
        list.iter().map(|s| s.trim().parse()).collect::<Result<_, _>>().map(TrustedProxies)
    }
}

impl FromStr for TrustedProxies {
    type Err = String;

    /// Addresses and networks, comma separated; empty: none.
    fn from_str(s: &str) -> Result<TrustedProxies, String> {
        s.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::parse).collect::<Result<_, _>>().map(TrustedProxies)
    }
}

impl TrustedProxies {
    fn trusts(&self, ip: IpAddr) -> bool {
        ip.is_loopback() || self.0.iter().any(|n| n.contains(ip))
    }

    /// The address of the client behind a connection from `peer`. Each proxy
    /// adds the address it took the request from at the end of
    /// `X-Forwarded-For`, so the list is read from its end, for as long as
    /// the address reached is a trusted proxy: what a client wrote in the
    /// header itself stands before that, and is never read.
    pub(super) fn client_ip(&self, headers: &HeaderMap, peer: IpAddr) -> IpAddr {
        let mut ip = peer.to_canonical();
        let forwarded = headers.get_all("X-Forwarded-For").iter().rev().flat_map(|v| text(v).unwrap_or("").rsplit(','));
        for from in forwarded {
            if !self.trusts(ip) {
                break;
            }
            let Ok(from) = from.trim().parse::<IpAddr>() else { break };
            ip = from.to_canonical();
        }
        ip
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(trusted: &str, peer: &str, forwarded: &[&str]) -> String {
        let mut headers = HeaderMap::new();
        for f in forwarded {
            headers.append("X-Forwarded-For", f.parse().unwrap());
        }
        trusted.parse::<TrustedProxies>().unwrap().client_ip(&headers, peer.parse().unwrap()).to_string()
    }

    #[test]
    fn only_trusted_proxies_name_the_client() {
        // a proxy on this machine is believed without being named
        assert_eq!(client("", "127.0.0.1", &["203.0.113.7"]), "203.0.113.7");
        assert_eq!(client("", "::ffff:127.0.0.1", &["203.0.113.7"]), "203.0.113.7");
        // anyone else has to be
        assert_eq!(client("", "172.30.80.80", &["203.0.113.7"]), "172.30.80.80");
        assert_eq!(client("172.30.80.80", "172.30.80.80", &["203.0.113.7"]), "203.0.113.7");
        assert_eq!(client("172.30.80.80", "172.30.80.1", &["203.0.113.7"]), "172.30.80.1");
        assert_eq!(client("10.0.0.0/8, fd00::/64", "fd00::5", &["2001:db8::1"]), "2001:db8::1");
        // without the header, or with one that is no address: the proxy itself
        assert_eq!(client("10.0.0.0/8", "10.1.2.3", &[]), "10.1.2.3");
        assert_eq!(client("10.0.0.0/8", "10.1.2.3", &["unknown"]), "10.1.2.3");
    }

    #[test]
    fn what_the_client_wrote_is_not_read() {
        assert_eq!(client("10.0.0.5", "10.0.0.5", &["1.1.1.1, 203.0.113.7"]), "203.0.113.7");
        assert_eq!(client("10.0.0.5", "10.0.0.5", &["1.1.1.1", "203.0.113.7"]), "203.0.113.7");
        // proxies behind each other
        assert_eq!(client("10.0.0.0/24", "10.0.0.5", &["1.1.1.1, 203.0.113.7, 10.0.0.9"]), "203.0.113.7");
    }

    #[test]
    fn networks() {
        let n = |s: &str| s.parse::<Network>();
        assert!(n("10.1.0.0/16").unwrap().contains("10.1.255.1".parse().unwrap()));
        assert!(!n("10.1.0.0/16").unwrap().contains("10.2.0.1".parse().unwrap()));
        assert!(!n("0.0.0.0/0").unwrap().contains("::1".parse().unwrap()));
        assert!(n("0.0.0.0/0").unwrap().contains("8.8.8.8".parse().unwrap()));
        for bad in ["caddy", "10.0.0.0/33", "10.0.0.0/", "10.0.0/8", "::/129", "10.0.0.1/-1"] {
            assert!(n(bad).is_err(), "{bad}");
        }
        assert_eq!("".parse::<TrustedProxies>().unwrap(), TrustedProxies::default());
    }
}
