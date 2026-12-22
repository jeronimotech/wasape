//! Fetching URLs that API clients give us (webhooks, media). A hosted
//! server must not let them reach its own network, so with
//! [`set_public_only`] only public addresses are allowed: in the URL, after
//! DNS, and after each redirect.

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Result};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::Url;

static PUBLIC_ONLY: AtomicBool = AtomicBool::new(false);

pub fn set_public_only(on: bool) {
    PUBLIC_ONLY.store(on, Ordering::Relaxed);
}

fn public_only() -> bool {
    PUBLIC_ONLY.load(Ordering::Relaxed)
}

/// Whether an address is on the public internet.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let [x, y, z, _] = a.octets();
            !(a.is_private()
                || a.is_loopback()
                || a.is_link_local()
                || a.is_broadcast()
                || a.is_documentation()
                || a.is_multicast()
                || x == 0
                || x >= 240
                || (x == 100 && (64..128).contains(&y))
                || (x == 198 && (y == 18 || y == 19))
                || (x == 192 && y == 0 && z == 0))
        }
        IpAddr::V6(a) => {
            if let Some(v4) = a.to_ipv4_mapped() {
                return is_public(v4.into());
            }
            // Global unicast only, without the ranges that embed or tunnel
            // to other networks (6to4, Teredo, documentation).
            let s = a.segments();
            (s[0] & 0xe000) == 0x2000
                && s[0] != 0x2002
                && !(s[0] == 0x2001 && (s[1] < 0x200 || s[1] == 0xdb8))
        }
    }
}

fn check(url: &Url, public: bool) -> Result<()> {
    if !matches!(url.scheme(), "http" | "https") {
        bail!("only http and https URLs are allowed");
    }
    let Some(host) = url.host_str() else {
        bail!("the URL has no host");
    };
    let literal = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = literal.parse::<IpAddr>() {
        if public && !is_public(ip) {
            bail!("the URL points to a private address");
        }
    }
    Ok(())
}

/// Checks a client's URL before storing it. Names are checked again when
/// they are resolved.
pub fn check_url(url: &str) -> Result<()> {
    let url = Url::parse(url).map_err(|_| anyhow::anyhow!("not a valid URL"))?;
    check(&url, public_only())
}

struct PublicResolver;

impl Resolve for PublicResolver {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .filter(|a| is_public(a.ip()))
                .collect();
            if found.is_empty() {
                return Err("the host has no public address".into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

/// An HTTP client for client-given URLs.
pub fn client(timeout: Duration) -> Result<reqwest::Client> {
    let public = public_only();
    let mut b = reqwest::Client::builder()
        .timeout(timeout)
        .user_agent(concat!("wasape/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::custom(move |a| {
            if a.previous().len() > 5 {
                a.error("too many redirects")
            } else if let Err(e) = check(a.url(), public) {
                a.error(e.to_string())
            } else {
                a.follow()
            }
        }));
    if public {
        // A proxy would resolve names itself, past our check.
        b = b.no_proxy().dns_resolver(Arc::new(PublicResolver));
    }
    Ok(b.build()?)
}

/// Downloads a client-given URL, up to `max` bytes.
pub async fn download(url: &str, max: usize) -> Result<Vec<u8>> {
    check_url(url)?;
    let mut resp = client(Duration::from_secs(60))?.get(url).send().await?;
    if !resp.status().is_success() {
        bail!("answered HTTP {}", resp.status());
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if out.len() + chunk.len() > max {
            bail!("the file is larger than {} MB", max / (1024 * 1024));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn knows_public_addresses() {
        for ip in ["8.8.8.8", "172.15.0.1", "2606:4700::1111"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "::",
            "fd12::1",
            "fe80::1",
            "::ffff:10.0.0.1",
            "64:ff9b::a00:1",
            "2002:a00:1::",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn checks_urls() {
        let c = |u: &str| check(&Url::parse(u).unwrap(), true);
        assert!(c("https://example.com/x").is_ok());
        for u in [
            "http://127.0.0.1/",
            "http://2130706433/",
            "http://0x7f.1/",
            "http://[::1]:8080/",
            "file:///etc/passwd",
        ] {
            assert!(c(u).is_err(), "{u}");
        }
        // Self-hosted servers may use their own network.
        assert!(check(&Url::parse("http://10.0.0.1/").unwrap(), false).is_ok());
    }

    #[tokio::test]
    async fn names_must_resolve_to_public_addresses() {
        let r = PublicResolver
            .resolve("localhost".parse().unwrap())
            .await
            .map(|_| ());
        assert!(r.is_err());
    }
}
