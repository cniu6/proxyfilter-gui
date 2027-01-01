//! The primitives IKEv1 and ESP ask for: HMAC as the PRF, MODP Diffie-Hellman
//! and CBC ciphers.

use aes::{Aes128, Aes256};
use anyhow::{anyhow, ensure, Result};
use cbc::cipher::block_padding::NoPadding;
use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use des::TdesEde3;
use num_bigint::BigUint;
use ring::rand::{SecureRandom, SystemRandom};
use ring::{digest, hmac};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hash {
    Sha1,
    Sha256,
}

impl Hash {
    pub(super) fn len(self) -> usize {
        match self {
            Self::Sha1 => 20,
            Self::Sha256 => 32,
        }
    }

    pub(super) fn digest(self, parts: &[&[u8]]) -> Vec<u8> {
        let mut context = digest::Context::new(match self {
            Self::Sha1 => &digest::SHA1_FOR_LEGACY_USE_ONLY,
            Self::Sha256 => &digest::SHA256,
        });
        parts.iter().for_each(|part| context.update(part));
        context.finish().as_ref().to_vec()
    }

    pub(super) fn hmac(self, key: &[u8], parts: &[&[u8]]) -> Vec<u8> {
        let algorithm = match self {
            Self::Sha1 => hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
            Self::Sha256 => hmac::HMAC_SHA256,
        };
        let mut context = hmac::Context::with_key(&hmac::Key::new(algorithm, key));
        parts.iter().for_each(|part| context.update(part));
        context.sign().as_ref().to_vec()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cipher {
    Aes128,
    Aes256,
    TripleDes,
}

impl Cipher {
    pub(super) fn key_len(self) -> usize {
        match self {
            Self::Aes128 => 16,
            Self::Aes256 => 32,
            Self::TripleDes => 24,
        }
    }

    pub(super) fn block_len(self) -> usize {
        match self {
            Self::Aes128 | Self::Aes256 => 16,
            Self::TripleDes => 8,
        }
    }

    /// Encrypt whole blocks in place.
    pub(super) fn encrypt(self, key: &[u8], iv: &[u8], data: &mut [u8]) -> Result<()> {
        ensure!(data.len().is_multiple_of(self.block_len()), "partial block");
        let len = data.len();
        let bad = |_| anyhow!("IPsec key length");
        match self {
            Self::Aes128 => cbc::Encryptor::<Aes128>::new_from_slices(key, iv)
                .map_err(bad)?
                .encrypt_padded::<NoPadding>(data, len)
                .map(drop),
            Self::Aes256 => cbc::Encryptor::<Aes256>::new_from_slices(key, iv)
                .map_err(bad)?
                .encrypt_padded::<NoPadding>(data, len)
                .map(drop),
            Self::TripleDes => cbc::Encryptor::<TdesEde3>::new_from_slices(key, iv)
                .map_err(bad)?
                .encrypt_padded::<NoPadding>(data, len)
                .map(drop),
        }
        .map_err(|_| anyhow!("IPsec encryption"))
    }

    /// Decrypt whole blocks in place.
    pub(super) fn decrypt(self, key: &[u8], iv: &[u8], data: &mut [u8]) -> Result<()> {
        ensure!(
            !data.is_empty() && data.len().is_multiple_of(self.block_len()),
            "partial block"
        );
        let bad = |_| anyhow!("IPsec key length");
        match self {
            Self::Aes128 => cbc::Decryptor::<Aes128>::new_from_slices(key, iv)
                .map_err(bad)?
                .decrypt_padded::<NoPadding>(data)
                .map(drop),
            Self::Aes256 => cbc::Decryptor::<Aes256>::new_from_slices(key, iv)
                .map_err(bad)?
                .decrypt_padded::<NoPadding>(data)
                .map(drop),
            Self::TripleDes => cbc::Decryptor::<TdesEde3>::new_from_slices(key, iv)
                .map_err(bad)?
                .decrypt_padded::<NoPadding>(data)
                .map(drop),
        }
        .map_err(|_| anyhow!("IPsec decryption"))
    }
}

pub(super) fn random(len: usize) -> Result<Vec<u8>> {
    let mut out = vec![0; len];
    SystemRandom::new()
        .fill(&mut out)
        .map_err(|_| anyhow!("no random numbers"))?;
    Ok(out)
}

/// RFC 2409 §6.2, group 2.
const MODP1024: &str = "\
    FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74\
    020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F1437\
    4FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7ED\
    EE386BFB5A899FA5AE9F24117C4B1FE649286651ECE65381FFFFFFFFFFFFFFFF";

/// RFC 3526 §3, group 14.
const MODP2048: &str = "\
    FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74\
    020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F1437\
    4FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7ED\
    EE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF05\
    98DA48361C55D39A69163FA8FD24CF5F83655D23DCA3AD961C62F356208552BB\
    9ED529077096966D670C354E4ABC9804F1746C08CA18217C32905E462E36CE3B\
    E39E772C180E86039B2783A2EC07A28FB5C55DF06F4C52C9DE2BCBF695581718\
    3995497CEA956AE515D2261898FA051015728E5A8AACAA68FFFFFFFFFFFFFFFF";

/// One side of a Diffie-Hellman exchange.
pub(super) struct DhSecret {
    prime: BigUint,
    secret: BigUint,
    size: usize,
}

impl DhSecret {
    pub(super) fn new(group: u16) -> Result<Self> {
        let hex = match group {
            2 => MODP1024,
            14 => MODP2048,
            _ => return Err(anyhow!("IPsec group {group} is not supported")),
        };
        let prime = BigUint::parse_bytes(hex.as_bytes(), 16).ok_or_else(|| anyhow!("prime"))?;
        Ok(Self {
            size: hex.len() / 2,
            // 256 bits is ample for either group.
            secret: BigUint::from_bytes_be(&random(32)?),
            prime,
        })
    }

    fn fixed(&self, value: &BigUint) -> Vec<u8> {
        let bytes = value.to_bytes_be();
        let mut out = vec![0; self.size - bytes.len()];
        out.extend_from_slice(&bytes);
        out
    }

    pub(super) fn public(&self) -> Vec<u8> {
        self.fixed(&BigUint::from(2u8).modpow(&self.secret, &self.prime))
    }

    pub(super) fn shared(&self, peer: &[u8]) -> Result<Vec<u8>> {
        let peer = BigUint::from_bytes_be(peer);
        // 0, 1 and p-1 would make the secret a known value.
        ensure!(
            peer > BigUint::from(1u8) && peer < &self.prime - 1u8,
            "IPsec peer sent an unusable key"
        );
        Ok(self.fixed(&peer.modpow(&self.secret, &self.prime)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mistyped digit would leave a composite, so check what the RFCs promise:
    /// `p` and `(p - 1) / 2` are both prime.
    #[test]
    fn the_groups_are_safe_primes() {
        let passes = |n: &BigUint| {
            let one = BigUint::from(1u8);
            let less = n - &one;
            let twos = less.trailing_zeros().unwrap();
            let odd = &less >> twos;
            let mut x = BigUint::from(2u8).modpow(&odd, n);
            if x == one || x == less {
                return true;
            }
            (1..twos).any(|_| {
                x = (&x * &x) % n;
                x == less
            })
        };
        for group in [2, 14] {
            let prime = DhSecret::new(group).unwrap().prime;
            assert!(passes(&prime), "group {group}");
            assert!(passes(&(&prime >> 1u8)), "group {group} half");
        }
    }

    #[test]
    fn both_sides_reach_the_same_secret() {
        let a = DhSecret::new(2).unwrap();
        let b = DhSecret::new(2).unwrap();
        assert_eq!(a.public().len(), 128);
        assert_eq!(
            a.shared(&b.public()).unwrap(),
            b.shared(&a.public()).unwrap()
        );
        assert!(a.shared(&[1]).is_err());
    }
}
