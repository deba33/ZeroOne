//! Password-based encryption for the database file and backups.
//!
//! - Key derivation: Argon2id (memory-hard, ~0.5 s per attempt by design).
//! - Encryption: XChaCha20-Poly1305 with a fresh random 192-bit nonce on every
//!   write. The whole header is authenticated as associated data, so any
//!   change to the file (header or body) is detected.
//!
//! File layout (all integers little-endian):
//! `magic[8] | m_cost u32 | t_cost u32 | p_cost u32 | salt[16] | nonce[24] | ciphertext+tag`

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key as AeadKey, XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

/// Encrypted database file.
pub const VAULT_MAGIC: &[u8; 8] = b"ZOVAULT1";
/// Encrypted backup file (`.zob`).
pub const BACKUP_MAGIC: &[u8; 8] = b"ZOBACKP1";

const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;
const HEADER_LEN: usize = 8 + 12 + SALT_LEN + NONCE_LEN;
const TAG_LEN: usize = 16;

pub const MIN_PASSWORD_LEN: usize = 8;

/// Argon2id cost settings stored in each file, so they can be raised later
/// without breaking old files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KdfParams {
    /// Memory in KiB.
    pub m_cost: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl KdfParams {
    /// 64 MiB, 3 passes: the OWASP-recommended range for Argon2id.
    pub const DEFAULT: KdfParams = KdfParams { m_cost: 64 * 1024, t_cost: 3, p_cost: 1 };
    /// Cheap settings for unit tests only.
    #[cfg(test)]
    pub const TEST: KdfParams = KdfParams { m_cost: 64, t_cost: 1, p_cost: 1 };

    /// Refuse absurd values from a damaged or hostile file (memory blow-up).
    fn is_sane(self) -> bool {
        (8..=1024 * 1024).contains(&self.m_cost) && (1..=20).contains(&self.t_cost) && (1..=16).contains(&self.p_cost)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CryptoError {
    /// Not a file of the expected kind (wrong magic or too short).
    NotOurFile,
    /// Authentication failed: wrong password, or the file was modified.
    WrongPassword,
    /// The header holds values we won't process.
    Corrupt,
    /// The system random generator or the KDF failed.
    Internal,
}

impl std::fmt::Display for CryptoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            CryptoError::NotOurFile => "This isn't a ZeroOne encrypted file.",
            CryptoError::WrongPassword => "Wrong password.",
            CryptoError::Corrupt => "The file is damaged.",
            CryptoError::Internal => "Encryption failed unexpectedly.",
        })
    }
}

impl std::error::Error for CryptoError {}

/// A derived key plus the salt/params it came from. The key bytes are wiped
/// from memory when dropped.
#[derive(Clone)]
pub struct SecretKey {
    key: Zeroizing<[u8; 32]>,
    salt: [u8; SALT_LEN],
    params: KdfParams,
}

impl std::fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretKey(..)")
    }
}

fn random_bytes<const N: usize>() -> Result<[u8; N], CryptoError> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).map_err(|_| CryptoError::Internal)?;
    Ok(buf)
}

impl SecretKey {
    /// Derive a key for `password` with a new random salt (for new files and
    /// password changes). Slow on purpose.
    pub fn generate(password: &str, params: KdfParams) -> Result<SecretKey, CryptoError> {
        Self::derive(password, random_bytes::<SALT_LEN>()?, params)
    }

    fn derive(password: &str, salt: [u8; SALT_LEN], params: KdfParams) -> Result<SecretKey, CryptoError> {
        if !params.is_sane() {
            return Err(CryptoError::Corrupt);
        }
        let p = Params::new(params.m_cost, params.t_cost, params.p_cost, Some(32)).map_err(|_| CryptoError::Corrupt)?;
        let mut key = Zeroizing::new([0u8; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, p)
            .hash_password_into(password.as_bytes(), &salt, key.as_mut())
            .map_err(|_| CryptoError::Internal)?;
        Ok(SecretKey { key, salt, params })
    }

    /// Whether `password` produces this same key (constant-time compare).
    pub fn matches(&self, password: &str) -> bool {
        match Self::derive(password, self.salt, self.params) {
            Ok(other) => self.key.iter().zip(other.key.iter()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0,
            Err(_) => false,
        }
    }

    /// Encrypt `plaintext` into a self-describing file body.
    pub fn seal(&self, magic: &[u8; 8], plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let nonce = random_bytes::<NONCE_LEN>()?;
        let mut out = Vec::with_capacity(HEADER_LEN + plaintext.len() + TAG_LEN);
        out.extend_from_slice(magic);
        out.extend_from_slice(&self.params.m_cost.to_le_bytes());
        out.extend_from_slice(&self.params.t_cost.to_le_bytes());
        out.extend_from_slice(&self.params.p_cost.to_le_bytes());
        out.extend_from_slice(&self.salt);
        out.extend_from_slice(&nonce);
        let cipher = XChaCha20Poly1305::new(&AeadKey::from(*self.key));
        let ct = cipher
            .encrypt(&XNonce::from(nonce), Payload { msg: plaintext, aad: &out[..HEADER_LEN] })
            .map_err(|_| CryptoError::Internal)?;
        out.extend_from_slice(&ct);
        Ok(out)
    }
}

impl SecretKey {
    /// Decrypt a file sealed with this same key (no slow key derivation).
    pub fn unseal(&self, magic: &[u8; 8], data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
        if !is_sealed(magic, data) {
            return Err(CryptoError::NotOurFile);
        }
        if data[20..20 + SALT_LEN] != self.salt {
            return Err(CryptoError::WrongPassword);
        }
        let mut nonce = [0u8; NONCE_LEN];
        nonce.copy_from_slice(&data[20 + SALT_LEN..HEADER_LEN]);
        let cipher = XChaCha20Poly1305::new(&AeadKey::from(*self.key));
        cipher
            .decrypt(&XNonce::from(nonce), Payload { msg: &data[HEADER_LEN..], aad: &data[..HEADER_LEN] })
            .map(Zeroizing::new)
            .map_err(|_| CryptoError::WrongPassword)
    }
}

/// Whether `data` starts like a file of the given kind.
pub fn is_sealed(magic: &[u8; 8], data: &[u8]) -> bool {
    data.len() >= HEADER_LEN + TAG_LEN && &data[..8] == magic
}

/// Decrypt a sealed file with `password`. Returns the plaintext and the key,
/// so the caller can keep writing with it without re-deriving.
pub fn open(password: &str, magic: &[u8; 8], data: &[u8]) -> Result<(Zeroizing<Vec<u8>>, SecretKey), CryptoError> {
    if !is_sealed(magic, data) {
        return Err(CryptoError::NotOurFile);
    }
    let u32_at = |i: usize| u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
    let params = KdfParams { m_cost: u32_at(8), t_cost: u32_at(12), p_cost: u32_at(16) };
    let mut salt = [0u8; SALT_LEN];
    salt.copy_from_slice(&data[20..20 + SALT_LEN]);
    let mut nonce = [0u8; NONCE_LEN];
    nonce.copy_from_slice(&data[20 + SALT_LEN..HEADER_LEN]);

    let key = SecretKey::derive(password, salt, params)?;
    let cipher = XChaCha20Poly1305::new(&AeadKey::from(*key.key));
    let plain = cipher
        .decrypt(&XNonce::from(nonce), Payload { msg: &data[HEADER_LEN..], aad: &data[..HEADER_LEN] })
        .map_err(|_| CryptoError::WrongPassword)?;
    Ok((Zeroizing::new(plain), key))
}

/// 0 = too short, 1 weak, 2 fair, 3 good, 4 strong. Advisory only.
pub fn strength(password: &str) -> u8 {
    let len = password.chars().count();
    if len < MIN_PASSWORD_LEN {
        return 0;
    }
    let classes = [
        password.chars().any(|c| c.is_lowercase()),
        password.chars().any(|c| c.is_uppercase()),
        password.chars().any(|c| c.is_ascii_digit()),
        password.chars().any(|c| !c.is_alphanumeric()),
    ]
    .iter()
    .filter(|b| **b)
    .count();
    let mut score = 1;
    if len >= 12 {
        score += 1;
    }
    if classes >= 3 {
        score += 1;
    }
    if len >= 16 || (len >= 12 && classes == 4) {
        score += 1;
    }
    score.min(4)
}

pub fn strength_label(score: u8) -> &'static str {
    match score {
        0 => "Too short",
        1 => "Weak",
        2 => "Fair",
        3 => "Good",
        _ => "Strong",
    }
}

/// Write `bytes` to `path` without ever leaving a half-written file: write a
/// temp file next to it, flush it to disk, then rename over the original.
pub fn atomic_write(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_key_reuse() {
        let key = SecretKey::generate("correct horse", KdfParams::TEST).unwrap();
        let sealed = key.seal(VAULT_MAGIC, b"hello db").unwrap();
        assert!(is_sealed(VAULT_MAGIC, &sealed));
        assert!(!is_sealed(BACKUP_MAGIC, &sealed));
        let (plain, key2) = open("correct horse", VAULT_MAGIC, &sealed).unwrap();
        assert_eq!(plain.as_slice(), b"hello db");
        // the returned key keeps working, with a new nonce each time
        let again = key2.seal(VAULT_MAGIC, b"v2").unwrap();
        assert_ne!(again[20 + SALT_LEN..HEADER_LEN], sealed[20 + SALT_LEN..HEADER_LEN]);
        assert_eq!(open("correct horse", VAULT_MAGIC, &again).unwrap().0.as_slice(), b"v2");
    }

    #[test]
    fn wrong_password_and_tampering_fail() {
        let key = SecretKey::generate("pw-12345", KdfParams::TEST).unwrap();
        let sealed = key.seal(BACKUP_MAGIC, b"secret").unwrap();
        assert_eq!(open("pw-12346", BACKUP_MAGIC, &sealed).unwrap_err(), CryptoError::WrongPassword);
        let mut body = sealed.clone();
        *body.last_mut().unwrap() ^= 1;
        assert_eq!(open("pw-12345", BACKUP_MAGIC, &body).unwrap_err(), CryptoError::WrongPassword);
        let mut header = sealed.clone();
        header[20] ^= 1; // salt byte
        assert!(open("pw-12345", BACKUP_MAGIC, &header).is_err());
        assert_eq!(open("pw-12345", VAULT_MAGIC, &sealed).unwrap_err(), CryptoError::NotOurFile);
        assert_eq!(open("x", VAULT_MAGIC, b"short").unwrap_err(), CryptoError::NotOurFile);
    }

    #[test]
    fn hostile_params_rejected() {
        let key = SecretKey::generate("pw-12345", KdfParams::TEST).unwrap();
        let mut sealed = key.seal(VAULT_MAGIC, b"x").unwrap();
        sealed[8..12].copy_from_slice(&u32::MAX.to_le_bytes()); // 4 TiB of memory
        assert_eq!(open("pw-12345", VAULT_MAGIC, &sealed).unwrap_err(), CryptoError::Corrupt);
    }

    #[test]
    fn matches_checks_password() {
        let key = SecretKey::generate("pw-12345", KdfParams::TEST).unwrap();
        assert!(key.matches("pw-12345"));
        assert!(!key.matches("pw-1234"));
    }

    #[test]
    fn strength_scores() {
        assert_eq!(strength("short"), 0);
        assert_eq!(strength("abcdefgh"), 1);
        assert_eq!(strength("abcdefghijkl"), 2);
        assert_eq!(strength("Abcdef12"), 2);
        assert_eq!(strength("Abcdef12!xyz"), 4);
        assert_eq!(strength("correct horse battery"), 3);
    }

    #[test]
    fn default_params_are_sane() {
        assert!(KdfParams::DEFAULT.is_sane());
    }
}
