use rustls::crypto::aws_lc_rs::{cipher_suite as aes, kx_group as group};
use rustls::crypto::{CryptoProvider, SupportedKxGroup};
use rustls::pki_types::PrivatePkcs8KeyDer;
use rustls::{ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection,
             StreamOwned, SupportedCipherSuite};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

#[inline]
fn provider(suite: SupportedCipherSuite, kx: &'static dyn SupportedKxGroup) -> Arc<CryptoProvider> {
    let mut p = rustls::crypto::aws_lc_rs::default_provider();
    p.cipher_suites = vec![suite];
    p.kx_groups = vec![kx];
    Arc::new(p)
}

fn timeouts(sock: &TcpStream) {
    sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    sock.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
}

fn exercise(suite: SupportedCipherSuite, client_group: &'static dyn SupportedKxGroup,
            trust_server: bool, server_group: &'static dyn SupportedKxGroup) -> (io::Result<[u8; 8]>, io::Result<()>) {
    let name = "viewer.test";
    let viewer = rcgen::generate_simple_self_signed(vec![name.to_owned()]).unwrap();
    let unrelated = rcgen::generate_simple_self_signed(vec![name.to_owned()]).unwrap();
    let mut roots = RootCertStore::empty();
    roots.add(if trust_server { viewer.cert.der() } else { unrelated.cert.der() }.clone()).unwrap();
    let mut client = ClientConfig::builder_with_provider(provider(suite, client_group))
        .with_protocol_versions(&[&rustls::version::TLS13]).unwrap()
        .with_root_certificates(roots).with_no_client_auth();
    client.resumption = rustls::client::Resumption::disabled();

    // Diagnostic only: server identity validated by client, no mutual pairing yet.
    let server = ServerConfig::builder_with_provider(provider(suite, server_group))
        .with_protocol_versions(&[&rustls::version::TLS13]).unwrap()
        .with_no_client_auth().with_single_cert(vec![viewer.cert.der().clone()],
            PrivatePkcs8KeyDer::from(viewer.signing_key.serialize_der()).into()).unwrap();
    let expected_group = server_group.name();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let worker = std::thread::spawn(move || -> io::Result<()> {
        let (sock, _) = listener.accept()?;
        timeouts(&sock);
        let mut link = StreamOwned::new(ServerConnection::new(Arc::new(server)).unwrap(), sock);
        let mut clear = [0; 8];
        link.read_exact(&mut clear)?;
        assert_eq!(&clear, b"UD frame");
        assert_eq!(link.conn.protocol_version(), Some(rustls::ProtocolVersion::TLSv1_3));
        assert_eq!(link.conn.negotiated_cipher_suite().unwrap().suite(), suite.suite());
        assert_eq!(link.conn.negotiated_key_exchange_group().unwrap().name(),
                   expected_group);
        link.write_all(&clear)?;
        link.flush()
    });
    let outcome = (|| {
        let sock = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
        timeouts(&sock);
        let mut link = StreamOwned::new(
            ClientConnection::new(Arc::new(client), name.try_into().unwrap()).unwrap(), sock);
        link.conn.complete_io(&mut link.sock)?;
        assert_eq!(link.conn.protocol_version(), Some(rustls::ProtocolVersion::TLSv1_3));
        assert_eq!(link.conn.negotiated_cipher_suite().unwrap().suite(), suite.suite());
        assert_eq!(link.conn.negotiated_key_exchange_group().unwrap().name(),
                   expected_group);
        link.write_all(b"UD frame")?;
        link.flush()?;
        let mut echoed = [0; 8];
        link.read_exact(&mut echoed)?;
        Ok(echoed)
    })();
    (outcome, worker.join().unwrap())
}

#[test]
fn aes_128_gcm_hybrid() {
    let (a,b) = exercise(aes::TLS13_AES_128_GCM_SHA256, group::X25519MLKEM768, true, group::X25519MLKEM768);
    assert_eq!(a.unwrap(), *b"UD frame");
    b.unwrap();
}

#[test]
fn aes_256_gcm_hybrid() {
    let (a,b) = exercise(aes::TLS13_AES_256_GCM_SHA384, group::X25519MLKEM768, true, group::X25519MLKEM768);
    assert_eq!(a.unwrap(), *b"UD frame");
    b.unwrap();
}

#[test]
fn rejects_untrusted_viewer_before_payload() {
    let (a,b) = exercise(aes::TLS13_AES_256_GCM_SHA384, group::X25519MLKEM768, false, group::X25519MLKEM768);
    assert_eq!(a.unwrap_err().kind(), io::ErrorKind::InvalidData);
    assert!(b.is_err());
}

#[test]
fn rejects_classical_only_peer_before_payload() {
    let (a,b) = exercise(aes::TLS13_AES_256_GCM_SHA384, group::X25519, true, group::X25519MLKEM768);
    assert_eq!(a.unwrap_err().kind(), io::ErrorKind::InvalidData);
    assert!(b.is_err());
}

#[test]
fn chacha20_poly1305_hybrid() {
    let (a,b) = exercise(aes::TLS13_CHACHA20_POLY1305_SHA256, group::X25519MLKEM768, true, group::X25519MLKEM768);
    assert_eq!(a.unwrap(), *b"UD frame");
    b.unwrap();
}

#[test]
fn p256_mlkem768_all_fixed_ciphers() {
    for suite in [aes::TLS13_AES_128_GCM_SHA256, aes::TLS13_AES_256_GCM_SHA384,
                  aes::TLS13_CHACHA20_POLY1305_SHA256] {
        let (a,b) = exercise(suite, group::SECP256R1MLKEM768, true, group::SECP256R1MLKEM768);
        assert_eq!(a.unwrap(), *b"UD frame");
        b.unwrap();
    }
}

#[test]
fn rejects_mismatched_fixed_hybrid_groups() {
    let (a,b) = exercise(aes::TLS13_AES_256_GCM_SHA384, group::SECP256R1MLKEM768,
                         true, group::X25519MLKEM768);
    assert_eq!(a.unwrap_err().kind(), io::ErrorKind::InvalidData);
    assert!(b.is_err());
}
