//! What a request says about how it got here (ADR-58 decisions 8 and 9): the
//! address it comes from, whether it used HTTPS, and whether that address is
//! at home. Every door reads the one answer, worked out once per request.
//!
//! Hatchdoor speaks plain HTTP itself, so HTTPS and any address behind a
//! proxy are that proxy's word. Only the proxy an admin named is believed. The
//! address a transfer link is built on is another matter (ADR-34), and
//! `mcp/adapter.rs` works it out by its own rule.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use axum::extract::ConnectInfo;
use axum::http::{Extensions, HeaderMap};
use serde::Serialize;

use crate::runtime_config::ConfigSnapshot;

pub const TRUSTED_PROXY: &str = "HATCHDOOR_TRUSTED_PROXY";
pub const HTTPS_ONLY: &str = "HATCHDOOR_HTTPS_ONLY";

/// The two settings that say how people reach this instance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArrivalRules {
    trusted_proxy: Option<AddressRange>,
    pub https_only: bool,
}

impl ArrivalRules {
    /// The error names the setting and never repeats its value.
    pub fn from_snapshot(settings: &ConfigSnapshot) -> Result<Self, String> {
        Self::of(
            settings.required(TRUSTED_PROXY)?,
            settings.required(HTTPS_ONLY)?,
        )
    }

    /// The same from the two values as text.
    pub fn of(proxy: &str, https_only: &str) -> Result<Self, String> {
        let proxy = proxy.trim();
        let trusted_proxy = if proxy.is_empty() {
            None
        } else {
            Some(AddressRange::parse(proxy).ok_or_else(|| {
                format!(
                    "{TRUSTED_PROXY} has to be one IP address, such as 172.18.0.5, or one range, \
                     such as 172.18.0.0/16"
                )
            })?)
        };
        let https_only = match https_only.trim() {
            value if value.eq_ignore_ascii_case("true") => true,
            value if value.eq_ignore_ascii_case("false") => false,
            _ => return Err(format!("{HTTPS_ONLY} has to be true or false")),
        };
        Ok(Self {
            trusted_proxy,
            https_only,
        })
    }

    /// Why these settings let nobody in from anywhere but this computer, when
    /// they do.
    pub fn warning(&self) -> Option<String> {
        (self.https_only && self.trusted_proxy.is_none()).then(|| {
            format!(
                "{HTTPS_ONLY} is on and {TRUSTED_PROXY} is empty: Hatchdoor cannot see that \
                 anybody arrives over HTTPS, so it refuses every request that does not come from \
                 this computer. Name the proxy in front of Hatchdoor, or turn {HTTPS_ONLY} off."
            )
        })
    }
}

/// One address, or the range a container network gives a proxy one from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AddressRange {
    first: IpAddr,
    bits: u32,
}

impl AddressRange {
    fn parse(text: &str) -> Option<Self> {
        let (address, bits) = match text.split_once('/') {
            Some((address, bits)) => (address, Some(bits)),
            None => (text, None),
        };
        let written: IpAddr = address.trim().parse().ok()?;
        let whole = width(written);
        let bits = match bits {
            // `u32` would also read "+16".
            Some(bits) if bits.bytes().all(|byte| byte.is_ascii_digit()) => bits.parse().ok()?,
            Some(_) => return None,
            None => whole,
        };
        if bits > whole {
            return None;
        }
        // `::ffff:172.18.0.0/112` is the IPv4 range 172.18.0.0/16.
        let address = written.to_canonical();
        let bits = bits.checked_sub(whole - width(address))?;
        Some(Self {
            first: network_of(address, bits),
            bits,
        })
    }

    /// `address` in its shortest form ([`IpAddr::to_canonical`]).
    fn holds(&self, address: IpAddr) -> bool {
        width(address) == width(self.first) && network_of(address, self.bits) == self.first
    }
}

const fn width(address: IpAddr) -> u32 {
    match address {
        IpAddr::V4(_) => 32,
        IpAddr::V6(_) => 128,
    }
}

/// `address` with everything after its first `bits` bits set to zero.
pub(crate) fn network_of(address: IpAddr, bits: u32) -> IpAddr {
    match address {
        IpAddr::V4(address) => {
            let mask = u32::MAX.checked_shl(32 - bits.min(32)).unwrap_or(0);
            Ipv4Addr::from_bits(address.to_bits() & mask).into()
        }
        IpAddr::V6(address) => {
            let mask = u128::MAX.checked_shl(128 - bits.min(128)).unwrap_or(0);
            Ipv6Addr::from_bits(address.to_bits() & mask).into()
        }
    }
}

/// How one request got here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Arrival {
    /// Where it comes from, in its shortest form. `None` when Hatchdoor cannot
    /// see it: the named proxy did not say.
    pub address: Option<IpAddr>,
    pub https: bool,
    /// It has a header only a proxy adds, from one nobody named. The address
    /// can then be that proxy's.
    pub through_proxy: bool,
    /// The connection starts on this computer and no proxy had a hand in it.
    on_this_computer: bool,
    /// The connection is the named proxy's.
    from_named_proxy: bool,
}

impl Arrival {
    /// Of a request that carries its connection's address, as every served one
    /// does.
    pub fn of(rules: &ArrivalRules, extensions: &Extensions, headers: &HeaderMap) -> Self {
        let connection = connection(extensions);
        let has_proxy_header = has_proxy_header(headers);
        let on_this_computer =
            !has_proxy_header && connection.is_some_and(|address| address.is_loopback());
        let named = rules
            .trusted_proxy
            .zip(connection)
            .is_some_and(|(proxy, address)| proxy.holds(address));
        if named {
            return Self {
                address: last_value(headers, "x-forwarded-for").and_then(forwarded_address),
                https: last_value(headers, "x-forwarded-proto")
                    .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https")),
                through_proxy: false,
                on_this_computer,
                from_named_proxy: true,
            };
        }
        Self {
            address: connection,
            https: false,
            through_proxy: has_proxy_header,
            on_this_computer,
            from_named_proxy: false,
        }
    }

    /// What the door worked out for this request. A request that did not come
    /// through it, as in a test of one handler, is read with nobody named.
    pub fn read(extensions: &Extensions, headers: &HeaderMap) -> Self {
        extensions
            .get::<Self>()
            .copied()
            .unwrap_or_else(|| Self::of(&ArrivalRules::default(), extensions, headers))
    }

    /// From the server's own computer. A proxy there that adds no header looks
    /// the same, until it is named.
    pub fn is_from_this_computer(&self) -> bool {
        self.on_this_computer && !self.from_named_proxy
    }

    /// The container's own health check, also where the named proxy shares its
    /// address.
    pub fn may_ask_for_health(&self) -> bool {
        self.on_this_computer
    }

    /// One Hatchdoor cannot see counts as home.
    pub fn is_from_home(&self) -> bool {
        self.address.is_none_or(is_home)
    }
}

/// How one request got here, as the admin who sent it reads it on the page
/// where the proxy is named.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SeenArrival {
    /// Where Hatchdoor sees it come from. `None` when the named proxy did not
    /// say.
    pub address: Option<IpAddr>,
    pub at_home: bool,
    pub https: bool,
    /// The program in front of Hatchdoor that sent the request on, when a
    /// header shows that there is one.
    pub proxy: Option<IpAddr>,
    /// Whether it is the one that was named.
    pub proxy_is_named: bool,
    /// What a proxy nobody named says the address is. Only to show: it decides
    /// nothing.
    pub claimed_address: Option<IpAddr>,
}

impl SeenArrival {
    pub fn of(extensions: &Extensions, headers: &HeaderMap) -> Self {
        let arrival = Arrival::read(extensions, headers);
        let proxied = arrival.through_proxy || arrival.from_named_proxy;
        Self {
            address: arrival.address,
            at_home: arrival.is_from_home(),
            https: arrival.https,
            proxy: connection(extensions).filter(|_| proxied),
            proxy_is_named: arrival.from_named_proxy,
            claimed_address: last_value(headers, "x-forwarded-for")
                .and_then(forwarded_address)
                .filter(|_| arrival.through_proxy),
        }
    }
}

impl SeenArrival {
    /// The same for a visitor to a demo, who reads their own address and no
    /// other (ADR-63 decision 6). Behind a proxy nobody named, the one
    /// Hatchdoor sees is the proxy's.
    pub fn for_a_visitor(self) -> Self {
        if self.proxy.is_none() || self.proxy_is_named {
            return self;
        }
        Self {
            address: self.claimed_address,
            at_home: self.claimed_address.is_none_or(is_home),
            claimed_address: None,
            ..self
        }
    }
}

fn connection(extensions: &Extensions) -> Option<IpAddr> {
    extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(address)| address.ip().to_canonical())
}

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for Arrival {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self::read(&parts.extensions, &parts.headers))
    }
}

/// The server's own computer, the home network or a VPN. `address` is in its
/// shortest form.
pub fn is_home(address: IpAddr) -> bool {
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

/// The headers a proxy adds. They say that there is one, whoever sent them.
fn has_proxy_header(headers: &HeaderMap) -> bool {
    headers.keys().any(|name| {
        let name = name.as_str();
        name == "forwarded" || name == "x-real-ip" || name.starts_with("x-forwarded-")
    })
}

/// The last value of a header that is a list, over all its lines: the one the
/// proxy that sent this request added. Whoever asked that proxy can have
/// written anything in front of it.
fn last_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let line = headers.get_all(name).iter().next_back()?;
    // Split as bytes: one odd byte in front would make the whole line no text,
    // and hide the address behind it.
    let last = line.as_bytes().rsplit(|byte| *byte == b',').next()?;
    let last = std::str::from_utf8(last).ok()?.trim();
    (!last.is_empty()).then_some(last)
}

/// Some proxies add the port, which puts an IPv6 address in brackets.
fn forwarded_address(text: &str) -> Option<IpAddr> {
    text.parse::<IpAddr>()
        .or_else(|_| text.parse::<SocketAddr>().map(|with_port| with_port.ip()))
        .ok()
        .or_else(|| {
            let inside = text.strip_prefix('[')?.strip_suffix(']')?;
            inside.parse::<Ipv6Addr>().ok().map(IpAddr::V6)
        })
        .map(|address| address.to_canonical())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime_config::{Environment, RuntimeConfig, live_settings_defaults};

    fn rules(proxy: &str, https_only: &str) -> Result<ArrivalRules, String> {
        let dir = tempfile::tempdir().expect("folder");
        let set = [(TRUSTED_PROXY, proxy), (HTTPS_ONLY, https_only)]
            .map(|(key, value)| (key.to_string(), value.to_string()));
        let config = RuntimeConfig::load(
            dir.path().join("settings.json"),
            Environment::from_values(set),
            live_settings_defaults(),
        )
        .expect("settings");
        ArrivalRules::from_snapshot(&config.snapshot())
    }

    fn arrival(rules: &ArrivalRules, connection: &str, headers: &[(&str, &str)]) -> Arrival {
        let mut extensions = Extensions::new();
        let connection: IpAddr = connection.parse().expect("address");
        extensions.insert(ConnectInfo(SocketAddr::new(connection, 50_000)));
        let mut all = HeaderMap::new();
        for (name, value) in headers {
            let name: axum::http::HeaderName = name.parse().expect("name");
            all.append(name, value.parse().expect("value"));
        }
        Arrival::of(rules, &extensions, &all)
    }

    #[test]
    fn a_proxy_is_one_address_or_one_range() {
        for (proxy, address, held) in [
            ("172.18.0.5", "172.18.0.5", true),
            ("172.18.0.5", "172.18.0.6", false),
            (" 172.18.0.0/16 ", "172.18.200.1", true),
            ("172.18.0.0/16", "172.19.0.1", false),
            ("172.18.0.9/16", "172.18.0.1", true),
            ("10.0.0.0/8", "::ffff:10.1.2.3", true),
            ("::ffff:172.18.0.0/112", "172.18.7.7", true),
            ("0.0.0.0/0", "203.0.113.9", true),
            ("0.0.0.0/0", "2001:db8::1", false),
            ("fd00:1::/64", "fd00:1::ff", true),
            ("fd00:1::/64", "fd00:1:0:1::ff", false),
            ("::1", "::1", true),
        ] {
            let rules = rules(proxy, "false").expect(proxy);
            let seen = arrival(&rules, address, &[("x-forwarded-proto", "https")]);
            assert_eq!(seen.https, held, "{proxy} {address}");
        }
        assert_eq!(rules("", "false"), Ok(ArrivalRules::default()));
        for wrong in [
            "proxy.local",
            "10.9.0.0/33",
            "10.9.0.0/+16",
            "10.9.0.0/",
            "10.9.0.0/255.255.0.0",
            "172.18.0.1,172.18.0.2",
            "fd00::/129",
            "::ffff:172.18.0.0/16",
            "http://172.18.0.5",
        ] {
            let error = rules(wrong, "false").expect_err(wrong);
            assert!(error.contains(TRUSTED_PROXY), "{error}");
            assert!(!error.contains(wrong), "{error}");
        }
    }

    #[test]
    fn https_only_is_true_or_false() {
        assert!(rules("", "TRUE").expect("on").https_only);
        assert!(!rules("", "false").expect("off").https_only);
        for wrong in ["1", "yes", "ture"] {
            let error = rules("", wrong).expect_err(wrong);
            assert!(error.contains(HTTPS_ONLY), "{error}");
        }
        assert!(rules("", "true").expect("on").warning().is_some());
        assert_eq!(rules("172.18.0.5", "true").expect("on").warning(), None);
        assert_eq!(rules("", "false").expect("off").warning(), None);
    }

    #[test]
    fn only_the_named_proxy_says_where_a_request_comes_from() {
        let named = rules("172.18.0.5", "false").expect("rules");
        let outside: IpAddr = "203.0.113.9".parse().expect("address");
        let says = |forwarded_for: &str| {
            let headers = [
                ("x-forwarded-for", forwarded_for),
                ("x-forwarded-proto", "https"),
            ];
            arrival(&named, "172.18.0.5", &headers).address
        };
        for (forwarded_for, address) in [
            ("203.0.113.9", Some(outside)),
            ("192.168.1.2, 203.0.113.9", Some(outside)),
            ("203.0.113.9:51234", Some(outside)),
            ("::ffff:203.0.113.9", Some(outside)),
            (
                "[2001:db8::7]:443",
                Some("2001:db8::7".parse().expect("v6")),
            ),
            ("[2001:db8::7]", Some("2001:db8::7".parse().expect("v6"))),
            ("203.0.113.9, unknown", None),
            ("203.0.113.9,", None),
        ] {
            assert_eq!(says(forwarded_for), address, "{forwarded_for}");
        }

        // What a visitor wrote in front hides nothing, also when it is no text.
        let mut odd = HeaderMap::new();
        let value = axum::http::HeaderValue::from_bytes(b"\xe9, 203.0.113.9");
        odd.append("x-forwarded-for", value.expect("value"));
        let address = last_value(&odd, "x-forwarded-for").and_then(forwarded_address);
        assert_eq!(address, Some(outside));

        // The last of several lines is the proxy's own too.
        let two = [
            ("x-forwarded-for", "192.168.1.2"),
            ("x-forwarded-for", "203.0.113.9"),
            ("x-forwarded-proto", "https"),
            ("x-forwarded-proto", "http"),
        ];
        let seen = arrival(&named, "172.18.0.5", &two);
        assert_eq!((seen.address, seen.https), (Some(outside), false));

        // `Forwarded` is passed on as the visitor wrote it.
        let seen = arrival(
            &named,
            "172.18.0.5",
            &[("forwarded", "for=203.0.113.9;proto=https")],
        );
        assert_eq!((seen.address, seen.https), (None, false));
        assert!(seen.is_from_home());

        // From anybody else none of it counts.
        for rules in [&named, &ArrivalRules::default()] {
            let seen = arrival(rules, "192.168.1.20", &two);
            assert_eq!(seen.address, "192.168.1.20".parse().ok());
            assert!(!seen.https && seen.through_proxy);
        }
    }

    #[test]
    fn this_computer_is_a_connection_from_it_without_a_proxy_header() {
        let nobody = ArrivalRules::default();
        assert!(arrival(&nobody, "127.0.0.1", &[]).is_from_this_computer());
        assert!(arrival(&nobody, "::1", &[]).is_from_this_computer());
        assert!(!arrival(&nobody, "192.168.1.20", &[]).is_from_this_computer());
        for header in [
            "forwarded",
            "x-real-ip",
            "x-forwarded-for",
            "x-forwarded-proto",
            "x-forwarded-host",
        ] {
            let seen = arrival(&nobody, "127.0.0.1", &[(header, "x")]);
            assert!(!seen.is_from_this_computer(), "{header}");
        }
        // A proxy there that adds nothing is told apart once it is named.
        let named = rules("127.0.0.1", "true").expect("rules");
        let seen = arrival(&named, "127.0.0.1", &[]);
        assert!(!seen.is_from_this_computer() && seen.may_ask_for_health());
    }
}
