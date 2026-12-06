//! Official Minecraft Java Edition Online-Mode Cryptography:
//! - Globally shared 1024-bit RSA keypair (generated once per hypervisor -> 0 B per tenant!)
//! - PKCS#1 v1.5 decryption/encryption for `EncryptionRequest`/`EncryptionResponse`
//! - Exact Mojang signed two's-complement SHA-1 server hash
//! - AES-128-CFB8 stream cipher (encryptor & decryptor)

use aes::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use aes::Aes128;
use rsa::pkcs8::{DecodePublicKey, EncodePublicKey};
use rsa::{Pkcs1v15Encrypt, RsaPrivateKey, RsaPublicKey};
use sha1::{Digest, Sha1};

pub type Aes128Cfb8Enc = cfb8::Encryptor<Aes128>;
pub type Aes128Cfb8Dec = cfb8::Decryptor<Aes128>;

/// Shared 1024-bit RSA keypair for the entire hypervisor (reused across all virtual servers).
pub struct ServerKeypair {
    pub private_key: RsaPrivateKey,
    pub public_key_der: Vec<u8>,
}

impl ServerKeypair {
    pub fn generate() -> Result<Self, String> {
        let mut rng = rand::thread_rng();
        let private_key =
            RsaPrivateKey::new(&mut rng, 1024).map_err(|e| format!("rsa keygen: {e}"))?;
        let public_key = RsaPublicKey::from(&private_key);
        let public_key_der = public_key
            .to_public_key_der()
            .map_err(|e| format!("spki der: {e}"))?
            .into_vec();
        Ok(Self {
            private_key,
            public_key_der,
        })
    }

    pub fn decrypt_pkcs1v15(&self, ciphertext: &[u8]) -> Result<Vec<u8>, String> {
        self.private_key
            .decrypt(Pkcs1v15Encrypt, ciphertext)
            .map_err(|e| format!("rsa decrypt: {e}"))
    }
}

/// Encrypt plaintext with a DER-encoded RSA public key (used by online-mode test clients).
pub fn encrypt_with_spki_der(public_key_der: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let pub_key =
        RsaPublicKey::from_public_key_der(public_key_der).map_err(|e| format!("spki parse: {e}"))?;
    let mut rng = rand::thread_rng();
    pub_key
        .encrypt(&mut rng, Pkcs1v15Encrypt, plaintext)
        .map_err(|e| format!("rsa encrypt: {e}"))
}

/// Format a 20-byte SHA-1 digest as Minecraft's signed two's-complement big-endian hex string.
pub fn minecraft_sha1_hexdigest(digest: [u8; 20]) -> String {
    let negative = (digest[0] & 0x80) != 0;
    let mut mag = digest;
    if negative {
        // Two's complement negate 160-bit big-endian integer: invert bits + add 1
        let mut carry = 1u16;
        for b in mag.iter_mut().rev() {
            let sum = (!*b) as u16 + carry;
            *b = (sum & 0xFF) as u8;
            carry = sum >> 8;
        }
    }
    let mut hex = String::with_capacity(41);
    if negative {
        hex.push('-');
    }
    let mut started = false;
    for b in mag {
        let hi = b >> 4;
        let lo = b & 0x0F;
        if started || hi != 0 {
            started = true;
            hex.push(hex_nibble(hi));
        }
        if started || lo != 0 {
            started = true;
            hex.push(hex_nibble(lo));
        }
    }
    if !started {
        hex.push('0');
    }
    hex
}

#[inline]
fn hex_nibble(n: u8) -> char {
    match n {
        0..=9 => (b'0' + n) as char,
        10..=15 => (b'a' + (n - 10)) as char,
        _ => '0',
    }
}

/// Official Mojang session server hash: `SHA1(server_id || shared_secret || public_key_der)`.
pub fn mojang_server_hash(server_id: &str, shared_secret: &[u8], public_key_der: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(server_id.as_bytes());
    hasher.update(shared_secret);
    hasher.update(public_key_der);
    let digest: [u8; 20] = hasher.finalize().into();
    minecraft_sha1_hexdigest(digest)
}

/// Paired AES-128-CFB8 stream cipher (key == iv == 16-byte shared secret).
pub struct Aes128Cfb8Pair {
    enc: Aes128Cfb8Enc,
    dec: Aes128Cfb8Dec,
}

impl Aes128Cfb8Pair {
    pub fn new(shared_secret: &[u8; 16]) -> Result<Self, String> {
        let enc = Aes128Cfb8Enc::new_from_slices(shared_secret, shared_secret)
            .map_err(|e| format!("aes enc init: {e}"))?;
        let dec = Aes128Cfb8Dec::new_from_slices(shared_secret, shared_secret)
            .map_err(|e| format!("aes dec init: {e}"))?;
        Ok(Self { enc, dec })
    }

    pub fn encrypt_in_place(&mut self, buf: &mut [u8]) {
        for chunk in buf.chunks_mut(1) {
            self.enc.encrypt_block_mut(chunk.into());
        }
    }

    pub fn decrypt_in_place(&mut self, buf: &mut [u8]) {
        for chunk in buf.chunks_mut(1) {
            self.dec.decrypt_block_mut(chunk.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mojang_wiki_sha1_test_vectors() {
        let h = |s: &str| {
            let mut sh = Sha1::new();
            sh.update(s.as_bytes());
            minecraft_sha1_hexdigest(sh.finalize().into())
        };
        assert_eq!(h("Notch"), "4ed1f46bbe04bc756bcb17c0c7ce3e4632f06a48");
        assert_eq!(h("jeb_"), "-7c9d5b0044c130109a5d7b5fb5c317c02b4e28c1");
        assert_eq!(h("simon"), "88e16a1019277b15d58faf0541e11910eb756f6");
    }

    #[test]
    fn rsa_and_aes128_cfb8_roundtrip() {
        let kp = ServerKeypair::generate().unwrap();
        let secret = [0x42u8; 16];
        let ct = encrypt_with_spki_der(&kp.public_key_der, &secret).unwrap();
        let pt = kp.decrypt_pkcs1v15(&ct).unwrap();
        assert_eq!(pt.as_slice(), &secret);

        let mut c1 = Aes128Cfb8Pair::new(&secret).unwrap();
        let mut c2 = Aes128Cfb8Pair::new(&secret).unwrap();
        let mut msg = b"Hello encrypted Minecraft 1.21.8!".to_vec();
        c1.encrypt_in_place(&mut msg);
        assert_ne!(&msg, b"Hello encrypted Minecraft 1.21.8!");
        c2.decrypt_in_place(&mut msg);
        assert_eq!(&msg, b"Hello encrypted Minecraft 1.21.8!");
    }
}
