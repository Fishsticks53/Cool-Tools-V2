//! Who can reach a listening address (FR-PP-001).

use std::net::IpAddr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    /// Only this computer (127.0.0.0/8, ::1).
    Loopback,
    /// The local network: private and link-local ranges.
    Lan,
    /// Every network interface (0.0.0.0, ::).
    Wildcard,
    /// A public or otherwise routable address.
    Other,
}

impl Scope {
    pub fn label(self) -> &'static str {
        match self {
            Scope::Loopback => "This PC only",
            Scope::Lan => "Local network",
            Scope::Wildcard => "All networks",
            Scope::Other => "Public address",
        }
    }
}

pub fn classify(ip: IpAddr) -> Scope {
    let ip = match ip {
        // ::ffff:a.b.c.d behaves as the IPv4 address.
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    };
    if ip.is_loopback() {
        return Scope::Loopback;
    }
    if ip.is_unspecified() {
        return Scope::Wildcard;
    }
    match ip {
        IpAddr::V4(v4) if v4.is_private() || v4.is_link_local() => Scope::Lan,
        // 100.64.0.0/10 (carrier-grade NAT, also used by VPNs like Tailscale).
        IpAddr::V4(v4) if v4.octets()[0] == 100 && (v4.octets()[1] & 0xC0) == 64 => Scope::Lan,
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            // fc00::/7 unique local, fe80::/10 link-local.
            if (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80 {
                Scope::Lan
            } else {
                Scope::Other
            }
        }
        _ => Scope::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(a: &str) -> Scope {
        classify(a.parse().unwrap())
    }

    #[test]
    fn classifies_addresses() {
        assert_eq!(s("127.0.0.1"), Scope::Loopback);
        assert_eq!(s("127.1.2.3"), Scope::Loopback);
        assert_eq!(s("::1"), Scope::Loopback);
        assert_eq!(s("::ffff:127.0.0.1"), Scope::Loopback);
        assert_eq!(s("0.0.0.0"), Scope::Wildcard);
        assert_eq!(s("::"), Scope::Wildcard);
        assert_eq!(s("192.168.1.20"), Scope::Lan);
        assert_eq!(s("10.0.0.5"), Scope::Lan);
        assert_eq!(s("172.20.1.1"), Scope::Lan);
        assert_eq!(s("169.254.10.10"), Scope::Lan);
        assert_eq!(s("100.101.1.1"), Scope::Lan);
        assert_eq!(s("fe80::1"), Scope::Lan);
        assert_eq!(s("fd12:3456::1"), Scope::Lan);
        assert_eq!(s("8.8.8.8"), Scope::Other);
        assert_eq!(s("2001:4860::8888"), Scope::Other);
        assert_eq!(s("172.32.0.1"), Scope::Other);
    }
}
