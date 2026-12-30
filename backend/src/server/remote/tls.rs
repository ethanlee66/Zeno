//! The key behind the LAN listener. Phones trust exactly this key (its SHA-256 is in the pairing code), not a name, an
//! address or a date, so the certificate around it is made anew at every start and only the key is stored.
use crate::base::util::{self, Lock, Result};
use base64::Engine;
use rcgen::{CertificateParams, DnType, KeyPair, PKCS_ECDSA_P256_SHA256};
use rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer};
use sha2::{Digest, Sha256};
use std::{path::{Path, PathBuf}, sync::Arc};

const TLS_LOCK: &str = "remote-tls.lock";

fn key_path(root: &Path) -> PathBuf { root.join("state/remote/lan-key.pem") }

/// SHA-256 of a DER SubjectPublicKeyInfo as unpadded Base64url: what a phone compares.
pub fn pin_of(spki: &[u8]) -> String { base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(spki)) }

pub struct Identity { key: KeyPair }
impl Identity {
    /// `None` while there is no key; `Err` when there is one that cannot be used.
    pub fn load(root: &Path) -> Result<Option<Self>> {
        let pem = util::read_text(&key_path(root))?;
        if pem.is_empty() { return Ok(None); }
        KeyPair::from_pem(&pem).map(|key| Some(Self { key })).map_err(|e| format!("LAN key unusable: {e}"))
    }

    /// Never replaces an unusable key: that would lock out every paired phone without anyone asking for it.
    pub fn load_or_create(root: &Path) -> Result<Self> {
        if let Some(id) = Self::load(root)? { return Ok(id); }
        let _lock = Lock::acquire(root, TLS_LOCK)?;
        match Self::load(root)? { Some(id) => Ok(id), None => Self::create(root) }
    }

    /// A new key: phones paired with the old one refuse this computer on the LAN from now on.
    pub fn rotate(root: &Path) -> Result<Self> {
        let _lock = Lock::acquire(root, TLS_LOCK)?;
        Self::create(root)
    }

    fn create(root: &Path) -> Result<Self> {
        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).map_err(|e| format!("LAN key not created: {e}"))?;
        util::write_private(&key_path(root), key.serialize_pem().as_bytes())?;
        Ok(Self { key })
    }

    pub fn pin(&self) -> String { pin_of(&self.key.public_key_der()) }

    /// The start of the pin for people to compare, as the phone shows it: `ABCD:EF01:2345:6789`.
    pub fn fingerprint(&self) -> String {
        Sha256::digest(self.key.public_key_der())[..8].chunks(2).map(|b| format!("{:02X}{:02X}", b[0], b[1])).collect::<Vec<_>>().join(":")
    }

    #[allow(deprecated)] // ring, like every other TLS connection here; phones do not offer post-quantum algorithms.
    pub fn server_config(&self) -> Result<Arc<ServerConfig>> {
        let failed = |e: &dyn std::fmt::Display| format!("LAN certificate not usable: {e}");
        let mut params = CertificateParams::default();
        params.distinguished_name.push(DnType::CommonName, "Zeno LAN");
        let cert = params.self_signed(&self.key).map_err(|e| failed(&e))?;
        let mut cfg = ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions().map_err(|e| failed(&e))?
            .with_no_client_auth()
            .with_single_cert(vec![cert.der().clone()], PrivatePkcs8KeyDer::from(self.key.serialize_der()).into()).map_err(|e| failed(&e))?;
        cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Arc::new(cfg))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_stays_until_it_is_replaced_on_purpose() {
        let root = util::test_root();
        let r = root.path();
        assert!(Identity::load(r).unwrap().is_none());
        let first = Identity::load_or_create(r).unwrap();
        assert_eq!((first.pin().len(), first.fingerprint().len()), (43, 19));
        assert!(first.server_config().is_ok());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(key_path(r)).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(Identity::load_or_create(r).unwrap().pin(), first.pin());
        assert_ne!(Identity::rotate(r).unwrap().pin(), first.pin());
        std::fs::write(key_path(r), "not a key").unwrap();
        assert!(Identity::load_or_create(r).is_err());
        assert_eq!(util::read_text(&key_path(r)).unwrap(), "not a key");
    }
}
