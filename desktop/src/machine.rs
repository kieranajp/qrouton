use std::sync::Arc;

/// Where a window's daemon runs, which is this computer unless it is named.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Machine(Option<Arc<str>>);

/// Proof that the daemon's files are on this computer. Whatever opens, copies
/// or picks one here asks for it.
#[derive(Clone, Copy, Debug)]
pub struct Here(());

/// A link to a web server on the machine that wrote it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    /// The page is the same from anywhere.
    Anywhere,
    /// The page is on the daemon's machine, at this port.
    There(u16),
    Unreadable,
}

impl Machine {
    pub fn away(host: &str) -> Self {
        Self(Some(host.into()))
    }

    pub fn host(&self) -> Option<&str> {
        self.0.as_deref()
    }

    pub fn here(&self) -> Option<Here> {
        self.0.is_none().then_some(Here(()))
    }

    pub(crate) fn reach(&self, url: &str) -> Reach {
        if self.here().is_some() {
            return Reach::Anywhere;
        }
        let Ok(url) = url::Url::parse(url) else {
            return Reach::Unreadable;
        };
        let own = match url.host() {
            Some(url::Host::Domain(name)) => {
                let name = name.trim_end_matches('.');
                name == "localhost" || name.ends_with(".localhost")
            }
            Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
            Some(url::Host::Ipv6(ip)) => {
                let v4 = ip.to_ipv4_mapped();
                ip.is_loopback()
                    || ip.is_unspecified()
                    || v4.is_some_and(|ip| ip.is_loopback() || ip.is_unspecified())
            }
            None => return Reach::Unreadable,
        };
        match url.port_or_known_default() {
            Some(port) if own => Reach::There(port),
            _ => Reach::Anywhere,
        }
    }

    /// The command that brings a port on the daemon's machine to this one.
    pub(crate) fn forward(&self, port: u16) -> Option<String> {
        let host = shlex::try_quote(self.host()?).ok()?;
        Some(format!("ssh -N -L {port}:localhost:{port} {host}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches a spelling of localhost that opens this computer's server in place
    // of the host's.
    #[test]
    fn every_spelling_of_localhost_stays_on_the_machine_that_wrote_it() {
        let away = Machine::away("forge");
        for (url, port) in [
            ("http://localhost:5173/path", 5173),
            ("http://LOCALHOST", 80),
            ("http://localhost.:3000", 3000),
            ("http://app.localhost:3000", 3000),
            ("https://127.0.0.1/", 443),
            ("http://127.1:8080", 8080),
            ("http://2130706433:8080", 8080),
            ("http://0.0.0.0:8080", 8080),
            ("http://[::1]:8080", 8080),
            ("http://[::]:8080", 8080),
            ("http://[::ffff:127.0.0.1]:8080", 8080),
            ("http://example.com@localhost:8080", 8080),
        ] {
            assert_eq!(away.reach(url), Reach::There(port), "{url}");
            assert_eq!(Machine::default().reach(url), Reach::Anywhere, "{url}");
        }
        for url in [
            "https://localhost.example.com:3000",
            "https://github.com/o/r/pull/1",
            "http://localhost@example.com",
        ] {
            assert_eq!(away.reach(url), Reach::Anywhere, "{url}");
        }
        assert_eq!(away.reach("http://local host/"), Reach::Unreadable);
    }

    // Catches a host name that ends the drawn command and starts another.
    #[test]
    fn the_forwarding_command_is_the_drawn_one_and_quotes_an_odd_host() {
        let command = |host| Machine::away(host).forward(5173);
        assert_eq!(
            command("forge").as_deref(),
            Some("ssh -N -L 5173:localhost:5173 forge")
        );
        assert_eq!(
            command("a;b").as_deref(),
            Some("ssh -N -L 5173:localhost:5173 'a;b'")
        );
        assert_eq!(Machine::default().forward(5173), None);
    }
}
