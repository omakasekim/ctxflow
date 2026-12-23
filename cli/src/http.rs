//! One way out to the network. Keys travel in headers only, never in a URL. Redirects are not followed, as the
//! headers would go with them, and a key that a server repeats in its reply is taken out before anything reads it.
//!
//! TLS offers the hybrid X25519 + ML-KEM-768 key exchange (`X25519MLKEM768`, FIPS 203) first, so prompts and API
//! keys recorded in transit today cannot be decrypted later by a quantum computer. A server that does not support it
//! falls back to its best classical group.
use crate::util::R;
use rustls::crypto::aws_lc_rs::{default_provider, kx_group};
use rustls::crypto::CryptoProvider;
use std::sync::Arc;
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig};

pub struct Resp {
    pub status: u16,
    pub body: String,
}

const MAX_RESPONSE: u64 = 64 * 1024 * 1024;

/// aws-lc-rs with the key exchange groups in order of preference: post-quantum hybrid first, classical after it.
fn crypto_provider() -> Arc<CryptoProvider> {
    let mut provider = default_provider();
    provider.kx_groups = vec![kx_group::X25519MLKEM768, kx_group::X25519, kx_group::SECP256R1, kx_group::SECP384R1];
    Arc::new(provider)
}

fn tls_config(roots: RootCerts) -> TlsConfig {
    TlsConfig::builder().root_certs(roots).unversioned_rustls_crypto_provider(crypto_provider()).build()
}

fn agent_with(timeout_secs: u64, tls: TlsConfig) -> ureq::Agent {
    ureq::Agent::config_builder().tls_config(tls).timeout_global(Some(Duration::from_secs(timeout_secs))).max_redirects(0).http_status_as_error(false).build().into()
}

fn agent(timeout_secs: u64) -> ureq::Agent {
    agent_with(timeout_secs, tls_config(RootCerts::WebPki))
}

fn read(mut r: ureq::http::Response<ureq::Body>) -> R<Resp> {
    let status = r.status().as_u16();
    let body = r.body_mut().with_config().limit(MAX_RESPONSE).read_to_string().map_err(|e| e.to_string())?;
    Ok(Resp { status, body })
}

pub fn post_json(url: &str, headers: &[(&str, String)], body: &str, timeout_secs: u64) -> R<Resp> {
    let mut req = agent(timeout_secs).post(url).header("Content-Type", "application/json");
    for (k, v) in headers {
        req = req.header(*k, v.as_str());
    }
    let hide = |text: String| headers.iter().fold(text, |t, (name, value)| hide_key(&t, name, value));
    match req.send(body).map_err(|e| e.to_string()).and_then(read) {
        Ok(r) => Ok(Resp { status: r.status, body: hide(r.body) }),
        Err(e) => Err(hide(e)),
    }
}

/// Header names that carry a key.
const KEY_HEADERS: [&str; 3] = ["Authorization", "x-api-key", "x-goog-api-key"];

fn hide_key(text: &str, header: &str, value: &str) -> String {
    let key = value.strip_prefix("Bearer ").unwrap_or(value).trim();
    // A shorter one is not a key, and removing it would only garble the reply.
    if KEY_HEADERS.contains(&header) && key.len() >= 6 {
        text.replace(key, "[key removed]")
    } else {
        text.to_string()
    }
}

pub fn get(url: &str, timeout_secs: u64) -> R<Resp> {
    read(agent(timeout_secs).get(url).call().map_err(|e| e.to_string())?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::crypto::SupportedKxGroup;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    use rustls::{NamedGroup, ServerConfig, ServerConnection, StreamOwned};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread::JoinHandle;
    use ureq::tls::Certificate;

    /// A one-request HTTPS server on 127.0.0.1 that accepts only `groups`. It answers `ok` and reports the group the
    /// handshake agreed on.
    fn serve_once(groups: Vec<&'static dyn SupportedKxGroup>) -> (u16, CertificateDer<'static>, JoinHandle<Option<NamedGroup>>) {
        let generated = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).expect("test certificate");
        let cert = generated.cert.der().clone();
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(generated.signing_key.serialize_der()));
        let mut provider = default_provider();
        provider.kx_groups = groups;
        let config = ServerConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .expect("protocol versions")
            .with_no_client_auth()
            .with_single_cert(vec![cert.clone()], key)
            .expect("server certificate");
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = listener.local_addr().expect("local address").port();
        let server = std::thread::spawn(move || {
            let (socket, _) = listener.accept().ok()?;
            socket.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
            let mut tls = StreamOwned::new(ServerConnection::new(Arc::new(config)).ok()?, socket);
            let mut request = Vec::new();
            let mut chunk = [0u8; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = tls.read(&mut chunk).ok()?;
                if n == 0 {
                    return None;
                }
                request.extend_from_slice(&chunk[..n]);
            }
            let group = tls.conn.negotiated_key_exchange_group().map(|g| g.name());
            tls.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").ok()?;
            tls.conn.send_close_notify();
            tls.flush().ok()?;
            group
        });
        (port, cert, server)
    }

    fn fetch(port: u16, cert: &CertificateDer<'static>) -> R<Resp> {
        let roots = RootCerts::new_with_certs(&[Certificate::from_der(cert.as_ref()).to_owned()]);
        read(agent_with(10, tls_config(roots)).get(&format!("https://localhost:{port}/")).call().map_err(|e| e.to_string())?)
    }

    #[test]
    fn hybrid_ml_kem_is_offered_first() {
        let groups: Vec<NamedGroup> = crypto_provider().kx_groups.iter().map(|g| g.name()).collect();
        assert_eq!(groups.first(), Some(&NamedGroup::X25519MLKEM768));
        assert!(groups.contains(&NamedGroup::X25519), "classical fallback for servers without ML-KEM");
    }

    #[test]
    fn handshake_with_a_post_quantum_only_server_uses_x25519mlkem768() {
        let (port, cert, server) = serve_once(vec![kx_group::X25519MLKEM768]);
        let resp = fetch(port, &cert).expect("request over hybrid TLS");
        assert_eq!((resp.status, resp.body.as_str()), (200, "ok"));
        assert_eq!(server.join().expect("server thread"), Some(NamedGroup::X25519MLKEM768));
    }

    #[test]
    fn a_classical_only_server_still_connects() {
        let (port, cert, server) = serve_once(vec![kx_group::X25519]);
        let resp = fetch(port, &cert).expect("request over classical TLS");
        assert_eq!(resp.status, 200);
        assert_eq!(server.join().expect("server thread"), Some(NamedGroup::X25519));
    }

    #[test]
    fn an_untrusted_certificate_is_refused() {
        let (port, _, server) = serve_once(vec![kx_group::X25519MLKEM768]);
        let other = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).expect("test certificate");
        assert!(fetch(port, other.cert.der()).is_err());
        assert_eq!(server.join().expect("server thread"), None);
    }
}
