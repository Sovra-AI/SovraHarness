//! Lane encryption for groups: the [`GroupCipher`] port, with this computer's device
//! key.
//!
//! - **Sealing to a computer** (lane-key grants): the device's Ed25519 key, mapped to
//!   X25519 (the standard birational map; the secret is the clamped first half of
//!   SHA-512 of the seed, as in RFC 8032). An ephemeral X25519 key agrees a secret
//!   with the recipient, SHA-256 derives the AES-256-GCM key, and the output is
//!   `ephemeral public key ‖ nonce ‖ ciphertext`.
//! - **Content**: AES-256-GCM with a random 96-bit nonce, `nonce ‖ ciphertext`, bound
//!   to the associated data core chose (group, lane, key, author).
//!
//! Both primitives are the versions iroh already builds. Nothing here decides who gets
//! a key; that rule lives in `sovra_core::group::lane_keys`.

use aes_gcm::aead::{Aead as _, KeyInit as _, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use curve25519_dalek::edwards::CompressedEdwardsY;
use curve25519_dalek::montgomery::MontgomeryPoint;
use sha2::{Digest as _, Sha256, Sha512};
use sovra_core::group::{DeviceId, GroupCipher};

const NONCE_BYTES: usize = 12;
const CPACE_DOMAIN: &[u8] = b"sovra-cpace-v1";
const CPACE_SECRET_DOMAIN: &[u8] = b"sovra-cpace-secret-v1";

/// Maps `(code_digits, context)` onto a prime-order Curve25519 Montgomery point
/// for `CPace` pairing so neither side exposes an offline code-guessing oracle.
pub fn hash_to_montgomery(code_digits: &str, context: &[u8]) -> MontgomeryPoint {
    let code_len = u64::try_from(code_digits.len()).unwrap_or(u64::MAX);
    let ctx_len = u64::try_from(context.len()).unwrap_or(u64::MAX);
    for counter in 0u32.. {
        let mut hasher = Sha512::new();
        hasher.update(CPACE_DOMAIN);
        hasher.update(code_len.to_le_bytes());
        hasher.update(code_digits.as_bytes());
        hasher.update(ctx_len.to_le_bytes());
        hasher.update(context);
        hasher.update(counter.to_le_bytes());
        let digest = hasher.finalize();
        let mut candidate = [0u8; 32];
        candidate.copy_from_slice(&digest[..32]);
        if let Some(point) = CompressedEdwardsY(candidate).decompress() {
            let prime = point.mul_by_cofactor();
            let montgomery = prime.to_montgomery();
            if montgomery.as_bytes() != &[0u8; 32] {
                return montgomery;
            }
        }
    }
    unreachable!("try-and-increment succeeds with overwhelming probability")
}

/// Ephemeral Curve25519-CPace exchange state for password-authenticated pairing.
///
/// The ephemeral scalar stays inside this struct, is never printed in `Debug`,
/// and is cleared when dropped.
pub struct CpaceExchange {
    secret: [u8; 32],
    public_share: [u8; 32],
    context: Vec<u8>,
}

impl std::fmt::Debug for CpaceExchange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CpaceExchange")
            .field("public_share", &self.public_share)
            .finish_non_exhaustive()
    }
}

impl Drop for CpaceExchange {
    fn drop(&mut self) {
        self.secret.fill(0);
        std::hint::black_box(&self.secret);
    }
}

impl CpaceExchange {
    /// Starts a fresh ephemeral `CPace` exchange for `code_digits` bound to `context`.
    /// Returns `(public_share, secret_state)`.
    pub fn start(code_digits: &str, context: &[u8]) -> Option<([u8; 32], Self)> {
        let secret = random::<32>()?;
        let state = Self::from_secret(code_digits, context, secret);
        Some((state.public_share, state))
    }

    fn from_secret(code_digits: &str, context: &[u8], secret: [u8; 32]) -> Self {
        let generator = hash_to_montgomery(code_digits, context);
        let public_share = generator.mul_clamped(secret).to_bytes();
        Self {
            secret,
            public_share,
            context: context.to_vec(),
        }
    }

    /// Returns this side's 32-byte ephemeral public share.
    pub const fn public_share(&self) -> [u8; 32] {
        self.public_share
    }

    /// Finishes the `CPace` exchange using the peer's 32-byte ephemeral share.
    /// Returns `None` for all-zero outputs (low-order / invalid twist points)
    /// or reflected shares (`peer_share == self.public_share`).
    pub fn finish(self, peer_share: &[u8; 32]) -> Option<[u8; 32]> {
        if peer_share == &[0u8; 32] || peer_share == &self.public_share {
            return None;
        }
        let shared = MontgomeryPoint(*peer_share).mul_clamped(self.secret);
        if shared.as_bytes() == &[0u8; 32] {
            return None;
        }
        let (low, high) = if self.public_share <= *peer_share {
            (&self.public_share, peer_share)
        } else {
            (peer_share, &self.public_share)
        };
        let mut hasher = Sha256::new();
        hasher.update(CPACE_SECRET_DOMAIN);
        hasher.update(shared.as_bytes());
        hasher.update(low);
        hasher.update(high);
        let ctx_len = u64::try_from(self.context.len()).unwrap_or(u64::MAX);
        hasher.update(ctx_len.to_le_bytes());
        hasher.update(&self.context);
        Some(hasher.finalize().into())
    }
}

/// This computer's half of lane encryption.
pub(crate) struct MeshCipher {
    /// The X25519 secret scalar bytes (clamped on every use).
    secret: [u8; 32],
    public: MontgomeryPoint,
}

impl std::fmt::Debug for MeshCipher {
    // Never print the secret.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MeshCipher").finish_non_exhaustive()
    }
}

impl MeshCipher {
    pub(crate) fn new(device_seed: &[u8; 32]) -> Self {
        let digest = Sha512::digest(device_seed);
        let mut secret = [0u8; 32];
        secret.copy_from_slice(&digest[..32]);
        Self {
            secret,
            public: MontgomeryPoint::mul_base_clamped(secret),
        }
    }

    /// The static X25519 secret this computer shares with `peer`, or `None` for a
    /// key that is not a valid point or would give the all-zero secret. Symmetric:
    /// both computers compute the same bytes.
    pub(crate) fn agree(&self, peer: &DeviceId) -> Option<[u8; 32]> {
        let shared = device_point(peer)?.mul_clamped(self.secret);
        (shared.as_bytes() != &[0u8; 32]).then(|| shared.to_bytes())
    }
}

/// A computer's X25519 key, from its Ed25519 device key (its group address).
fn device_point(device: &DeviceId) -> Option<MontgomeryPoint> {
    CompressedEdwardsY(*device.as_bytes())
        .decompress()
        .map(|point| point.to_montgomery())
}

fn seal_key(
    shared: &MontgomeryPoint,
    ephemeral: &MontgomeryPoint,
    to: &MontgomeryPoint,
) -> Option<[u8; 32]> {
    // A low-order recipient key gives an all-zero secret; refuse it.
    if shared.as_bytes() == &[0u8; 32] {
        return None;
    }
    let mut hasher = Sha256::new();
    hasher.update(b"sovra-seal-v1");
    hasher.update(shared.as_bytes());
    hasher.update(ephemeral.as_bytes());
    hasher.update(to.as_bytes());
    Some(hasher.finalize().into())
}

fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).ok().map(|()| bytes)
}

fn aes_encrypt(key: &[u8; 32], aad: &[u8], plaintext: &[u8]) -> Option<Vec<u8>> {
    let cipher = Aes256Gcm::new_from_slice(key).ok()?;
    let nonce = random::<NONCE_BYTES>()?;
    let mut out = nonce.to_vec();
    out.extend(
        cipher
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .ok()?,
    );
    Some(out)
}

fn aes_decrypt(key: &[u8; 32], aad: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < NONCE_BYTES {
        return None;
    }
    let (nonce, ciphertext) = data.split_at(NONCE_BYTES);
    Aes256Gcm::new_from_slice(key)
        .ok()?
        .decrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .ok()
}

impl GroupCipher for MeshCipher {
    fn seal_for(&self, device: &DeviceId, plaintext: &[u8]) -> Option<Vec<u8>> {
        let to = device_point(device)?;
        let ephemeral_secret = random::<32>()?;
        let ephemeral = MontgomeryPoint::mul_base_clamped(ephemeral_secret);
        let key = seal_key(&to.mul_clamped(ephemeral_secret), &ephemeral, &to)?;
        let mut out = ephemeral.to_bytes().to_vec();
        out.extend(aes_encrypt(&key, b"sovra-seal-v1", plaintext)?);
        Some(out)
    }

    fn open_sealed(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        if sealed.len() < 32 {
            return None;
        }
        let (ephemeral, rest) = sealed.split_at(32);
        let ephemeral = MontgomeryPoint(ephemeral.try_into().ok()?);
        let key = seal_key(
            &ephemeral.mul_clamped(self.secret),
            &ephemeral,
            &self.public,
        )?;
        aes_decrypt(&key, b"sovra-seal-v1", rest)
    }

    fn encrypt(&self, key: &[u8; 32], aad: &[u8], plaintext: &[u8]) -> Option<Vec<u8>> {
        aes_encrypt(key, aad, plaintext)
    }

    fn decrypt(&self, key: &[u8; 32], aad: &[u8], ciphertext: &[u8]) -> Option<Vec<u8>> {
        aes_decrypt(key, aad, ciphertext)
    }

    fn random_key(&self) -> Option<[u8; 32]> {
        random::<32>()
    }

    fn cpace_public_share(
        &self,
        code_digits: &str,
        context: &[u8],
        secret: &[u8; 32],
    ) -> Option<[u8; 32]> {
        Some(CpaceExchange::from_secret(code_digits, context, *secret).public_share())
    }

    fn cpace_finish(
        &self,
        code_digits: &str,
        context: &[u8],
        secret: &[u8; 32],
        peer_share: &[u8; 32],
    ) -> Option<[u8; 32]> {
        CpaceExchange::from_secret(code_digits, context, *secret).finish(peer_share)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mesh;

    #[test]
    fn only_the_computer_a_key_was_sealed_for_can_open_it() {
        let (mum_seed, dad_seed) = ([41; 32], [42; 32]);
        let mum = MeshCipher::new(&mum_seed);
        let dad = MeshCipher::new(&dad_seed);
        let dads_address = Mesh::device_for(&dad_seed);

        let sealed = mum.seal_for(&dads_address, b"lane key").expect("seals");
        assert_eq!(
            dad.open_sealed(&sealed).as_deref(),
            Some(b"lane key".as_slice())
        );
        assert_eq!(mum.open_sealed(&sealed), None, "not even its sender");
        let mut tampered = sealed.clone();
        *tampered.last_mut().expect("not empty") ^= 1;
        assert_eq!(dad.open_sealed(&tampered), None);
        assert_ne!(
            mum.seal_for(&dads_address, b"lane key"),
            Some(sealed),
            "every seal uses a fresh ephemeral key"
        );
    }

    #[test]
    fn content_opens_only_with_its_key_and_its_place() {
        let cipher = MeshCipher::new(&[7; 32]);
        let key = cipher.random_key().expect("random");
        let other = cipher.random_key().expect("random");
        let sealed = cipher
            .encrypt(&key, b"group/lane", b"boiler on 12 March")
            .expect("encrypts");
        assert!(
            !sealed.windows(5).any(|w| w == b"March"),
            "no plaintext on disk"
        );
        assert_eq!(
            cipher.decrypt(&key, b"group/lane", &sealed).as_deref(),
            Some(b"boiler on 12 March".as_slice())
        );
        assert_eq!(cipher.decrypt(&other, b"group/lane", &sealed), None);
        assert_eq!(cipher.decrypt(&key, b"other/lane", &sealed), None);
        assert_eq!(cipher.decrypt(&key, b"group/lane", &sealed[..5]), None);
    }

    #[test]
    fn cpace_agrees_only_with_matching_code_and_context_and_rejects_low_order_points() {
        let context = b"sovra-pair-context-v1";
        let (alice_pub, alice) = CpaceExchange::start("482913", context).expect("alice starts");
        let (bob_pub, bob) = CpaceExchange::start("482913", context).expect("bob starts");
        assert_ne!(alice_pub, bob_pub);

        let alice_secret = alice.finish(&bob_pub).expect("alice finishes");
        let bob_secret = bob.finish(&alice_pub).expect("bob finishes");
        assert_eq!(alice_secret, bob_secret);

        // Wrong code produces mismatched secrets without leaking which code matched.
        let (a_pub, a_state) = CpaceExchange::start("482913", context).expect("a starts");
        let (b_pub, b_state) = CpaceExchange::start("482914", context).expect("b starts");
        assert_ne!(a_state.finish(&b_pub), b_state.finish(&a_pub));

        // Different context binds the generator and transcript.
        let (c_pub, c_state) = CpaceExchange::start("482913", b"ctx-a").expect("c starts");
        let (d_pub, d_state) = CpaceExchange::start("482913", b"ctx-b").expect("d starts");
        assert_ne!(c_state.finish(&d_pub), d_state.finish(&c_pub));

        // Known low-order Curve25519 Montgomery u-coordinates must all be rejected.
        let low_order: [[u8; 32]; 5] = [
            [0; 32],
            {
                let mut p = [0u8; 32];
                p[0] = 1;
                p
            },
            [
                0xe0, 0xeb, 0x7a, 0x7c, 0x3b, 0x41, 0xb8, 0xae, 0x16, 0x56, 0xe3, 0xfa, 0xf1, 0x9f,
                0xc4, 0x6a, 0xda, 0x09, 0x8d, 0xeb, 0x9c, 0x32, 0xb1, 0xfd, 0x86, 0x62, 0x05, 0x16,
                0x5f, 0x49, 0xb8, 0x00,
            ],
            [
                0x5f, 0x9c, 0x95, 0xbc, 0xa3, 0x50, 0x8c, 0x24, 0xb1, 0xd0, 0xb1, 0x55, 0x9c, 0x83,
                0xef, 0x5b, 0x04, 0x44, 0x5c, 0xc4, 0x58, 0x1c, 0x8e, 0x86, 0xd8, 0x22, 0x4e, 0xdd,
                0xd0, 0x9f, 0x11, 0x57,
            ],
            [
                0xec, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
                0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
                0xff, 0xff, 0xff, 0x7f,
            ],
        ];
        for point in low_order {
            let (_, state) = CpaceExchange::start("482913", context).expect("starts");
            assert_eq!(state.finish(&point), None);
        }

        // Reflected share must be rejected.
        let (self_pub, self_state) = CpaceExchange::start("482913", context).expect("starts");
        assert_eq!(self_state.finish(&self_pub), None);

        // Deterministic generator is never the identity point.
        assert_ne!(hash_to_montgomery("000000", context).as_bytes(), &[0u8; 32]);
    }
}
