use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::{io::Write, path::Path};

pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("OS randomness unavailable");
    bytes
}
pub fn token() -> String {
    hex::encode_upper(random::<16>())
}
pub fn digest(value: &str) -> Vec<u8> {
    Sha256::digest(value.as_bytes()).to_vec()
}

pub fn password_hash(password: &str) -> String {
    let salt = SaltString::encode_b64(&random::<16>()).expect("fixed salt length");
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .expect("valid parameters")
        .to_string()
}
pub fn verify_password(hash: &str, password: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|hash| {
        Argon2::default()
            .verify_password(password.as_bytes(), &hash)
            .is_ok()
    })
}

pub fn write_secret(path: &Path, content: &str) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(content.as_bytes())
}

pub struct Keys {
    cipher: Aes256Gcm,
    mac: [u8; 32],
}
impl Keys {
    pub fn load(path: &Path, first: bool) -> std::io::Result<Self> {
        if first && !path.exists() {
            write_secret(path, &hex::encode(random::<64>()))?;
        }
        let mut bytes = [0; 64];
        hex::decode_to_slice(std::fs::read_to_string(path)?.trim(), &mut bytes)
            .map_err(std::io::Error::other)?;
        Ok(Self::from_bytes(bytes))
    }
    pub(super) fn from_bytes(bytes: [u8; 64]) -> Self {
        Self {
            cipher: Aes256Gcm::new_from_slice(&bytes[..32]).unwrap(),
            mac: bytes[32..].try_into().unwrap(),
        }
    }
    pub fn fingerprint(&self, value: &str) -> Vec<u8> {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&self.mac).unwrap();
        mac.update(value.as_bytes());
        mac.finalize().into_bytes().to_vec()
    }
    pub fn seal(&self, slug: &str, value: &str) -> Vec<u8> {
        let nonce = random::<12>();
        let encrypted = self
            .cipher
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: value.as_bytes(),
                    aad: slug.as_bytes(),
                },
            )
            .expect("bounded card length");
        [nonce.as_slice(), &encrypted].concat()
    }
    pub fn open(&self, slug: &str, value: &[u8]) -> Option<String> {
        let (nonce, body) = value.split_at_checked(12)?;
        let bytes = self
            .cipher
            .decrypt(
                Nonce::from_slice(nonce),
                Payload {
                    msg: body,
                    aad: slug.as_bytes(),
                },
            )
            .ok()?;
        String::from_utf8(bytes).ok()
    }
}
