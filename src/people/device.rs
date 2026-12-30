//! What a person reads about a device: which browser on what, and where it is.

use std::net::IpAddr;

use serde::Serialize;

/// Where a request came from, as far as its address says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// The server's own computer, the home network or a VPN (ADR-58
    /// decision 8).
    Home,
    Outside,
    /// The address is that of a proxy beside this server, which passes on
    /// visitors from anywhere.
    Proxy,
}

impl Place {
    /// `None` when the address is not known. Anybody can say that they came
    /// through a proxy, so it cannot make an address outside look better.
    pub fn of(address: Option<&str>, through_proxy: bool) -> Option<Self> {
        let address: IpAddr = address?.parse().ok()?;
        Some(if !is_home(address.to_canonical()) {
            Self::Outside
        } else if through_proxy {
            Self::Proxy
        } else {
            Self::Home
        })
    }
}

fn is_home(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            let [first, second, ..] = address.octets();
            address.is_loopback()
                || address.is_private()
                || address.is_link_local()
                // `100.64.0.0/10`, which VPNs such as Tailscale use.
                || (first == 100 && (64..128).contains(&second))
        }
        IpAddr::V6(address) => {
            address.is_loopback() || address.is_unique_local() || address.is_unicast_link_local()
        }
    }
}

/// "Firefox on Linux", out of how the browser describes itself. A script is
/// named by its first word. Every browser also claims to be some of the
/// others, so the order counts.
pub fn kind(user_agent: &str) -> Option<String> {
    const BROWSERS: [(&str, &str); 10] = [
        ("Edg", "Edge"),
        ("OPR/", "Opera"),
        ("Vivaldi/", "Vivaldi"),
        ("SamsungBrowser/", "Samsung Internet"),
        ("Firefox/", "Firefox"),
        ("FxiOS/", "Firefox"),
        ("CriOS/", "Chrome"),
        ("Chrome/", "Chrome"),
        ("Chromium/", "Chromium"),
        ("Safari/", "Safari"),
    ];
    const SYSTEMS: [(&str, &str); 7] = [
        ("iPhone", "an iPhone"),
        ("iPad", "an iPad"),
        ("Android", "Android"),
        ("Windows", "Windows"),
        ("CrOS", "ChromeOS"),
        ("Mac OS X", "a Mac"),
        ("Linux", "Linux"),
    ];
    let named = |names: &[(&str, &'static str)]| {
        names
            .iter()
            .find(|(sign, _)| user_agent.contains(sign))
            .map(|(_, name)| *name)
    };
    match (named(&BROWSERS), named(&SYSTEMS)) {
        (Some(browser), Some(system)) => Some(format!("{browser} on {system}")),
        (Some(browser), None) => Some(browser.to_string()),
        (None, Some(system)) if user_agent.starts_with("Mozilla/") => {
            Some(format!("A browser on {system}"))
        }
        _ => {
            let name = user_agent.split(['/', ' ']).next()?;
            (!name.is_empty()).then(|| name.chars().take(40).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_is_named_by_its_browser_and_system() {
        let safari = "AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2";
        let chrome = "AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0";
        for (user_agent, named) in [
            (
                "Mozilla/5.0 (X11; Linux x86_64; rv:146.0) Gecko/20100101 Firefox/146.0".to_string(),
                "Firefox on Linux",
            ),
            (
                format!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) {chrome} Safari/537.36"),
                "Chrome on Windows",
            ),
            (
                format!("Mozilla/5.0 (Windows NT 10.0) {chrome} Safari/537.36 Edg/143.0.0.0"),
                "Edge on Windows",
            ),
            (
                format!("Mozilla/5.0 (Linux; Android 10; K) {chrome} Mobile Safari/537.36"),
                "Chrome on Android",
            ),
            (
                format!(
                    "Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) {safari} Mobile/15E148 Safari/604.1"
                ),
                "Safari on an iPhone",
            ),
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 CriOS/143.0 Mobile/15E148 Safari/604.1".to_string(),
                "Chrome on an iPhone",
            ),
            (
                format!("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) {safari} Safari/605.1.15"),
                "Safari on a Mac",
            ),
            ("Mozilla/5.0 (Linux) Something".to_string(), "A browser on Linux"),
            ("curl/8.5.0".to_string(), "curl"),
            ("python-requests/2.32".to_string(), "python-requests"),
        ] {
            assert_eq!(kind(&user_agent).as_deref(), Some(named), "{user_agent}");
        }
        assert_eq!(kind(""), None);
    }

    #[test]
    fn a_place_is_home_only_on_a_home_address() {
        for (address, place) in [
            ("127.0.0.1", Place::Home),
            ("::1", Place::Home),
            ("192.168.1.20", Place::Home),
            ("10.0.0.2", Place::Home),
            ("172.31.0.1", Place::Home),
            ("169.254.3.4", Place::Home),
            ("100.64.0.1", Place::Home),
            ("100.127.255.255", Place::Home),
            ("fd12::1", Place::Home),
            ("fe80::1", Place::Home),
            ("::ffff:192.168.1.20", Place::Home),
            ("100.63.0.1", Place::Outside),
            ("100.128.0.1", Place::Outside),
            ("172.32.0.1", Place::Outside),
            ("203.0.113.40", Place::Outside),
            ("2001:db8::1", Place::Outside),
        ] {
            assert_eq!(Place::of(Some(address), false), Some(place), "{address}");
            let through_proxy = match place {
                Place::Home => Place::Proxy,
                _ => place,
            };
            assert_eq!(Place::of(Some(address), true), Some(through_proxy));
        }
        assert_eq!(Place::of(None, false), None);
    }
}
