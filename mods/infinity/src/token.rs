//! Identity tokens (`nplnid1.<payload>.<signature>`): the Identity Provider's signed word that a player signed in,
//! addressed to one place. A room's host checks the token each joiner brings with the Identity Provider's public keys,
//! so a name in the room is that player's gamertag and nobody else's.
//!
//! The place a token is for is the room's key as a host name under `.invalid` (a name that never resolves): a host
//! that saw a joiner's token cannot use it to get into another room.
//!
//! Adapted from Overbright's `ob-infinity` (GPL-3.0-or-later).

use crate::canonical;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use ed25519_dalek::{Signature, VerifyingKey};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex, MutexGuard};

const PREFIX: &str = "nplnid1";
/// How far the host's clock may be from the Identity Provider's.
const SKEW_SECS: u64 = 60;
const SUFFIX: &str = ".friendsofduty.invalid";

/// The place tokens for the room with this key are for.
pub fn audience(room_key: &[u8; 32]) -> String {
    let digest = Sha256::digest(room_key);
    let label: String = digest[..12].iter().map(|b| format!("{b:02x}")).collect();
    format!("https://{label}{SUFFIX}")
}

/// Why a joiner's token is not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad {
    /// Not a token of the Identity Provider's, or not valid.
    Invalid,
    /// It names a key the host does not have (yet).
    UnknownKey,
    /// For another room.
    OtherRoom,
    /// Out of date, or not yet good.
    Expired,
}

/// Who a good token says the player is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Player {
    /// The gamertag, as registered.
    pub name: String,
    /// The account, which stays when the gamertag changes.
    pub subject: String,
}

/// The Identity Provider's public keys, as last fetched.
#[derive(Clone, Debug, Default)]
struct Keys(Vec<(String, VerifyingKey)>);

/// The keys, shared by whoever fetches them and the host that checks with them.
#[derive(Clone, Debug)]
pub struct Keyring {
    issuer: String,
    keys: Arc<Mutex<Keys>>,
}

impl Keyring {
    /// For tokens of the Identity Provider at `identity`; no keys yet.
    pub fn new(identity: &str) -> Keyring {
        Keyring { issuer: canonical(identity), keys: Arc::default() }
    }

    fn lock(&self) -> MutexGuard<'_, Keys> {
        self.keys.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn is_empty(&self) -> bool {
        self.lock().0.is_empty()
    }

    /// Takes the answer of `GET /identity/v1/keys`. `Err`: no usable key in it (the old ones stay).
    pub fn fill(&self, answer: &Value) -> Result<(), String> {
        let keys: Vec<(String, VerifyingKey)> = answer["keys"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| {
                let bytes: [u8; 32] = B64.decode(k["publicKey"].as_str()?.trim()).ok()?.try_into().ok()?;
                Some((k["kid"].as_str()?.to_string(), VerifyingKey::from_bytes(&bytes).ok()?))
            })
            .take(16)
            .collect();
        if keys.is_empty() {
            return Err("the Identity Provider named no key".into());
        }
        *self.lock() = Keys(keys);
        Ok(())
    }

    /// Who `token` says the player is, when it is for `audience` and good at `now` (Unix seconds). Never waits on
    /// the network.
    pub fn check(&self, token: &str, audience: &str, now: u64) -> Result<Player, Bad> {
        if token.len() > crate::line::TOKEN {
            return Err(Bad::Invalid);
        }
        let mut parts = token.split('.');
        let (Some(PREFIX), Some(payload), Some(sig), None) = (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(Bad::Invalid);
        };
        let claims: Value =
            B64.decode(payload).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or(Bad::Invalid)?;
        let text = |k: &str| claims[k].as_str().unwrap_or_default();
        if claims["v"].as_u64() != Some(1) {
            return Err(Bad::Invalid);
        }
        let key = self.lock().0.iter().find(|(kid, _)| kid == text("kid")).map(|(_, k)| *k);
        let key = key.ok_or(Bad::UnknownKey)?;
        let sig: [u8; 64] = B64.decode(sig).ok().and_then(|s| s.try_into().ok()).ok_or(Bad::Invalid)?;
        key.verify_strict(format!("{PREFIX}.{payload}").as_bytes(), &Signature::from_bytes(&sig))
            .map_err(|_| Bad::Invalid)?;
        if canonical(text("iss")) != self.issuer {
            return Err(Bad::Invalid);
        }
        if text("aud") != audience {
            return Err(Bad::OtherRoom);
        }
        let (Some(iat), Some(exp)) = (claims["iat"].as_u64(), claims["exp"].as_u64()) else {
            return Err(Bad::Invalid);
        };
        if now > exp.saturating_add(SKEW_SECS) || iat > now.saturating_add(SKEW_SECS) {
            return Err(Bad::Expired);
        }
        let name = text("name");
        if !crate::account::name_ok(name) {
            return Err(Bad::Invalid);
        }
        let subject = match text("uid") {
            "" => name.to_ascii_lowercase(),
            uid => uid.to_string(),
        };
        Ok(Player { name: name.into(), subject })
    }
}

/// An Identity Provider's signer, for tests (here, and with the `issuer` feature in other crates').
#[cfg(any(test, feature = "issuer"))]
pub mod test_issuer {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    pub struct Issuer {
        pub iss: String,
        key: SigningKey,
    }

    impl Issuer {
        pub fn new(iss: &str, seed: u8) -> Issuer {
            Issuer { iss: iss.into(), key: SigningKey::from_bytes(&[seed; 32]) }
        }
        pub fn keys(&self) -> Value {
            serde_json::json!({"issuer": self.iss, "keys": [{"kid": "id1",
                "publicKey": B64.encode(self.key.verifying_key().as_bytes())}]})
        }
        pub fn sign(&self, name: &str, aud: &str, now: u64) -> String {
            let claims = serde_json::json!({"v": 1, "iss": self.iss, "kid": "id1", "sub": name.to_lowercase(),
                "uid": format!("u-{}", name.to_lowercase()), "name": name, "aud": aud, "iat": now, "exp": now + 600});
            let input = format!("{PREFIX}.{}", B64.encode(claims.to_string()));
            let sig = self.key.sign(input.as_bytes());
            format!("{input}.{}", B64.encode(sig.to_bytes()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{test_issuer::Issuer, *};
    use crate::{IDENTITY, IDENTITY_ALIAS};

    #[test]
    fn a_token_is_good_for_its_room_while_fresh() {
        let i = Issuer::new(IDENTITY, 1);
        let ring = Keyring::new(IDENTITY);
        let aud = audience(&[3; 32]);
        assert!(aud.starts_with("https://") && aud.ends_with(".friendsofduty.invalid") && aud.len() == 54, "{aud}");
        let t = i.sign("Ann", &aud, 1000);
        assert_eq!(ring.check(&t, &aud, 1000), Err(Bad::UnknownKey), "no keys yet");
        ring.fill(&i.keys()).unwrap();
        let ann = Player { name: "Ann".into(), subject: "u-ann".into() };
        assert_eq!(ring.check(&t, &aud, 1000), Ok(ann.clone()));
        assert_eq!(ring.check(&t, &aud, 1660), Ok(ann));
        assert_eq!(ring.check(&t, &aud, 1661), Err(Bad::Expired));
        assert_eq!(ring.check(&t, &aud, 939), Err(Bad::Expired));
        assert_eq!(ring.check(&t, &audience(&[4; 32]), 1000), Err(Bad::OtherRoom));
        // The official Identity Provider's two names are one; any other is not.
        assert!(ring.check(&Issuer::new(IDENTITY_ALIAS, 1).sign("Ann", &aud, 1000), &aud, 1000).is_ok());
        assert_eq!(
            ring.check(&Issuer::new("https://evil.example", 1).sign("Ann", &aud, 1000), &aud, 1000),
            Err(Bad::Invalid)
        );
        assert_eq!(ring.check(&Issuer::new(IDENTITY, 2).sign("Ann", &aud, 1000), &aud, 1000), Err(Bad::Invalid));
        // Any changed byte ends it.
        let mut bytes = t.clone().into_bytes();
        bytes[20] ^= 1;
        assert!(ring.check(&String::from_utf8(bytes).unwrap(), &aud, 1000).is_err());
        for bad in ["", "nplnid1", "nplnid1..", "nplnid1.e30.x", "x.y.z.w"] {
            assert!(ring.check(bad, &aud, 1000).is_err(), "{bad}");
        }
        // A name the game would not take is not taken either.
        assert_eq!(ring.check(&i.sign("A b", &aud, 1000), &aud, 1000), Err(Bad::Invalid));
        assert!(ring.fill(&serde_json::json!({})).is_err() && !ring.is_empty(), "the old keys stay");
    }
}
