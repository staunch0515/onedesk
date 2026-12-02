//! The host program's settings (`<host data>/server.json`) and its door list (`access.json`), stage 4.5 §0.6, §7, §8.

use std::net::IpAddr;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const CONFIG_FILE: &str = "server.json";
pub const ACCESS_FILE: &str = "access.json";
pub const AUDIT_FILE: &str = "audit.jsonl";
pub const PEOPLE: &str = "people";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ServerConfig {
    /// This host's name, shown on the login page (网-1).
    pub name: String,
    /// Who runs it, shown on the login page (网-1).
    pub admin: String,
    /// The address people open, `https://desk.example.com` (no path). WebSocket connections must come from it.
    pub origin: String,
    /// `127.0.0.1:<port>`, `[::1]:<port>` or `unix:<path>` behind a reverse proxy (§0.5); any other address only with
    /// `tls` (网-5).
    pub listen: String,
    /// Addresses of the reverse proxy whose `X-Forwarded-For` (last hop) is believed (§8.1). A Unix socket's peer is
    /// always the proxy.
    pub trusted_proxies: Vec<String>,
    /// HTTPS done here instead of by a proxy: PEM files.
    pub tls: Option<TlsFiles>,
    /// A person's workers stop after this long without use (网-4).
    pub idle_minutes: u64,
    /// §0.3: running programs (`host.process`) and folders on the server (`host.files` grants). Off by default; turning
    /// one on is logged at every start.
    pub allow_process: bool,
    pub allow_folders: bool,
    /// §7.2: `landlock` (default: each worker shut into its person's folder) or `none` (only when the administrator
    /// wrote it, for kernels without Landlock).
    pub isolation: String,
    /// The identity registry (stage 2). Empty: the default one.
    pub registry: String,
    /// The built shell (`vite build`), served at `/`. Empty: `web/` next to the program.
    pub web: String,
    /// The built-in plugins copied into each person's folder. Empty: `plugins/` next to the program.
    pub plugins: String,
    /// The worker program. Empty: next to this program.
    pub worker: String,
    /// Largest upload (MB).
    pub max_upload_mb: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TlsFiles {
    pub cert: String,
    pub key: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        ServerConfig {
            name: "OneDesk".into(),
            admin: String::new(),
            origin: "http://127.0.0.1:8470".into(),
            listen: "127.0.0.1:8470".into(),
            trusted_proxies: vec!["127.0.0.1".into(), "::1".into()],
            tls: None,
            idle_minutes: 30,
            allow_process: false,
            allow_folders: false,
            isolation: "landlock".into(),
            registry: String::new(),
            web: String::new(),
            plugins: String::new(),
            worker: String::new(),
            max_upload_mb: 100,
        }
    }
}

/// Where the host program listens.
#[derive(Debug, Clone, PartialEq)]
pub enum Listen {
    Tcp(std::net::SocketAddr),
    Unix(PathBuf),
}

impl ServerConfig {
    pub fn read(data: &Path) -> Result<ServerConfig, String> {
        let p = data.join(CONFIG_FILE);
        let bytes = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", p.display()))
    }

    pub fn listen(&self) -> Result<Listen, String> {
        if let Some(path) = self.listen.strip_prefix("unix:") {
            return Ok(Listen::Unix(PathBuf::from(path)));
        }
        self.listen.parse().map(Listen::Tcp).map_err(|_| format!("listen: not an address: {}", self.listen))
    }

    /// The checks done before listening (网-5, §0.3, §7.2): what is wrong, in the words the administrator reads.
    pub fn check(&self) -> Result<(), String> {
        let listen = self.listen()?;
        if let Listen::Tcp(a) = &listen {
            if !a.ip().is_loopback() && self.tls.is_none() {
                return Err(format!("refusing to listen on {a} without HTTPS: set \"tls\" or listen on 127.0.0.1 / a unix socket behind a reverse proxy"));
            }
        }
        if !self.origin.starts_with("https://") && !self.origin.starts_with("http://127.0.0.1") && !self.origin.starts_with("http://localhost") && !self.origin.starts_with("http://[::1]") {
            return Err(format!("origin must be https:// (or this machine): {}", self.origin));
        }
        if self.origin.trim_end_matches('/').matches('/').count() > 2 {
            return Err(format!("origin must not have a path: {}", self.origin));
        }
        if !matches!(self.isolation.as_str(), "landlock" | "none") {
            return Err(format!("isolation must be \"landlock\" or \"none\": {}", self.isolation));
        }
        for p in &self.trusted_proxies {
            p.parse::<IpAddr>().map_err(|_| format!("trustedProxies: not an address: {p}"))?;
        }
        Ok(())
    }

    pub fn origin(&self) -> &str {
        self.origin.trim_end_matches('/')
    }

    /// Whether the cookie gets `Secure` (only plain http to this machine goes without).
    pub fn secure(&self) -> bool {
        self.origin.starts_with("https://")
    }

    pub fn trusts(&self, ip: &IpAddr) -> bool {
        self.trusted_proxies.iter().filter_map(|p| p.parse::<IpAddr>().ok()).any(|p| &p == ip)
    }
}

/// Who may come in (§0.6): identity numbers the administrator added.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Access {
    pub people: Vec<Admitted>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Admitted {
    pub number: String,
    /// Who it is, in the administrator's words (`admin add <number> <label>`).
    pub label: String,
    pub added: i64,
}

/// An identity number as the registry writes it (8 code characters), from what was typed.
pub fn canonical_number(n: &str) -> Option<String> {
    onedesk_formats::b32::normalize(n).filter(|s| s.len() == 8)
}

impl Access {
    pub fn read(data: &Path) -> Access {
        std::fs::read(data.join(ACCESS_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn write(&self, data: &Path) -> std::io::Result<()> {
        super::write_private(&data.join(ACCESS_FILE), &serde_json::to_vec_pretty(self).expect("json"))
    }

    pub fn allows(&self, number: &str) -> bool {
        let Some(n) = canonical_number(number) else { return false };
        self.people.iter().any(|p| canonical_number(&p.number).as_deref() == Some(n.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_to_listen_outside_without_https() {
        let mut c = ServerConfig::default();
        assert!(c.check().is_ok());
        c.listen = "0.0.0.0:8470".into();
        assert!(c.check().unwrap_err().contains("without HTTPS"));
        c.tls = Some(TlsFiles { cert: "c".into(), key: "k".into() });
        assert!(c.check().is_ok());
        c.listen = "unix:/run/onedesk.sock".into();
        c.tls = None;
        assert!(c.check().is_ok());
        c.origin = "http://desk.example.com".into();
        assert!(c.check().is_err(), "plain http from outside");
        c.origin = "https://desk.example.com/app".into();
        assert!(c.check().is_err(), "a path");
        c.origin = "https://desk.example.com".into();
        c.isolation = "maybe".into();
        assert!(c.check().is_err());
    }

    #[test]
    fn the_door_list_compares_numbers_as_typed() {
        let a = Access { people: vec![Admitted { number: "abcd-2345".into(), label: String::new(), added: 0 }] };
        assert!(a.allows("ABCD 2345"));
        assert!(!a.allows("ABCD2346"));
        assert!(!a.allows(""));
    }
}
