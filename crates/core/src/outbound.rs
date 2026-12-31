//! What the program may call when a user typed the address: HTTPS only, and never this
//! computer, its network or a metadata service of a cloud.
//!
//! [`https_address`] checks what is typed. It is not enough: a name can point anywhere. The
//! network adapter of the program applies [`is_public`] to each address that the name
//! resolves to, and connects to those addresses only.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::{Error, Result};

const ADDRESS: usize = 500;

/// Whether an address belongs to the public internet. Everything else is refused.
pub fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => public_v4(address),
        IpAddr::V6(address) => public_v6(address),
    }
}

fn public_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, d] = address.octets();
    let refused = a == 0
        || a == 10
        || a == 127
        // Multicast, reserved and broadcast.
        || a >= 224
        // Shared address space of providers, RFC 6598.
        || a == 100 && (64..128).contains(&b)
        // Link local, with the metadata services of the clouds.
        || a == 169 && b == 254
        || a == 172 && (16..32).contains(&b)
        || a == 192 && b == 168
        || a == 192 && b == 0 && (c == 0 || c == 2)
        || a == 192 && b == 88 && c == 99
        || a == 198 && (b == 18 || b == 19)
        || a == 198 && b == 51 && c == 100
        || a == 203 && b == 0 && c == 113
        // The host service of Azure answers on an address that looks public.
        || [a, b, c, d] == [168, 63, 129, 16];
    !refused
}

fn public_v6(address: Ipv6Addr) -> bool {
    // An IPv4 address inside an IPv6 one is judged as IPv4.
    if let Some(inner) = address.to_ipv4_mapped() {
        return public_v4(inner);
    }
    let s = address.segments();
    let inner = |high: u16, low: u16| {
        let ([a, b], [c, d]) = (high.to_be_bytes(), low.to_be_bytes());
        public_v4(Ipv4Addr::new(a, b, c, d))
    };
    // NAT64, RFC 6052.
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return inner(s[6], s[7]);
    }
    // Only global unicast is allowed: loopback, unique local, link local and multicast
    // are all outside 2000::/3.
    if s[0] & 0xe000 != 0x2000 {
        return false;
    }
    // Protocol assignments with Teredo, and the documentation ranges.
    if s[0] == 0x2001 && (s[1] < 0x200 || s[1] == 0x0db8) || s[0] == 0x3fff && s[1] < 0x1000 {
        return false;
    }
    // 6to4 carries an IPv4 address.
    s[0] != 0x2002 || inner(s[1], s[2])
}

fn refused(why: &str) -> Error {
    Error::Invalid(format!("Adresa nu este permisă: {why}"))
}

/// Checks an address that a user typed and gives it with its host.
pub fn https_address(typed: &str) -> Result<(String, String)> {
    checked(typed).map(|(address, host, _)| (address, host))
}

/// The host and the port of an address: another port is another server.
pub(crate) fn https_server(typed: &str) -> Result<(String, u16)> {
    checked(typed).map(|(_, host, port)| (host, port))
}

fn checked(typed: &str) -> Result<(String, String, u16)> {
    let typed = typed.trim();
    if typed.len() > ADDRESS || !typed.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(refused("are spații sau este prea lungă"));
    }
    let scheme = typed.get(..8).unwrap_or_default();
    if !scheme.eq_ignore_ascii_case("https://") {
        return Err(refused("începe cu https://"));
    }
    if typed.contains(['#', '\\']) {
        return Err(refused("nu conține # sau \\"));
    }
    let authority = typed[8..].split(['/', '?']).next().unwrap_or_default();
    if authority.contains('@') {
        return Err(refused("numele și parola nu se scriu în adresă"));
    }
    let (host, port) = match authority.strip_prefix('[') {
        Some(rest) => {
            let (host, after) = rest
                .split_once(']')
                .ok_or_else(|| refused("gazdă greșită"))?;
            let port = match after {
                "" => None,
                _ => Some(
                    after
                        .strip_prefix(':')
                        .ok_or_else(|| refused("gazdă greșită"))?,
                ),
            };
            (host.to_ascii_lowercase(), port)
        }
        None => {
            let (host, port) = match authority.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (authority, None),
            };
            let name = host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_');
            if !name {
                return Err(refused("gazdă greșită"));
            }
            (host.to_ascii_lowercase(), port)
        }
    };
    let port = match port.map(str::parse::<u16>) {
        None => 443,
        Some(Ok(port)) if port > 0 => port,
        Some(_) => return Err(refused("port greșit")),
    };
    if host.is_empty() {
        return Err(refused("lipsește gazda"));
    }
    if let Ok(address) = host.parse::<IpAddr>() {
        if !is_public(address) {
            return Err(refused("este o adresă locală sau rezervată"));
        }
    } else {
        let name = host.trim_end_matches('.');
        let local = ["localhost", "local", "internal", "home.arpa"]
            .iter()
            .any(|end| name == *end || name.ends_with(&format!(".{end}")));
        if local || !name.contains('.') {
            return Err(refused("este un nume din rețeaua locală"));
        }
    }
    Ok((typed.to_owned(), host, port))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_public_addresses() {
        for address in [
            "0.0.0.0",
            "10.1.2.3",
            "100.64.0.1",
            "100.100.100.200",
            "127.0.0.1",
            "127.255.255.254",
            "169.254.169.254",
            "168.63.129.16",
            "172.16.0.1",
            "172.31.255.255",
            "192.0.0.192",
            "192.168.1.1",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "64:ff9b::a9fe:a9fe",
            "64:ff9b:1::1",
            "fc00::1",
            "fd00:ec2::254",
            "fe80::1",
            "ff02::1",
            "2001::1",
            "2001:db8::1",
            "2002:7f00:1::",
        ] {
            assert!(!is_public(address.parse().unwrap()), "{address}");
        }
        for address in [
            "1.1.1.1",
            "93.184.216.34",
            "172.32.0.1",
            "100.128.0.1",
            "2a00:1450:400d:80a::200e",
            "::ffff:8.8.8.8",
        ] {
            assert!(is_public(address.parse().unwrap()), "{address}");
        }
    }

    #[test]
    fn typed_addresses() {
        for typed in [
            "http://exemplu.ro/stoc",
            "https://user:parola@exemplu.ro/",
            "https://localhost/x",
            "https://router/x",
            "https://nas.local/x",
            "https://127.0.0.1/x",
            "https://[::1]/x",
            "https://[fe80::1]:443/x",
            "https://169.254.169.254/latest/meta-data",
            "https://exemplu.ro/a b",
            "https://exemplu.ro:0/",
            "https://exemplu.ro:99999/",
            "https://exemplu.ro\\@127.0.0.1/",
            "https:///x",
            "file:///etc/passwd",
        ] {
            assert!(https_address(typed).is_err(), "{typed}");
        }
        let (kept, host) =
            https_address(" https://Magazin.Exemplu.ro:8443/stoc?cheie=abc ").unwrap();
        assert_eq!(kept, "https://Magazin.Exemplu.ro:8443/stoc?cheie=abc");
        assert_eq!(host, "magazin.exemplu.ro");
    }
}
