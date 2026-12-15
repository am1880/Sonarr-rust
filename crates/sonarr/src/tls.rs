//! HTTPS, as upstream's Kestrel set-up in `Bootstrap.CreateConsoleHostBuilder`:
//! with `EnableSsl` and a `SslCertPath`, a second listener on
//! `https://{BindAddress}:{SslPort}` serves the same application next to
//! the HTTP one.
//!
//! Certificates: upstream loads `SslCertPath` with `new
//! X509Certificate2(path, SslCertPassword)`, i.e. a PKCS#12 (`.pfx`) file.
//! That is supported here (PBES2/AES and the legacy 3DES/RC2 encryptions),
//! and so is PEM: the certificate chain and the private key in the one file,
//! or the key in `SslKeyPath`. A missing, unreadable or invalid certificate
//! is a fatal start-up error (upstream's `SonarrStartupException`).
//!
//! TLS is rustls with the ring provider (the same stack as the HTTP client),
//! negotiating HTTP/2 or HTTP/1.1 by ALPN. Requests served here carry the
//! [`Scheme::HTTPS`] request extension (see [`serve`]).

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ConnectInfo;
use axum::http::uri::Scheme;
use axum::http::Request;
use hyper::body::Incoming;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use rustls::ServerConfig;
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio_rustls::TlsAcceptor;
use tower::ServiceExt as _;

/// How long a client may take to complete the TLS handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Why the certificate could not be used. The messages never contain the
/// password.
#[derive(Debug, thiserror::Error)]
pub enum CertificateError {
    /// Upstream: "The SSL certificate file {cert} does not exist".
    #[error("The SSL certificate file {0} does not exist")]
    NotFound(String),

    #[error("Unable to read the SSL certificate file {path}: {source}")]
    Unreadable {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("Unable to read the SSL private key file {path}: {source}")]
    KeyUnreadable {
        path: String,
        #[source]
        source: std::io::Error,
    },

    /// A PKCS#12 file that does not open with `SslCertPassword`, or is not
    /// PKCS#12 at all.
    #[error(
        "The SSL certificate file {path} could not be opened: the password (SslCertPassword) is \
         incorrect or the file is not a valid PKCS#12 (.pfx) or PEM certificate ({reason})"
    )]
    InvalidPkcs12 { path: String, reason: String },

    #[error("The SSL certificate file {path} contains no private key with a certificate")]
    NoKey { path: String },

    #[error("The SSL certificate file {path} contains no certificate")]
    NoCertificate { path: String },

    #[error("The SSL certificate file {path} is not a valid PEM file: {reason}")]
    InvalidPem { path: String, reason: String },

    #[error("The SSL certificate {path} cannot be used: {reason}")]
    Unusable { path: String, reason: String },
}

/// The certificate chain and key read from `SslCertPath`.
pub struct Certificate {
    pub chain: Vec<CertificateDer<'static>>,
    pub key: PrivateKeyDer<'static>,
}

impl std::fmt::Debug for Certificate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Certificate")
            .field("chain", &self.chain.len())
            .field("key", &"<private key>")
            .finish()
    }
}

fn is_pem(data: &[u8]) -> bool {
    data.windows(11).any(|w| w == b"-----BEGIN ")
}

/// Reads `cert_path` (PKCS#12 with `password`, or PEM) and, for PEM, the
/// key from `key_path` when the certificate file holds none.
pub fn read_certificate(
    cert_path: &str,
    key_path: &str,
    password: &str,
) -> Result<Certificate, CertificateError> {
    let path = cert_path.trim();
    let data = std::fs::read(Path::new(path)).map_err(|source| {
        if source.kind() == std::io::ErrorKind::NotFound {
            CertificateError::NotFound(path.to_string())
        } else {
            CertificateError::Unreadable {
                path: path.to_string(),
                source,
            }
        }
    })?;
    if is_pem(&data) {
        read_pem(path, &data, key_path.trim())
    } else {
        read_pkcs12(path, &data, password)
    }
}

fn read_pkcs12(path: &str, data: &[u8], password: &str) -> Result<Certificate, CertificateError> {
    let store = p12_keystore::KeyStore::from_pkcs12(data, password).map_err(|e| {
        CertificateError::InvalidPkcs12 {
            path: path.to_string(),
            reason: e.to_string(),
        }
    })?;
    let (_, chain) = store
        .private_key_chain()
        .ok_or_else(|| CertificateError::NoKey {
            path: path.to_string(),
        })?;
    let certs: Vec<CertificateDer<'static>> = chain
        .chain()
        .iter()
        .map(|c| CertificateDer::from(c.as_der().to_vec()))
        .collect();
    if certs.is_empty() {
        return Err(CertificateError::NoCertificate {
            path: path.to_string(),
        });
    }
    Ok(Certificate {
        chain: certs,
        key: PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(chain.key().to_vec())),
    })
}

fn read_pem(path: &str, data: &[u8], key_path: &str) -> Result<Certificate, CertificateError> {
    let invalid = |e: rustls_pki_types::pem::Error| CertificateError::InvalidPem {
        path: path.to_string(),
        reason: e.to_string(),
    };
    let chain = CertificateDer::pem_slice_iter(data)
        .collect::<Result<Vec<_>, _>>()
        .map_err(invalid)?;
    if chain.is_empty() {
        return Err(CertificateError::NoCertificate {
            path: path.to_string(),
        });
    }
    let key = match PrivateKeyDer::from_pem_slice(data) {
        Ok(key) => key,
        Err(rustls_pki_types::pem::Error::NoItemsFound) if !key_path.is_empty() => {
            let key_data =
                std::fs::read(key_path).map_err(|source| CertificateError::KeyUnreadable {
                    path: key_path.to_string(),
                    source,
                })?;
            PrivateKeyDer::from_pem_slice(&key_data).map_err(|e| CertificateError::InvalidPem {
                path: key_path.to_string(),
                reason: e.to_string(),
            })?
        }
        Err(rustls_pki_types::pem::Error::NoItemsFound) => {
            return Err(CertificateError::NoKey {
                path: path.to_string(),
            })
        }
        Err(e) => return Err(invalid(e)),
    };
    Ok(Certificate { chain, key })
}

/// The rustls configuration for `certificate` (HTTP/2 and HTTP/1.1).
pub fn server_config(
    path: &str,
    certificate: Certificate,
) -> Result<Arc<ServerConfig>, CertificateError> {
    let unusable = |e: rustls::Error| CertificateError::Unusable {
        path: path.trim().to_string(),
        reason: e.to_string(),
    };
    // rustls deprecates the ring provider only because it has no post-quantum
    // key exchange; it is still maintained, and it keeps the static musl build
    // free of a C toolchain (the alternative, aws-lc-rs, needs one).
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let mut config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(unusable)?
        .with_no_client_auth()
        .with_single_cert(certificate.chain, certificate.key)
        .map_err(unusable)?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

/// Reads the certificate and builds the server configuration.
pub fn load(
    cert_path: &str,
    key_path: &str,
    password: &str,
) -> Result<Arc<ServerConfig>, CertificateError> {
    server_config(cert_path, read_certificate(cert_path, key_path, password)?)
}

/// Serves `router` over TLS on `listener` until `stop` turns true, then
/// lets open connections finish (the caller bounds the wait).
///
/// Each request gets the extensions `axum::serve` would add for
/// `into_make_service_with_connect_info::<SocketAddr>` (`ConnectInfo`) and
/// the connection's [`Scheme`] (`https`), so the API layer can tell HTTPS
/// requests apart.
pub async fn serve(
    listener: TcpListener,
    config: Arc<ServerConfig>,
    router: axum::Router,
    mut stop: watch::Receiver<bool>,
) {
    let acceptor = TlsAcceptor::from(config);
    let graceful = GracefulShutdown::new();
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            _ = stop.wait_for(|s| *s) => break,
        };
        let (tcp, peer) = match accepted {
            Ok(a) => a,
            Err(e) => {
                // Out of file descriptors and the like: back off as hyper does.
                tracing::debug!(target: "sonarr::Kestrel", "HTTPS accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let _ = tcp.set_nodelay(true);
        let acceptor = acceptor.clone();
        let router = router.clone();
        let watcher = graceful.watcher();
        tokio::spawn(async move {
            let tls = match tokio::time::timeout(HANDSHAKE_TIMEOUT, acceptor.accept(tcp)).await {
                Ok(Ok(tls)) => tls,
                Ok(Err(e)) => {
                    tracing::debug!(
                        target: "sonarr::Kestrel",
                        "TLS handshake with {peer} failed: {e}"
                    );
                    return;
                }
                Err(_) => {
                    tracing::debug!(target: "sonarr::Kestrel", "TLS handshake with {peer} timed out");
                    return;
                }
            };
            let service = router.map_request(move |mut req: Request<Incoming>| {
                req.extensions_mut().insert(ConnectInfo::<SocketAddr>(peer));
                req.extensions_mut().insert(Scheme::HTTPS);
                req
            });
            let builder = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new());
            let conn = builder.serve_connection_with_upgrades(
                TokioIo::new(tls),
                TowerToHyperService::new(service),
            );
            if let Err(e) = watcher.watch(conn.into_owned()).await {
                tracing::trace!(target: "sonarr::Kestrel", "HTTPS connection from {peer} ended: {e}");
            }
        });
    }
    drop(listener);
    graceful.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn self_signed() -> rcgen::CertifiedKey<rcgen::KeyPair> {
        rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap()
    }

    #[test]
    fn missing_file_is_reported_like_upstream() {
        let err = read_certificate("/nonexistent/cert.pfx", "", "x").unwrap_err();
        assert_eq!(
            err.to_string(),
            "The SSL certificate file /nonexistent/cert.pfx does not exist"
        );
    }

    #[test]
    fn reads_pem_with_key_in_the_same_file_or_key_path() {
        let dir = tempfile::tempdir().unwrap();
        let ck = self_signed();
        let both = dir.path().join("both.pem");
        std::fs::write(
            &both,
            format!("{}{}", ck.cert.pem(), ck.signing_key.serialize_pem()),
        )
        .unwrap();
        let cert = read_certificate(both.to_str().unwrap(), "", "").unwrap();
        assert_eq!(cert.chain.len(), 1);
        assert!(server_config(both.to_str().unwrap(), cert).is_ok());

        let only_cert = dir.path().join("cert.pem");
        let key = dir.path().join("key.pem");
        std::fs::write(&only_cert, ck.cert.pem()).unwrap();
        std::fs::write(&key, ck.signing_key.serialize_pem()).unwrap();
        assert!(matches!(
            read_certificate(only_cert.to_str().unwrap(), "", ""),
            Err(CertificateError::NoKey { .. })
        ));
        assert!(load(only_cert.to_str().unwrap(), key.to_str().unwrap(), "").is_ok());
    }

    #[test]
    fn reads_pkcs12_with_password_and_rejects_a_wrong_one() {
        let dir = tempfile::tempdir().unwrap();
        let ck = self_signed();
        let pfx = pkcs12(&ck, "s3cret pass");
        let path = dir.path().join("cert.pfx");
        std::fs::write(&path, pfx).unwrap();
        let p = path.to_str().unwrap();
        assert!(load(p, "", "s3cret pass").is_ok());
        let err = load(p, "", "wrong").unwrap_err();
        assert!(
            matches!(err, CertificateError::InvalidPkcs12 { .. }),
            "{err}"
        );
        assert!(!err.to_string().contains("wrong"));
    }

    #[test]
    fn garbage_is_invalid() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cert.pfx");
        std::fs::write(&path, b"not a certificate").unwrap();
        assert!(matches!(
            load(path.to_str().unwrap(), "", ""),
            Err(CertificateError::InvalidPkcs12 { .. })
        ));
        let pem = dir.path().join("cert.pem");
        std::fs::write(
            &pem,
            b"-----BEGIN CERTIFICATE-----\n!!\n-----END CERTIFICATE-----\n",
        )
        .unwrap();
        assert!(load(pem.to_str().unwrap(), "", "").is_err());
    }

    /// A PKCS#12 file as Windows / `openssl pkcs12 -export` write them.
    pub(crate) fn pkcs12(ck: &rcgen::CertifiedKey<rcgen::KeyPair>, password: &str) -> Vec<u8> {
        let cert = p12_keystore::Certificate::from_der(ck.cert.der()).unwrap();
        let chain =
            p12_keystore::PrivateKeyChain::new(ck.signing_key.serialize_der(), [1u8; 20], [cert]);
        let mut store = p12_keystore::KeyStore::new();
        store.add_entry(
            "sonarr",
            p12_keystore::KeyStoreEntry::PrivateKeyChain(chain),
        );
        store.writer(password).write().unwrap()
    }
}
