//! Encryption of what is written to files, with ChaCha20-Poly1305, which also
//! notices every change.
//!
//! With a password, Argon2id makes the key. Without one the key is the one
//! below, the same in every copy of the program. That keeps passwords from
//! being read at a glance, but not from someone who has the file and looks for
//! the key. It is what lets the files work on another computer as they are.

use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ring::{
    aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    rand::{SecureRandom as _, SystemRandom},
};
use serde::{Deserialize, Serialize};
use std::fmt;

use crate::ssh::client::Secret;

const SALT_LENGTH: usize = 16;
const KEY_LENGTH: usize = 32;
/// Makes guessing slow. Part of the format: with other values, files made
/// before cannot be opened. They are not in the file, which could then ask
/// for all the memory there is.
const MEMORY_KIB: u32 = 64 * 1024;
const PASSES: u32 = 3;
const LANES: u32 = 1;
/// Never to be changed: saved passwords could not be read any more.
const BUILT_IN_KEY: [u8; KEY_LENGTH] = [
    0xbf, 0x87, 0xa7, 0xca, 0x75, 0xda, 0xa8, 0xb1,
    0x48, 0x69, 0x90, 0xd7, 0xcf, 0x1d, 0x60, 0x28,
    0xb9, 0xee, 0x42, 0x60, 0xc3, 0x44, 0x89, 0x2d,
    0x7c, 0xff, 0x1f, 0x61, 0x47, 0x25, 0x81, 0xbb,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SealError {
    /// The system has no memory or no random numbers left.
    Failed,
    Malformed,
    /// Another password, another purpose, or a damaged file.
    Mismatch,
}

impl fmt::Display for SealError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Failed => "加密失败",
            Self::Malformed => "格式不正确",
            Self::Mismatch => "内容已损坏",
        })
    }
}

/// All in Base64.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sealed {
    /// Only with a password.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    salt: String,
    nonce: String,
    data: String,
}

fn failed(_: impl Sized) -> SealError {
    SealError::Failed
}

fn cipher(key: &[u8; KEY_LENGTH]) -> Result<LessSafeKey, SealError> {
    Ok(LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, key).map_err(failed)?))
}

/// Takes a moment, by design.
fn cipher_from(password: &Secret, salt: &[u8]) -> Result<LessSafeKey, SealError> {
    let params = Params::new(MEMORY_KIB, PASSES, LANES, Some(KEY_LENGTH)).map_err(failed)?;
    let mut key = [0; KEY_LENGTH];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.expose().as_bytes(), salt, &mut key)
        .map_err(failed)?;
    cipher(&key)
}

fn random<const LENGTH: usize>() -> Result<[u8; LENGTH], SealError> {
    let mut bytes = [0; LENGTH];
    SystemRandom::new().fill(&mut bytes).map_err(failed)?;
    Ok(bytes)
}

fn decode(text: &str) -> Result<Vec<u8>, SealError> {
    STANDARD.decode(text).map_err(|_| SealError::Malformed)
}

/// `purpose` ties the content to one use: it opens only with the same.
impl Sealed {
    pub fn built_in(content: &[u8], purpose: &str) -> Result<Self, SealError> {
        Self::new(content, purpose, &cipher(&BUILT_IN_KEY)?, &[])
    }

    pub fn open_built_in(&self, purpose: &str) -> Result<Vec<u8>, SealError> {
        self.open(purpose, &cipher(&BUILT_IN_KEY)?)
    }

    pub fn with_password(content: &[u8], purpose: &str, password: &Secret) -> Result<Self, SealError> {
        // New every time, and so is the key.
        let salt: [u8; SALT_LENGTH] = random()?;
        Self::new(content, purpose, &cipher_from(password, &salt)?, &salt)
    }

    pub fn open_with_password(&self, purpose: &str, password: &Secret) -> Result<Vec<u8>, SealError> {
        let salt = decode(&self.salt)?;
        if salt.len() != SALT_LENGTH {
            return Err(SealError::Malformed);
        }
        self.open(purpose, &cipher_from(password, &salt)?)
    }

    fn new(content: &[u8], purpose: &str, cipher: &LessSafeKey, salt: &[u8]) -> Result<Self, SealError> {
        let nonce: [u8; NONCE_LEN] = random()?;
        let mut data = content.to_vec();
        cipher
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(purpose.as_bytes()),
                &mut data,
            )
            .map_err(failed)?;
        Ok(Self { salt: STANDARD.encode(salt), nonce: STANDARD.encode(nonce), data: STANDARD.encode(data) })
    }

    fn open(&self, purpose: &str, cipher: &LessSafeKey) -> Result<Vec<u8>, SealError> {
        let mut data = decode(&self.data)?;
        let nonce = Nonce::try_assume_unique_for_key(&decode(&self.nonce)?)
            .map_err(|_| SealError::Malformed)?;
        let content = cipher
            .open_in_place(nonce, Aad::from(purpose.as_bytes()), &mut data)
            .map_err(|_| SealError::Mismatch)?;
        Ok(content.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PURPOSE: &str = "shelldeck-backup-1";

    fn password() -> Secret {
        Secret::new("correct horse")
    }

    #[test]
    fn a_changed_file_is_noticed() {
        let sealed = Sealed::with_password(b"content", PURPOSE, &password()).unwrap();
        let open = |sealed: Sealed| sealed.open_with_password(PURPOSE, &password());
        assert_eq!(open(sealed.clone()).unwrap(), b"content");
        let mut data = STANDARD.decode(&sealed.data).unwrap();
        data[0] ^= 1;
        let changed = Sealed { data: STANDARD.encode(data), ..sealed.clone() };
        assert_eq!(open(changed), Err(SealError::Mismatch));
        let short = Sealed { nonce: STANDARD.encode([0; 4]), ..sealed.clone() };
        assert_eq!(open(short), Err(SealError::Malformed));
        assert_eq!(open(Sealed { salt: "?".into(), ..sealed }), Err(SealError::Malformed));
    }

    #[test]
    fn content_opens_only_for_its_purpose() {
        let sealed = Sealed::built_in(b"content", "a").unwrap();
        assert_eq!(sealed.open_built_in("a").unwrap(), b"content");
        assert_eq!(sealed.open_built_in("b"), Err(SealError::Mismatch));
        assert!(sealed.open_with_password("a", &password()).is_err());
    }

    #[test]
    fn the_same_content_never_looks_the_same() {
        let seal = || Sealed::built_in(b"content", "a").unwrap();
        assert_ne!(seal().data, seal().data);
        let seal = || Sealed::with_password(b"content", "a", &password()).unwrap();
        let (first, second) = (seal(), seal());
        assert!(first.salt != second.salt && first.data != second.data);
    }

    /// Made by the first version with these formats. They must open forever.
    #[test]
    fn files_made_before_can_still_be_opened() {
        let sealed = Sealed {
            salt: "8nkCUpY2dEk1UbdFDK6FPA==".into(),
            nonce: "znp0apNPl93mDJ0T".into(),
            data: "hE4YNisoD4jlk1Q4DLurEL8j0RIEWQI=".into(),
        };
        assert_eq!(sealed.open_with_password(PURPOSE, &password()).unwrap(), b"content");
        let sealed = Sealed { salt: String::new(), nonce: "eSIR9r9dY0gCi8mc".into(), data: "iS/Uj6bplXmO3DoJPnL7zFhLHTqxkkw=".into() };
        assert_eq!(sealed.open_built_in("login").unwrap(), b"content");
    }
}
