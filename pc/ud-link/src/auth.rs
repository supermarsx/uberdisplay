//! Identity certificates, fingerprints, the pairing proof and the TLS
//! configuration.
//!
//! Nothing here is new cryptography:
//!
//! * TLS 1.3 comes from `rustls` (inside QUIC, through `quinn`).
//! * Each side has a long-lived self-signed certificate. There is no CA, so
//!   the certificate verifiers accept any certificate, but they do verify
//!   the handshake signature. A peer therefore always proves possession of
//!   the private key behind the certificate it shows, which is what makes
//!   the SPKI fingerprint meaningful.
//! * Paired peers prove knowledge of `pairKey` bound to the TLS session:
//!   `HMAC-SHA256(pairKey, role ‖ exporter)` where `exporter` is the TLS
//!   exporter (RFC 8446 section 7.5, RFC 5705 interface) with label
//!   `EXPORTER-uberdisplay-auth` and context `hostId ‖ deviceId`. This is
//!   the `tls-exporter` channel binding idea of RFC 9266 with our own label:
//!   a man in the middle holds two TLS sessions with two different
//!   exporters, so a proof made for one is worthless on the other.
//!
//! Proofs are compared in constant time (`ring::hmac::verify`). Keys,
//! exporter output and proofs are never formatted or logged.

use std::fmt;
use std::sync::Arc;

use ring::{digest, hmac};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls13_signature, CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};

use crate::error::LinkError;
use crate::wire::{self, PROOF_LEN};

/// Length of a pairing key (spec 7.6).
pub const PAIR_KEY_LEN: usize = 32;
/// Length of an SPKI fingerprint (SHA-256).
pub const FINGERPRINT_LEN: usize = 32;

/// Where the caller keeps this side's identity. The blob holds a private
/// key: keep it in app-private storage that is left out of backups.
pub trait IdentityStore: Send + Sync {
    /// The stored blob, or `None` when there is none yet.
    fn load(&self) -> Option<Vec<u8>>;
    /// Stores the blob; an error makes [`Identity::load_or_create`] fail.
    fn save(&self, blob: &[u8]) -> Result<(), String>;
}

/// A certificate and its private key.
#[derive(Clone)]
pub struct Identity {
    cert_der: Vec<u8>,
    key_pkcs8_der: Vec<u8>,
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The key never appears in debug output.
        match spki_fingerprint(&self.cert_der) {
            Ok(fp) => write!(f, "Identity(spki {})", fingerprint_hex(&fp)),
            Err(_) => write!(f, "Identity(unreadable certificate)"),
        }
    }
}

const BLOB_MAGIC: &[u8; 4] = b"UDID";
const BLOB_VERSION: u8 = 1;

impl Identity {
    /// A new ECDSA P-256 key and a self-signed certificate for it.
    pub fn generate() -> Result<Self, LinkError> {
        let key = rcgen::KeyPair::generate().map_err(|e| LinkError::Tls(e.to_string()))?;
        let mut params =
            rcgen::CertificateParams::new(vec![wire::SERVER_NAME.to_string()]).map_err(|e| LinkError::Tls(e.to_string()))?;
        params.distinguished_name = rcgen::DistinguishedName::new();
        params.distinguished_name.push(rcgen::DnType::CommonName, "UberDisplay link");
        let cert = params.self_signed(&key).map_err(|e| LinkError::Tls(e.to_string()))?;
        Ok(Self { cert_der: cert.der().to_vec(), key_pkcs8_der: key.serialize_der() })
    }

    /// Loads the identity from the store, or generates one and stores it.
    /// A blob that does not parse is replaced.
    pub fn load_or_create(store: &dyn IdentityStore) -> Result<Self, LinkError> {
        if let Some(identity) = store.load().and_then(|blob| Self::from_blob(&blob).ok()) {
            return Ok(identity);
        }
        let identity = Self::generate()?;
        store.save(&identity.to_blob()).map_err(LinkError::Io)?;
        Ok(identity)
    }

    /// `UDID 01`, `u32` certificate length, certificate DER, `u32` key
    /// length, PKCS#8 key DER. Contains the private key.
    pub fn to_blob(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(13 + self.cert_der.len() + self.key_pkcs8_der.len());
        out.extend_from_slice(BLOB_MAGIC);
        out.push(BLOB_VERSION);
        out.extend_from_slice(&(self.cert_der.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.cert_der);
        out.extend_from_slice(&(self.key_pkcs8_der.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.key_pkcs8_der);
        out
    }

    pub fn from_blob(blob: &[u8]) -> Result<Self, LinkError> {
        let bad = || LinkError::Tls("identity blob is malformed".into());
        if blob.len() < 9 || &blob[..4] != BLOB_MAGIC || blob[4] != BLOB_VERSION {
            return Err(bad());
        }
        let cert_len = u32::from_le_bytes(blob[5..9].try_into().unwrap()) as usize;
        let key_at = 9usize.checked_add(cert_len).ok_or_else(bad)?;
        if blob.len() < key_at + 4 {
            return Err(bad());
        }
        let key_len = u32::from_le_bytes(blob[key_at..key_at + 4].try_into().unwrap()) as usize;
        if blob.len() != key_at + 4 + key_len {
            return Err(bad());
        }
        let identity = Self { cert_der: blob[9..key_at].to_vec(), key_pkcs8_der: blob[key_at + 4..].to_vec() };
        // Both halves must be usable, otherwise the caller should regenerate.
        spki_fingerprint(&identity.cert_der)?;
        rustls::crypto::ring::sign::any_supported_type(&identity.private_key()).map_err(|_| bad())?;
        Ok(identity)
    }

    pub fn certificate_der(&self) -> &[u8] {
        &self.cert_der
    }

    /// SHA-256 of this identity's SubjectPublicKeyInfo.
    pub fn fingerprint(&self) -> [u8; FINGERPRINT_LEN] {
        spki_fingerprint(&self.cert_der).expect("checked when the identity was made")
    }

    fn private_key(&self) -> PrivateKeyDer<'static> {
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key_pkcs8_der.clone()))
    }

    fn chain(&self) -> Vec<CertificateDer<'static>> {
        vec![CertificateDer::from(self.cert_der.clone())]
    }
}

/// SHA-256 of the SubjectPublicKeyInfo of a DER certificate.
pub fn spki_fingerprint(cert_der: &[u8]) -> Result<[u8; FINGERPRINT_LEN], LinkError> {
    let der = CertificateDer::from(cert_der);
    let cert = webpki::EndEntityCert::try_from(&der).map_err(|_| LinkError::Tls("certificate does not parse".into()))?;
    let spki = cert.subject_public_key_info();
    let hash = digest::digest(&digest::SHA256, spki.as_ref());
    Ok(hash.as_ref().try_into().expect("SHA-256 is 32 bytes"))
}

/// Lowercase hex of a fingerprint.
pub fn fingerprint_hex(fingerprint: &[u8; FINGERPRINT_LEN]) -> String {
    fingerprint.iter().map(|b| format!("{b:02x}")).collect()
}

/// The first 16 hex digits, the form the mDNS `fp` hint and a prompt use.
pub fn fingerprint_short(fingerprint: &[u8; FINGERPRINT_LEN]) -> String {
    fingerprint_hex(fingerprint)[..16].to_string()
}

/// Which side made a proof.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProofRole {
    Host,
    Device,
}

impl ProofRole {
    fn prefix(self) -> &'static [u8] {
        match self {
            Self::Host => b"host",
            Self::Device => b"device",
        }
    }
}

/// Exporter context: `hostId ‖ deviceId` as ASCII. Both ids must be the 32
/// hex digits of spec 7.6, which keeps the concatenation unambiguous.
pub fn exporter_context(host_id: &str, device_id: &str) -> Result<Vec<u8>, LinkError> {
    let ok = |id: &str| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit());
    if !ok(host_id) || !ok(device_id) {
        return Err(LinkError::Invalid("a paired link needs host and device ids of 32 hex digits".into()));
    }
    let mut context = Vec::with_capacity(64);
    context.extend_from_slice(host_id.as_bytes());
    context.extend_from_slice(device_id.as_bytes());
    Ok(context)
}

/// `HMAC-SHA256(pairKey, role ‖ exporter)`.
pub fn pairing_proof(pair_key: &[u8; PAIR_KEY_LEN], role: ProofRole, exporter: &[u8]) -> [u8; PROOF_LEN] {
    let key = hmac::Key::new(hmac::HMAC_SHA256, pair_key);
    let mut ctx = hmac::Context::with_key(&key);
    ctx.update(role.prefix());
    ctx.update(exporter);
    ctx.sign().as_ref().try_into().expect("HMAC-SHA256 is 32 bytes")
}

/// Constant-time check of a proof.
pub fn verify_pairing_proof(pair_key: &[u8; PAIR_KEY_LEN], role: ProofRole, exporter: &[u8], proof: &[u8; PROOF_LEN]) -> bool {
    let key = hmac::Key::new(hmac::HMAC_SHA256, pair_key);
    let mut message = Vec::with_capacity(6 + exporter.len());
    message.extend_from_slice(role.prefix());
    message.extend_from_slice(exporter);
    hmac::verify(&key, &message, proof).is_ok()
}

/// Constant-time comparison of two fingerprints.
pub fn fingerprints_equal(a: &[u8; FINGERPRINT_LEN], b: &[u8; FINGERPRINT_LEN]) -> bool {
    a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ---------------------------------------------------------------------------
// TLS configuration
// ---------------------------------------------------------------------------

/// The `ring` provider. rustls marks it deprecated because it has no
/// post-quantum key exchange; it is kept because it builds with nothing but
/// a C compiler on Windows and with the Android NDK, where the alternative
/// (aws-lc-rs) needs CMake and, on Windows, NASM. Key exchange is therefore
/// X25519 or P-256/P-384 only.
#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Accepts any certificate that parses, and verifies the handshake
/// signature against it. Authentication happens after the handshake, with
/// the pairing proof and the fingerprint pin.
#[derive(Debug)]
struct AnyCertificate {
    algorithms: WebPkiSupportedAlgorithms,
}

impl AnyCertificate {
    fn new(provider: &CryptoProvider) -> Self {
        Self { algorithms: provider.signature_verification_algorithms }
    }

    fn check(cert: &CertificateDer<'_>) -> Result<(), rustls::Error> {
        webpki::EndEntityCert::try_from(cert)
            .map(|_| ())
            .map_err(|_| rustls::Error::InvalidCertificate(rustls::CertificateError::BadEncoding))
    }
}

impl ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Self::check(end_entity)?;
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::PeerIncompatible(rustls::PeerIncompatible::Tls12NotOffered))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

impl ClientCertVerifier for AnyCertificate {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn client_auth_mandatory(&self) -> bool {
        true
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        Self::check(end_entity)?;
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::PeerIncompatible(rustls::PeerIncompatible::Tls12NotOffered))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// TLS 1.3 client configuration for the dialing side (the host).
pub(crate) fn client_tls(identity: &Identity) -> Result<rustls::ClientConfig, LinkError> {
    let provider = provider();
    let verifier = Arc::new(AnyCertificate::new(&provider));
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| LinkError::Tls(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_client_auth_cert(identity.chain(), identity.private_key())
        .map_err(|e| LinkError::Tls(e.to_string()))?;
    config.alpn_protocols = vec![wire::ALPN.to_vec()];
    Ok(config)
}

/// TLS 1.3 server configuration for the listening side (the device). The
/// client certificate is mandatory, so the device can pin the host too.
pub(crate) fn server_tls(identity: &Identity) -> Result<rustls::ServerConfig, LinkError> {
    let provider = provider();
    let verifier = Arc::new(AnyCertificate::new(&provider));
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| LinkError::Tls(e.to_string()))?
        .with_client_cert_verifier(verifier)
        .with_single_cert(identity.chain(), identity.private_key())
        .map_err(|e| LinkError::Tls(e.to_string()))?;
    config.alpn_protocols = vec![wire::ALPN.to_vec()];
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    /// The fixed vectors of `PROTOCOL.md` section 4.3. `pairKey` is the one
    /// from the pairing vectors of spec 7.6; the exporter is bytes 00..1f.
    #[test]
    fn pairing_proof_vectors() {
        let pair_key: [u8; 32] = hex("715d27c91532bb036df7329ef0aeb0cf0fb5a768213862f4324ff1488e987a04").try_into().unwrap();
        let exporter: Vec<u8> = (0u8..32).collect();
        let host = pairing_proof(&pair_key, ProofRole::Host, &exporter);
        let device = pairing_proof(&pair_key, ProofRole::Device, &exporter);
        assert_eq!(host.to_vec(), hex("b33f9d6bab1c085f4145a431a0295b9ecf8eac74f9dec013544afbe32add7d79"));
        assert_eq!(device.to_vec(), hex("a905f9eb5738ba1b9dd530417c62c5ff44350f99bf83db837d22d236a561ad38"));

        assert!(verify_pairing_proof(&pair_key, ProofRole::Host, &exporter, &host));
        assert!(verify_pairing_proof(&pair_key, ProofRole::Device, &exporter, &device));
        // A proof never verifies for the other role, another key or another session.
        assert!(!verify_pairing_proof(&pair_key, ProofRole::Device, &exporter, &host));
        let mut other_key = pair_key;
        other_key[0] ^= 1;
        assert!(!verify_pairing_proof(&other_key, ProofRole::Host, &exporter, &host));
        let other_session: Vec<u8> = (1u8..33).collect();
        assert!(!verify_pairing_proof(&pair_key, ProofRole::Host, &other_session, &host));
    }

    #[test]
    fn exporter_context_is_the_two_ids() {
        let context = exporter_context("ffeeddccbbaa99887766554433221100", "00112233445566778899aabbccddeeff").unwrap();
        assert_eq!(context, b"ffeeddccbbaa9988776655443322110000112233445566778899aabbccddeeff");
        assert!(exporter_context("short", "00112233445566778899aabbccddeeff").is_err());
        assert!(exporter_context("ffeeddccbbaa99887766554433221100", "zz112233445566778899aabbccddeeff").is_err());
    }

    #[test]
    fn identity_survives_its_blob_and_keeps_its_fingerprint() {
        let identity = Identity::generate().unwrap();
        let again = Identity::from_blob(&identity.to_blob()).unwrap();
        assert_eq!(identity.fingerprint(), again.fingerprint());
        assert_ne!(identity.fingerprint(), Identity::generate().unwrap().fingerprint());
        assert!(Identity::from_blob(b"UDID\x01\x00").is_err());
        let mut cut = identity.to_blob();
        cut.pop();
        assert!(Identity::from_blob(&cut).is_err());
    }

    #[test]
    fn debug_output_does_not_contain_the_key() {
        let identity = Identity::generate().unwrap();
        let text = format!("{identity:?}");
        assert!(text.starts_with("Identity(spki "));
        assert_eq!(text.len(), "Identity(spki )".len() + 64);
    }

    struct MemoryStore(Mutex<Option<Vec<u8>>>);

    impl IdentityStore for MemoryStore {
        fn load(&self) -> Option<Vec<u8>> {
            self.0.lock().unwrap().clone()
        }
        fn save(&self, blob: &[u8]) -> Result<(), String> {
            *self.0.lock().unwrap() = Some(blob.to_vec());
            Ok(())
        }
    }

    #[test]
    fn load_or_create_generates_once_and_replaces_a_broken_blob() {
        let store = MemoryStore(Mutex::new(None));
        let first = Identity::load_or_create(&store).unwrap();
        let second = Identity::load_or_create(&store).unwrap();
        assert_eq!(first.fingerprint(), second.fingerprint());

        *store.0.lock().unwrap() = Some(b"garbage".to_vec());
        let third = Identity::load_or_create(&store).unwrap();
        assert_ne!(first.fingerprint(), third.fingerprint());
        assert_eq!(Identity::load_or_create(&store).unwrap().fingerprint(), third.fingerprint());
    }

    #[test]
    fn fingerprint_helpers() {
        let fp = [0xabu8; 32];
        assert_eq!(fingerprint_short(&fp), "abababababababab");
        assert!(fingerprints_equal(&fp, &[0xab; 32]));
        let mut other = fp;
        other[31] = 0;
        assert!(!fingerprints_equal(&fp, &other));
    }
}
