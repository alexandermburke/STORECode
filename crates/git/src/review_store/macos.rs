//! Only the per-user key goes into Keychain. Each snapshot stores a fresh
//! 96-bit nonce followed by the AES-256-GCM ciphertext and authentication tag.
use anyhow::{anyhow, Context, Result};
use ring::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN},
    rand::{SecureRandom, SystemRandom},
};
use security_framework::os::macos::keychain::SecKeychain;
use security_framework_sys::base::{errSecDuplicateItem, errSecItemNotFound};

const SERVICE: &str = "STORE Code";
const ACCOUNT: &str = "reviews-v1";

fn review_key(chain: &SecKeychain, create: bool) -> Result<LessSafeKey> {
    let lookup = || chain.find_generic_password(SERVICE, ACCOUNT);
    let password = match lookup() {
        Ok((password, _)) => password,
        Err(e) if create && e.code() == errSecItemNotFound => {
            let mut key = [0; 32];
            SystemRandom::new()
                .fill(&mut key)
                .map_err(|_| anyhow!("Cannot generate review key"))?;
            // Concurrent first saves must agree on a key. Never update an existing item.
            match chain.add_generic_password(SERVICE, ACCOUNT, &key) {
                Ok(()) => (),
                Err(e) if e.code() == errSecDuplicateItem => (),
                Err(e) => return Err(e.into()),
            }
            lookup()?.0
        }
        Err(e) => return Err(e.into()),
    };
    let key =
        UnboundKey::new(&AES_256_GCM, &password).map_err(|_| anyhow!("Invalid review key"))?;
    Ok(LessSafeKey::new(key))
}

pub(crate) fn protect(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    #[cfg(not(test))]
    let chain = SecKeychain::default()?;
    #[cfg(test)]
    let chain = test_keychain();
    let key = review_key(&chain, encrypt).context("Cannot access review key in Keychain")?;
    let aad = Aad::from(b"STORECode/reviews-v1");
    if encrypt {
        let mut nonce = [0; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| anyhow!("Cannot generate nonce"))?;
        let mut out = Vec::with_capacity(NONCE_LEN + bytes.len() + AES_256_GCM.tag_len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(bytes);
        let tag = key
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(nonce),
                aad,
                &mut out[NONCE_LEN..],
            )
            .map_err(|_| anyhow!("Encryption failed"))?;
        out.extend_from_slice(tag.as_ref());
        Ok(out)
    } else {
        let (nonce, body) = bytes
            .split_at_checked(NONCE_LEN)
            .context("Truncated review")?;
        let mut clear = body.to_vec();
        let len = key
            .open_in_place(
                Nonce::assume_unique_for_key(nonce.try_into()?),
                aad,
                &mut clear,
            )
            .map_err(|_| anyhow!("Review authentication failed"))?
            .len();
        clear.truncate(len);
        Ok(clear)
    }
}

// Exercise the actual Keychain API without touching the user's review key.
#[cfg(test)]
fn test_keychain() -> SecKeychain {
    use security_framework::os::macos::keychain::CreateOptions;
    thread_local! {
        static CHAIN: (SecKeychain, tempfile::TempDir) = {
            let dir = tempfile::tempdir().unwrap();
            let chain = CreateOptions::new().password("test").prompt_user(false)
                .create(dir.path().join("reviews.keychain")).unwrap();
            (chain, dir)
        };
    }
    CHAIN.with(|(chain, _)| chain.clone())
}

#[test]
fn fresh_nonces_and_authenticated_snapshots() -> Result<()> {
    let mut first = protect(b"version", true)?;
    assert_ne!(first, protect(b"version", true)?);
    assert_eq!(protect(&first, false)?, b"version");
    first[NONCE_LEN] ^= 1;
    assert!(protect(&first, false).is_err());
    Ok(())
}
