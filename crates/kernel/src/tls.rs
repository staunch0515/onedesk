//! The one TLS client setting of the process (D820): rustls with the `ring` back end on every system, certificates
//! checked by the system (`rustls-platform-verifier`: Security.framework on Apple systems, so roots added by the user
//! or the organisation in the keychain count; the system's root certificates with `rustls-webpki` elsewhere).
//!
//! Built once: reading the system's roots on every request was slow on Linux. A later key exchange (post-quantum) is a
//! change to `provider()` only.

use std::sync::{Arc, OnceLock};

use rustls::pki_types::CertificateDer;
use rustls::ClientConfig;

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// A client setting trusting the system's roots, plus `extra` (tests only pass any).
fn config_with_roots(extra: Vec<CertificateDer<'static>>) -> Result<ClientConfig, rustls::Error> {
    let provider = provider();
    let verifier = if extra.is_empty() {
        rustls_platform_verifier::Verifier::new(provider.clone())?
    } else {
        rustls_platform_verifier::Verifier::new_with_extra_roots(extra, provider.clone())?
    };
    Ok(ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth())
}

/// The setting every HTTPS client of the process uses (`reqwest::ClientBuilder::use_preconfigured_tls`).
pub fn client_config() -> ClientConfig {
    static CONFIG: OnceLock<ClientConfig> = OnceLock::new();
    CONFIG.get_or_init(|| config_with_roots(Vec::new()).expect("TLS client setting")).clone()
}

/// A `reqwest` client builder with the process's TLS setting.
pub fn http_client() -> reqwest::ClientBuilder {
    reqwest::Client::builder().use_preconfigured_tls(client_config())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A root made in memory and a certificate for `name` it signed.
    struct Certs {
        root: CertificateDer<'static>,
        leaf: CertificateDer<'static>,
        key: rustls::pki_types::PrivateKeyDer<'static>,
    }

    fn certs(name: &str) -> Certs {
        use rcgen::{BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose};
        let now = time::OffsetDateTime::now_utc();
        let mut ca = CertificateParams::new(Vec::<String>::new()).unwrap();
        ca.distinguished_name.push(DnType::CommonName, "OneDesk test root");
        ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        ca.not_before = now - time::Duration::days(1);
        ca.not_after = now + time::Duration::days(2);
        let ca = rcgen::CertifiedIssuer::self_signed(ca, KeyPair::generate().unwrap()).unwrap();

        let mut leaf = CertificateParams::new(vec![name.to_string()]).unwrap();
        leaf.distinguished_name.push(DnType::CommonName, name);
        leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        leaf.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        leaf.not_before = now - time::Duration::days(1);
        leaf.not_after = now + time::Duration::days(2);
        let leaf_key = KeyPair::generate().unwrap();
        let leaf_cert = leaf.signed_by(&leaf_key, &ca).unwrap();
        Certs {
            root: ca.der().clone(),
            leaf: leaf_cert.der().clone(),
            key: rustls::pki_types::PrivatePkcs8KeyDer::from(leaf_key.serialize_der()).into(),
        }
    }

    /// A TLS server on this machine answering every connection with `200 hello`.
    async fn serve(c: &Certs) -> SocketAddr {
        let config = rustls::ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![c.leaf.clone()], c.key.clone_key())
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    let Ok(mut s) = acceptor.accept(tcp).await else { return };
                    let mut buf = [0u8; 4096];
                    let mut got = Vec::new();
                    while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                        match s.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => got.extend_from_slice(&buf[..n]),
                        }
                    }
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello").await;
                    let _ = s.shutdown().await;
                });
            }
        });
        addr
    }

    async fn get(config: ClientConfig, name: &str, addr: SocketAddr) -> Result<String, String> {
        let client = reqwest::Client::builder()
            .use_preconfigured_tls(config)
            .no_proxy()
            .resolve(name, addr)
            .build()
            .unwrap();
        let resp = client.get(format!("https://{name}:{}/", addr.port())).send().await.map_err(|e| {
            let mut text = e.to_string();
            let mut src = std::error::Error::source(&e);
            while let Some(s) = src {
                text.push_str(": ");
                text.push_str(&s.to_string());
                src = s.source();
            }
            text
        })?;
        Ok(resp.text().await.unwrap())
    }

    #[tokio::test]
    async fn a_server_signed_by_a_trusted_root_answers() {
        let c = certs("localhost");
        let addr = serve(&c).await;
        let config = config_with_roots(vec![c.root.clone()]).unwrap();
        assert_eq!(get(config, "localhost", addr).await.unwrap(), "hello");
    }

    #[tokio::test]
    async fn a_root_the_system_does_not_know_is_refused() {
        let c = certs("localhost");
        let addr = serve(&c).await;
        let err = get(client_config(), "localhost", addr).await.unwrap_err();
        assert!(err.to_lowercase().contains("certificate"), "{err}");
    }

    #[tokio::test]
    async fn a_certificate_for_another_name_is_refused() {
        let c = certs("other.test");
        let addr = serve(&c).await;
        let config = config_with_roots(vec![c.root.clone()]).unwrap();
        let err = get(config, "localhost", addr).await.unwrap_err();
        assert!(err.to_lowercase().contains("certificate"), "{err}");
    }
}
