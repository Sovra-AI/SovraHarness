//! DNS IO for the HTTP adapters. Public-address admission stays in the adapter,
//! before its connector receives these answers.

pub(crate) fn lookup() -> sovra_adk::DnsLookup {
    std::sync::Arc::new(|host| {
        Box::pin(async move {
            tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map(Iterator::collect)
        })
    })
}
