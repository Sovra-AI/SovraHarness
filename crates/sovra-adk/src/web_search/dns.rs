//! Filters resolved addresses before reqwest can connect. The runtime supplies
//! DNS IO; this adapter passes exactly the checked answers to the HTTP connector.

use std::net::SocketAddr;
use std::sync::Arc;

use futures::future::BoxFuture;

/// DNS IO owned by the embedding runtime. Port zero lets the URL select its port.
pub type DnsLookup =
    Arc<dyn Fn(String) -> BoxFuture<'static, std::io::Result<Vec<SocketAddr>>> + Send + Sync>;

pub(super) struct PublicDns(pub(super) DnsLookup);

impl reqwest::dns::Resolve for PublicDns {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let lookup = (self.0)(name.as_str().to_owned());
        Box::pin(async move {
            let addresses = lookup.await?;
            if addresses.is_empty()
                || addresses
                    .iter()
                    .any(|address| !super::page::is_public_ip(address.ip()))
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "DNS did not resolve exclusively to public internet addresses",
                )
                .into());
            }
            Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::dns::Resolve as _;

    #[tokio::test]
    async fn every_answer_is_checked_before_returning_any_address() {
        for answers in [
            vec!["127.0.0.1:0"],
            vec!["169.254.169.254:0"],
            vec!["[::1]:0"],
            vec!["1.1.1.1:0", "10.0.0.1:0"],
            Vec::new(),
        ] {
            let addresses: Vec<SocketAddr> = answers.iter().map(|s| s.parse().unwrap()).collect();
            let dns = PublicDns(Arc::new(move |_| {
                let addresses = addresses.clone();
                Box::pin(async move { Ok(addresses) })
            }));
            assert!(
                dns.resolve("public.example".parse().unwrap())
                    .await
                    .is_err()
            );
        }
        let dns = PublicDns(Arc::new(|_| {
            Box::pin(async {
                Ok(vec![
                    "1.1.1.1:0".parse().unwrap(),
                    "[2606:4700:4700::1111]:0".parse().unwrap(),
                ])
            })
        }));
        let addresses = dns
            .resolve("public.example".parse().unwrap())
            .await
            .unwrap()
            .collect::<Vec<_>>();
        assert_eq!(addresses.len(), 2);
    }
}
