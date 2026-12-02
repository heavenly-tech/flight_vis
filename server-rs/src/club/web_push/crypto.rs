//! RFC 8291 `aes128gcm` encryption for Web Push (HKDF steps per Section 3.4).

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes128Gcm, Nonce};
use hmac::{Hmac, Mac};
use p256::ecdh::diffie_hellman;
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::Sha256;

use super::b64url_decode;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CryptoError {
    Decode,
    Keys,
    Encrypt,
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(key).expect("hmac key length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

fn derive_content_keys(
    salt: &[u8; 16],
    ecdh_secret: &[u8],
    auth_secret: &[u8],
    ua_public: &[u8],
    as_public: &[u8],
) -> ([u8; 16], [u8; 12]) {
    let mut key_info = Vec::with_capacity(13 + ua_public.len() + as_public.len());
    key_info.extend_from_slice(b"WebPush: info");
    key_info.push(0);
    key_info.extend_from_slice(ua_public);
    key_info.extend_from_slice(as_public);

    let prk_key = hmac_sha256(auth_secret, ecdh_secret);

    let mut ikm_input = key_info.clone();
    ikm_input.push(0x01);
    let ikm = hmac_sha256(&prk_key, &ikm_input);

    let prk = hmac_sha256(salt, &ikm);

    let mut cek_info = b"Content-Encoding: aes128gcm".to_vec();
    cek_info.push(0);
    cek_info.push(0x01);
    let cek_full = hmac_sha256(&prk, &cek_info);
    let mut cek = [0u8; 16];
    cek.copy_from_slice(&cek_full[..16]);

    let mut nonce_info = b"Content-Encoding: nonce".to_vec();
    nonce_info.push(0);
    nonce_info.push(0x01);
    let nonce_full = hmac_sha256(&prk, &nonce_info);
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(&nonce_full[..12]);

    (cek, nonce)
}

pub struct EncryptRecordOptions<'a> {
    pub plaintext: &'a [u8],
    pub ua_public_b64: &'a str,
    pub auth_secret_b64: &'a str,
    pub salt: Option<[u8; 16]>,
    pub ephemeral_private: Option<SecretKey>,
    pub record_size: u32,
}

/// Build the `aes128gcm` POST body: header (salt, rs, keyid) || ciphertext.
pub fn encrypt_aes128gcm(opts: EncryptRecordOptions<'_>) -> Result<Vec<u8>, CryptoError> {
    let ua_public = b64url_decode(opts.ua_public_b64).map_err(|_| CryptoError::Decode)?;
    if ua_public.len() != 65 || ua_public[0] != 0x04 {
        return Err(CryptoError::Keys);
    }
    let auth_secret = b64url_decode(opts.auth_secret_b64).map_err(|_| CryptoError::Decode)?;
    let ua_pk = PublicKey::from_sec1_bytes(&ua_public).map_err(|_| CryptoError::Keys)?;

    let salt = opts.salt.unwrap_or_else(|| {
        let mut s = [0u8; 16];
        OsRng.fill_bytes(&mut s);
        s
    });

    let as_sk = opts
        .ephemeral_private
        .unwrap_or_else(|| SecretKey::random(&mut OsRng));
    let as_pk = as_sk.public_key();
    let as_public = as_pk.to_encoded_point(false);
    let as_public_bytes = as_public.as_bytes();

    let shared = diffie_hellman(as_sk.to_nonzero_scalar(), ua_pk.as_affine());
    let ecdh_secret = shared.raw_secret_bytes();

    let (cek, nonce_bytes) = derive_content_keys(
        &salt,
        ecdh_secret.as_ref(),
        &auth_secret,
        &ua_public,
        as_public_bytes,
    );

    let mut padded = opts.plaintext.to_vec();
    padded.push(0x02);

    let cipher = Aes128Gcm::new_from_slice(&cek).map_err(|_| CryptoError::Encrypt)?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, padded.as_ref())
        .map_err(|_| CryptoError::Encrypt)?;

    let rs = opts.record_size.max(
        (padded.len() + 16 + 1) as u32, // plaintext + tag margin
    );
    let mut body = Vec::with_capacity(16 + 4 + 1 + as_public_bytes.len() + ciphertext.len());
    body.extend_from_slice(&salt);
    body.extend_from_slice(&rs.to_be_bytes());
    body.push(u8::try_from(as_public_bytes.len()).map_err(|_| CryptoError::Keys)?);
    body.extend_from_slice(as_public_bytes);
    body.extend_from_slice(&ciphertext);
    Ok(body)
}

#[cfg(test)]
fn decode_secret_from_b64url(d: &str) -> Result<SecretKey, CryptoError> {
    let raw = b64url_decode(d).map_err(|_| CryptoError::Decode)?;
    let sk = SecretKey::from_slice(&raw).map_err(|_| CryptoError::Keys)?;
    Ok(sk)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc8291_appendix_a_ciphertext() {
        const UA_PUBLIC: &str = "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
        const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";
        const AS_PRIVATE: &str = "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw";
        const SALT_B64: &str = "DGv6ra1nlYgDCS1FRnbzlw";
        const PLAINTEXT: &[u8] = b"When I grow up, I want to be a watermelon";

        let salt_vec = b64url_decode(SALT_B64).expect("salt");
        let mut salt = [0u8; 16];
        salt.copy_from_slice(&salt_vec);

        let as_sk = decode_secret_from_b64url(AS_PRIVATE).expect("as private");

        let body = encrypt_aes128gcm(EncryptRecordOptions {
            plaintext: PLAINTEXT,
            ua_public_b64: UA_PUBLIC,
            auth_secret_b64: AUTH,
            salt: Some(salt),
            ephemeral_private: Some(as_sk),
            record_size: 4096,
        })
        .expect("encrypt");

        let expected_ct = b64url_decode(
            "8pfeW0KbunFT06SuDKoJH9Ql87S1QUrdirN6GcG7sFz1y1sqLgVi1VhjVkHsUoEsbI_0LpXMuGvnzQ",
        )
        .expect("ct");

        assert_eq!(body.len(), 144);
        assert_eq!(&body[..16], &salt);
        assert_eq!(&body[16..20], &4096u32.to_be_bytes());
        assert_eq!(body[20], 65);
        assert_eq!(&body[86..], expected_ct.as_slice());
    }
}
