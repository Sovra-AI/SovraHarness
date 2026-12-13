//! Which addresses named by a service's own sign-in documents may be used.
//!
//! The person chose the service's address. Everything else (where to sign in,
//! where to trade the code for a token, where to register) is named by the
//! service, so it is checked before Sovra opens it or sends anything to it:
//! `https` only, no name-and-password part, and never a way into this computer
//! or the local network from a service that is not there itself.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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

/// A host name that must be resolved and pinned before the sign-in request.
/// Literal addresses are already the address that will be dialed. A name is
/// not trusted from its spelling, including `localhost` and `.local`.
pub(super) fn public_dns_name(candidate: &str, service_address: &str) -> Option<String> {
    let url = check_sign_in_url(candidate, service_address)?;
    match url.host()? {
        Host::Domain(name) if name.parse::<IpAddr>().is_err() => {
            Some(name.trim_end_matches('.').to_owned())
        }
        _ => None,
    }
}

/// Link-local, metadata, and other non-routable addresses are refused even
/// when the host name matches the service. The only exception is a literal
/// address the person already typed.
fn dangerous_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            let [first, second, ..] = address.octets();
            address.is_link_local()
                || address.is_unspecified()
                || address.is_broadcast()
                || address.is_multicast()
                || first == 0
                || (first == 198 && (18..20).contains(&second))
        }
        IpAddr::V6(address) => {
            if let Some(mapped) = address.to_ipv4_mapped() {
                return dangerous_address(IpAddr::V4(mapped));
            }
            let first = address.segments()[0];
            address.is_unspecified() || address.is_multicast() || first & 0xffc0 == 0xfe80
        }
    }
}

/// How to open a sign-in URL: the original URL (for SNI and the Host header)
/// and, when the host is a public-looking name, the addresses that lookup
/// returned. The HTTP client must connect to those addresses and not look the
/// name up again.
pub(super) struct PreparedSignIn {
    url: Url,
    host: Option<String>,
    targets: Vec<SocketAddr>,
}

impl PreparedSignIn {
    pub(super) fn url(&self) -> &Url {
        &self.url
    }

    /// The addresses the fetch is allowed to dial. Tests check this list.
    #[cfg(test)]
    pub(super) fn targets(&self) -> &[SocketAddr] {
        &self.targets
    }

    /// `shared` is used for literal addresses and names that are already this
    /// computer or the local network. A pinned name gets its own client so a
    /// proxy or a second lookup cannot move the connection. `dialed` records
    /// the addresses that client asks its resolver for.
    pub(super) fn open(
        &self,
        shared: &reqwest::Client,
        connect_timeout: Duration,
        request_timeout: Duration,
    ) -> OpenedSignIn {
        let Some(host) = &self.host else {
            return OpenedSignIn {
                client: shared.clone(),
                dialed: Arc::new(Mutex::new(Vec::new())),
            };
        };
        let dialed = Arc::new(Mutex::new(Vec::new()));
        let resolver = Arc::new(PinnedDns {
            host: host.clone(),
            targets: self.targets.clone(),
            dialed: Arc::clone(&dialed),
        });
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(connect_timeout)
            .timeout(request_timeout)
            // A proxy would look the name up itself and ignore the pin.
            .no_proxy()
            .dns_resolver(resolver)
            .build()
            .expect("pinned sign-in client uses rustls and does not follow redirects");
        OpenedSignIn { client, dialed }
    }
}

pub(super) struct OpenedSignIn {
    pub(super) client: reqwest::Client,
    /// Recorded by the pinned resolver. Production reads the client; tests read this.
    #[cfg_attr(not(test), allow(dead_code))]
    dialed: Arc<Mutex<Vec<SocketAddr>>>,
}

impl OpenedSignIn {
    #[cfg(test)]
    pub(super) fn dialed(&self) -> Vec<SocketAddr> {
        self.dialed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// `answers` is the lookup result for [`public_dns_name`]. `None` means the
/// name was not resolved; that refuses a public-looking name.
pub(super) fn prepare_sign_in(
    candidate: &str,
    service_address: &str,
    answers: Option<&[IpAddr]>,
) -> Option<PreparedSignIn> {
    let url = check_sign_in_url(candidate, service_address)?;
    let dns_name = match url.host() {
        Some(Host::Domain(name)) if name.parse::<IpAddr>().is_err() => {
            Some(name.trim_end_matches('.').to_owned())
        }
        Some(_) => None,
        None => return None,
    };
    let Some(dns_name) = dns_name else {
        return Some(PreparedSignIn {
            url,
            host: None,
            targets: Vec::new(),
        });
    };
    let answers = answers.filter(|answers| !answers.is_empty())?;
    let reaches: Vec<Reach> = answers.iter().copied().map(reach_of_ip).collect();
    let service = Url::parse(service_address).ok()?;
    let service_host = service.host()?;
    let literal = match &service_host {
        Host::Ipv4(address) => Some(IpAddr::V4(*address)),
        Host::Ipv6(address) => Some(IpAddr::V6(*address)),
        Host::Domain(_) => None,
    };
    if answers.iter().copied().any(dangerous_address)
        && !literal.is_some_and(|address| answers.iter().all(|answer| *answer == address))
    {
        return None;
    }
    let sign_in_host = Host::Domain(dns_name.as_str());
    if !answers_allowed(
        &reaches,
        reach_of(&service_host),
        &sign_in_host,
        &service_host,
        answers,
    ) {
        return None;
    }
    let port = url.port_or_known_default()?;
    let targets = answers
        .iter()
        .copied()
        .map(|address| SocketAddr::new(address, port))
        .collect();
    Some(PreparedSignIn {
        url,
        host: Some(dns_name),
        targets,
    })
}

/// The page a browser may open.
///
/// A host name is accepted only when `answers` are the lookup for that name
/// and every address is allowed. `None` means the page must not be opened,
/// including when the name was not resolved.
pub(super) fn page_for_browser(
    candidate: &str,
    service_address: &str,
    answers: Option<&[IpAddr]>,
) -> Option<Url> {
    prepare_sign_in(candidate, service_address, answers).map(|prepared| prepared.url().clone())
}

fn answers_allowed(
    reaches: &[Reach],
    service_reach: Reach,
    sign_in_host: &Host<&str>,
    service_host: &Host<&str>,
    answers: &[IpAddr],
) -> bool {
    if reaches.is_empty() {
        return false;
    }
    let same_host = hosts_match(sign_in_host, service_host, answers);
    reaches.iter().all(|reach| match reach {
        Reach::Public => true,
        // A name that looked public resolved onto this computer or a private
        // network. That is the host the person already chose, and only when
        // that service is itself on the same kind of network.
        Reach::Loopback => same_host && service_reach == Reach::Loopback,
        Reach::Local => same_host && service_reach == Reach::Local,
    })
}

fn hosts_match(sign_in_host: &Host<&str>, service_host: &Host<&str>, answers: &[IpAddr]) -> bool {
    if sign_in_host == service_host {
        return true;
    }
    match service_host {
        Host::Ipv4(address) => answers.iter().all(|answer| *answer == IpAddr::V4(*address)),
        Host::Ipv6(address) => answers.iter().all(|answer| *answer == IpAddr::V6(*address)),
        Host::Domain(_) => false,
    }
}

fn reach_of_ip(address: IpAddr) -> Reach {
    match address {
        IpAddr::V4(address) => reach_of_v4(address),
        IpAddr::V6(address) => reach_of_v6(&address),
    }
}

/// Resolves only the pinned host, and only to the addresses already classified.
struct PinnedDns {
    host: String,
    targets: Vec<SocketAddr>,
    dialed: Arc<Mutex<Vec<SocketAddr>>>,
}

impl reqwest::dns::Resolve for PinnedDns {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = self.host.clone();
        let targets = self.targets.clone();
        let dialed = Arc::clone(&self.dialed);
        Box::pin(async move {
            if !name.as_str().eq_ignore_ascii_case(&host) {
                return Err(
                    std::io::Error::new(std::io::ErrorKind::NotFound, "unpinned host").into(),
                );
            }
            if targets.is_empty() {
                return Err(std::io::Error::other("no pinned address").into());
            }
            dialed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .extend(targets.clone());
            Ok(Box::new(targets.into_iter()) as reqwest::dns::Addrs)
        })
    }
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

    #[tokio::test]
    async fn a_public_looking_name_is_judged_by_its_addresses_and_the_fetch_dials_those() {
        use std::net::IpAddr;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let shared = reqwest::Client::builder().build().expect("test client");
        let sign_in = "https://login.example/authorize";
        let lookups = AtomicUsize::new(0);
        let resolve = |address: &str| {
            lookups.fetch_add(1, Ordering::SeqCst);
            Some(vec![address.parse::<IpAddr>().unwrap()])
        };
        for refused in ["127.0.0.1", "10.0.0.1", "169.254.169.254"] {
            let answers = resolve(refused);
            assert!(
                super::prepare_sign_in(sign_in, PUBLIC, answers.as_deref()).is_none(),
                "{refused} must be refused"
            );
        }
        let public_ip: IpAddr = "203.0.113.10".parse().unwrap();
        let before = lookups.load(Ordering::SeqCst);
        let answers = resolve("203.0.113.10");
        assert_eq!(lookups.load(Ordering::SeqCst), before + 1);
        let prepared = super::prepare_sign_in(sign_in, PUBLIC, answers.as_deref())
            .expect("a public address is accepted");
        assert_eq!(
            prepared.targets(),
            [std::net::SocketAddr::new(public_ip, 443)]
        );
        let opened = prepared.open(
            &shared,
            std::time::Duration::from_millis(200),
            std::time::Duration::from_millis(200),
        );
        let _ = opened.client.get(prepared.url().as_str()).send().await;
        assert_eq!(opened.dialed(), prepared.targets());
        assert_eq!(
            lookups.load(Ordering::SeqCst),
            before + 1,
            "the fetch must not look the name up again"
        );

        let chosen = "https://10.1.2.3/mcp";
        let other_lan: IpAddr = "10.9.9.9".parse().unwrap();
        assert!(
            super::prepare_sign_in(sign_in, chosen, Some(&[other_lan])).is_none(),
            "a different private machine is not the chosen host"
        );
        let public_idp = super::prepare_sign_in(sign_in, chosen, Some(&[public_ip]))
            .expect("a public sign-in address stays allowed");
        assert_eq!(public_idp.targets()[0].ip(), public_ip);
        let local: IpAddr = "10.1.2.3".parse().unwrap();
        let pinned = super::prepare_sign_in(sign_in, chosen, Some(&[local])).expect("same host");
        assert_eq!(pinned.targets()[0].ip(), local);
    }

    /// A second lookup, and a redirect to another name, cannot replace the pin.
    #[tokio::test]
    async fn a_second_answer_cannot_replace_the_pinned_address() {
        use std::net::IpAddr;

        let pinned_ip: IpAddr = "203.0.113.10".parse().unwrap();
        let prepared = super::prepare_sign_in(
            "https://login.example/authorize",
            PUBLIC,
            Some(&[pinned_ip]),
        )
        .expect("public address");
        let shared = reqwest::Client::builder().build().expect("test client");
        let opened = prepared.open(
            &shared,
            std::time::Duration::from_millis(200),
            std::time::Duration::from_millis(200),
        );
        let resolver = super::PinnedDns {
            host: "login.example".into(),
            targets: prepared.targets().to_vec(),
            dialed: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
        };
        let first =
            reqwest::dns::Resolve::resolve(&resolver, "login.example".parse().expect("name"))
                .await
                .expect("first answer is the pin");
        let second =
            reqwest::dns::Resolve::resolve(&resolver, "login.example".parse().expect("name"))
                .await
                .expect("second answer is still the pin");
        let collect = |addresses: reqwest::dns::Addrs| addresses.collect::<Vec<_>>();
        let expected = prepared.targets().to_vec();
        assert_eq!(collect(first), expected);
        assert_eq!(collect(second), expected);
        let redirected =
            reqwest::dns::Resolve::resolve(&resolver, "rebind.example".parse().expect("name"))
                .await;
        assert!(
            redirected.is_err(),
            "a redirect host is not the pinned host"
        );
        // The client built for the fetch does not follow that redirect.
        let _ = opened.client.get(prepared.url().as_str()).send().await;
        assert_eq!(opened.dialed(), expected);
    }

    #[test]
    fn a_local_name_is_pinned_and_metadata_is_refused() {
        use std::net::IpAddr;

        let service = "https://printer.local/mcp";
        let sign_in = "https://printer.local/authorize";
        let metadata: IpAddr = "169.254.169.254".parse().unwrap();
        assert!(super::prepare_sign_in(sign_in, service, Some(&[metadata])).is_none());
        let lan: IpAddr = "192.168.1.20".parse().unwrap();
        let prepared =
            super::prepare_sign_in(sign_in, service, Some(&[lan])).expect("the home address");
        assert_eq!(prepared.targets()[0].ip(), lan);
        assert_eq!(prepared.targets().len(), 1);

        let remote: IpAddr = "10.0.0.1".parse().unwrap();
        assert!(
            super::prepare_sign_in(
                "http://localhost/authorize",
                "http://localhost/mcp",
                Some(&[remote])
            )
            .is_none()
        );
        let home: IpAddr = "127.0.0.1".parse().unwrap();
        let pinned = super::prepare_sign_in(
            "http://localhost/authorize",
            "http://localhost/mcp",
            Some(&[home]),
        )
        .expect("this computer");
        assert_eq!(pinned.targets()[0].ip(), home);
    }

    #[test]
    fn the_browser_is_not_given_a_name_that_points_at_a_private_address() {
        use std::net::IpAddr;

        let sign_in = "https://login.example/authorize";
        let open = |answers: Option<&[IpAddr]>| {
            super::page_for_browser(sign_in, PUBLIC, answers).is_some()
        };
        for refused in ["127.0.0.1", "10.0.0.1", "192.168.1.20", "169.254.169.254"] {
            let address: IpAddr = refused.parse().expect("address");
            assert!(!open(Some(&[address])), "{refused} must not be opened");
        }
        assert!(!open(None), "an unresolved name is not opened");
        let public_ip: IpAddr = "203.0.113.10".parse().expect("public");
        assert!(open(Some(&[public_ip])), "a public address may be opened");
        assert!(
            super::page_for_browser("http://127.0.0.1/authorize", HERE, None).is_some(),
            "a literal address on this computer does not need a lookup"
        );

        let source = include_str!("../mcp.rs");
        let start = source
            .find("async fn finish_sign_in")
            .expect("finish_sign_in");
        let body = &source[start..];
        let end = body
            .find("\n    async fn ")
            .expect("the next method bounds finish_sign_in");
        let body = &body[..end];
        let resolve = body
            .find("resolve_sign_in_host")
            .expect("the name is resolved in finish_sign_in");
        let gate = body
            .find("endpoints::page_for_browser")
            .expect("finish_sign_in uses the browser gate");
        let open_page = body
            .find("McpEvent::OpenSignIn")
            .expect("the browser is opened from finish_sign_in");
        assert!(
            resolve < gate && gate < open_page,
            "the name is resolved and accepted before the browser opens"
        );
    }
}
