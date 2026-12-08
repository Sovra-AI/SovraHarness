//! Which addresses named by a service's own sign-in documents may be used.
//!
//! The person chose the service's address. Everything else (where to sign in,
//! where to trade the code for a token, where to register) is named by the
//! service, so it is checked before Sovra opens it or sends anything to it:
//! `https` only, no name-and-password part, and never a way into this computer
//! or the local network from a service that is not there itself.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use url::{Host, Url};

/// Where an address leads, from the least to the most private place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Public,
    /// A home or office network, or a link-local address.
    Local,
    /// This computer.
    Loopback,
}

/// The address a service's sign-in document named, if Sovra may use it for the
/// service at `service_address`.
///
/// - `https` always; `http` only for this computer, and only when the service
///   itself is on this computer.
/// - No name or password inside the address.
/// - An address on this computer or the local network is refused unless it is
///   the very host the person typed for the service.
pub(super) fn check_sign_in_url(candidate: &str, service_address: &str) -> Option<Url> {
    let url = Url::parse(candidate.trim()).ok()?;
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = url.host()?;
    let reach = reach_of(&host);
    let service = Url::parse(service_address).ok()?;
    let service_host = service.host()?;
    let service_reach = reach_of(&service_host);
    let same_host = host == service_host;
    match url.scheme() {
        "https" => {}
        "http" if reach == Reach::Loopback && service_reach == Reach::Loopback => {}
        _ => return None,
    }
    let allowed = match reach {
        Reach::Public => true,
        Reach::Loopback => service_reach == Reach::Loopback,
        Reach::Local => same_host,
    };
    allowed.then_some(url)
}

fn reach_of(host: &Host<&str>) -> Reach {
    match host {
        Host::Ipv4(address) => reach_of_v4(*address),
        Host::Ipv6(address) => reach_of_v6(address),
        Host::Domain(name) => reach_of_name(name),
    }
}

fn reach_of_name(name: &str) -> Reach {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if name == "localhost" || name.ends_with(".localhost") {
        return Reach::Loopback;
    }
    // A written-out number that the address reader left as a name.
    if let Ok(address) = name.parse::<IpAddr>() {
        return match address {
            IpAddr::V4(address) => reach_of_v4(address),
            IpAddr::V6(address) => reach_of_v6(&address),
        };
    }
    // Names only a local network answers: one word (`router`), and the endings
    // kept for home and office networks.
    let local_ending = [
        ".local",
        ".internal",
        ".lan",
        ".home",
        ".home.arpa",
        ".intranet",
    ]
    .iter()
    .any(|ending| name.ends_with(ending));
    if !name.contains('.') || local_ending {
        Reach::Local
    } else {
        Reach::Public
    }
}

fn reach_of_v4(address: Ipv4Addr) -> Reach {
    let [first, second, ..] = address.octets();
    if address.is_loopback() {
        Reach::Loopback
    } else if address.is_private()
        || address.is_link_local()
        || address.is_unspecified()
        || address.is_broadcast()
        || address.is_multicast()
        || first == 0
        // Shared address space (carrier networks) and the benchmarking range.
        || (first == 100 && (64..128).contains(&second))
        || (first == 198 && (18..20).contains(&second))
    {
        Reach::Local
    } else {
        Reach::Public
    }
}

fn reach_of_v6(address: &Ipv6Addr) -> Reach {
    if let Some(mapped) = address.to_ipv4_mapped() {
        return reach_of_v4(mapped);
    }
    let first = address.segments()[0];
    if address.is_loopback() {
        Reach::Loopback
    } else if address.is_unspecified()
        || address.is_multicast()
        // Unique local (fc00::/7) and link-local (fe80::/10).
        || first & 0xfe00 == 0xfc00
        || first & 0xffc0 == 0xfe80
    {
        Reach::Local
    } else {
        Reach::Public
    }
}

#[cfg(test)]
mod tests {
    use super::check_sign_in_url;

    const PUBLIC: &str = "https://notes.example/mcp";
    const HERE: &str = "http://127.0.0.1:4010/mcp";

    fn allowed(candidate: &str, service: &str) -> bool {
        check_sign_in_url(candidate, service).is_some()
    }

    #[test]
    fn only_secure_web_addresses_are_used() {
        assert!(allowed("https://login.example/authorize", PUBLIC));
        for refused in [
            "file:///etc/passwd",
            "smb://attacker/share",
            "javascript:alert(1)",
            "ms-msdt:/id",
            "http://login.example/authorize",
            "ftp://login.example/",
            "",
            "not an address",
        ] {
            assert!(!allowed(refused, PUBLIC), "{refused} must be refused");
        }
    }

    #[test]
    fn an_address_with_a_name_or_password_is_refused() {
        assert!(!allowed("https://user@login.example/authorize", PUBLIC));
        assert!(!allowed("https://user:pw@login.example/authorize", PUBLIC));
        assert!(!allowed("https://login.example@10.0.0.1/", PUBLIC));
    }

    #[test]
    fn a_service_on_the_internet_cannot_point_at_the_local_network() {
        for refused in [
            "http://10.0.0.1/admin",
            "https://10.0.0.1/admin",
            "https://192.168.1.1/",
            "https://172.16.4.2/",
            "https://169.254.169.254/latest/meta-data/",
            "https://100.64.0.1/",
            "https://0.0.0.0/",
            "https://[fe80::1]/",
            "https://[fd00::1]/",
            "https://[::ffff:10.0.0.1]/",
            "https://router/",
            "https://printer.local/",
            "https://vault.internal/token",
            // Other spellings of the same numbers.
            "https://0x0a.0.0.1/",
            "https://167772161/",
        ] {
            assert!(!allowed(refused, PUBLIC), "{refused} must be refused");
        }
    }

    #[test]
    fn a_service_on_the_internet_cannot_point_at_this_computer() {
        for refused in [
            "http://127.0.0.1:8080/token",
            "https://127.0.0.1/token",
            "http://localhost/token",
            "https://localhost./token",
            "https://app.localhost/token",
            "http://[::1]/token",
            "https://2130706433/",
        ] {
            assert!(!allowed(refused, PUBLIC), "{refused} must be refused");
        }
    }

    #[test]
    fn a_service_on_this_computer_may_sign_in_on_this_computer() {
        assert!(allowed("http://127.0.0.1:4010/authorize", HERE));
        assert!(allowed("http://localhost:9000/token", HERE));
        assert!(allowed("https://login.example/authorize", HERE));
        // Plain http still never leaves this computer.
        assert!(!allowed("http://login.example/authorize", HERE));
        assert!(!allowed("http://192.168.1.1/authorize", HERE));
        assert!(!allowed("https://192.168.1.1/authorize", HERE));
    }

    #[test]
    fn a_service_on_the_local_network_may_only_name_itself() {
        let service = "https://192.168.1.20/mcp";
        assert!(allowed("https://192.168.1.20:8443/authorize", service));
        assert!(allowed("https://login.example/authorize", service));
        assert!(!allowed("https://192.168.1.1/authorize", service));
        assert!(!allowed("http://192.168.1.20/authorize", service));
        assert!(!allowed("https://127.0.0.1/authorize", service));
    }
}
