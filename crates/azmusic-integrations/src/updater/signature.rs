// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether a release was signed by the project.
//!
//! A release's `SHA256SUMS` file says which AppImage belongs to it, and
//! `SHA256SUMS.sig` is an Ed25519 signature of that file, made with a key
//! that is kept away from GitHub. The other half of the key is built into
//! azmusic ([`RELEASE_KEYS`]), so somebody who can publish a release on
//! the project's GitHub account still cannot have an AppImage replace
//! itself with a program of theirs (decision record 10).
//!
//! The format is the plainest there is, so that `openssl` alone can make
//! and check one (`packaging/release-signing.sh`):
//!
//! - a key is the 32 bytes of an Ed25519 public key, in base64;
//! - a signature is the 64 bytes Ed25519 gives for the whole of
//!   `SHA256SUMS`, in base64, on a line of its own;
//! - `SHA256SUMS.sig` may hold several such lines, one for each key a
//!   release is signed with, which is how a key is replaced: a release is
//!   signed with the old key and the new, and carries the new one inside.
//!
//! The arithmetic is the system's OpenSSL's, which azmusic links anyway
//! for HTTPS. Nothing here reads the environment or a file: which keys
//! count is decided when azmusic is built.

use openssl::pkey::{Id, PKey, Public};
use openssl::sign::Verifier;

/// The keys a release may be signed with, each the base64 of an Ed25519
/// public key's 32 bytes.
///
/// **Empty until the project's owner has made the signing key.** While it
/// is empty no signature is asked for and an update is trusted on its
/// checksum alone, as every `0.x` release before signing was. From the
/// first build with a key in it, a release without a signature that one
/// of these keys verifies is refused.
///
/// To replace a key: add the new one here, sign releases with both until
/// every user can be expected to have a build that knows the new one,
/// then take the old one out.
pub(super) const RELEASE_KEYS: &[&str] = &[];

/// What a release's signature file is called.
pub(super) const SIGNATURE: &str = "SHA256SUMS.sig";

/// The largest signature file read. A line is 88 characters.
pub(super) const MAX_SIGNATURE: usize = 16 * 1024;

/// How many lines of a signature file are tried. A release signed with
/// more keys than this is not expected, and each try costs a little.
const MAX_LINES: usize = 8;

const KEY_BYTES: usize = 32;
const SIGNATURE_BYTES: usize = 64;

/// The keys a signature is checked against.
#[derive(Clone)]
pub(super) struct Keys {
    keys: Vec<PKey<Public>>,
    /// Whether any key was named at all, readable or not.
    required: bool,
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keys")
            .field("keys", &self.keys.len())
            .field("required", &self.required)
            .finish()
    }
}

impl Keys {
    /// The keys built into this azmusic.
    pub(super) fn built_in() -> Self {
        Self::from_base64(RELEASE_KEYS)
    }

    /// Reads keys from their base64. One that cannot be read is left out,
    /// which makes checking stricter, never laxer: see [`Keys::required`].
    pub(super) fn from_base64(named: &[&str]) -> Self {
        let keys = named
            .iter()
            .filter_map(|text| {
                let key = public_key(text);
                if key.is_none() {
                    tracing::error!("a release key built into azmusic could not be read");
                }
                key
            })
            .collect();
        Self {
            keys,
            required: !named.is_empty(),
        }
    }

    /// Whether a release has to be signed. It has to be as soon as any key
    /// is named, readable or not: a key that cannot be read must stop
    /// updates, not let unsigned ones through.
    pub(super) fn required(&self) -> bool {
        self.required
    }

    /// Whether `signatures`, the text of a signature file, holds a
    /// signature of `message` by one of these keys.
    pub(super) fn verify(&self, message: &[u8], signatures: &str) -> bool {
        signatures
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .take(MAX_LINES)
            .filter_map(|line| openssl::base64::decode_block(line).ok())
            .filter(|signature| signature.len() == SIGNATURE_BYTES)
            .any(|signature| {
                self.keys
                    .iter()
                    .any(|key| signed_by(key, message, &signature))
            })
    }
}

/// An Ed25519 public key from the base64 of its 32 bytes.
fn public_key(text: &str) -> Option<PKey<Public>> {
    let bytes = openssl::base64::decode_block(text.trim()).ok()?;
    if bytes.len() != KEY_BYTES {
        return None;
    }
    PKey::public_key_from_raw_bytes(&bytes, Id::ED25519).ok()
}

/// Whether `signature` is `key`'s signature of `message`. Any failure of
/// the library is a signature that does not verify.
fn signed_by(key: &PKey<Public>, message: &[u8], signature: &[u8]) -> bool {
    Verifier::new_without_digest(key)
        .and_then(|mut verifier| verifier.verify_oneshot(signature, message))
        .unwrap_or(false)
}

#[cfg(test)]
pub(super) mod testing {
    //! A key pair of a test's own.

    use openssl::pkey::{PKey, Private};
    use openssl::sign::Signer;

    use super::Keys;

    /// A signing key made for one test.
    pub(in super::super) struct TestKey(PKey<Private>);

    impl TestKey {
        pub(in super::super) fn new() -> Self {
            Self(PKey::generate_ed25519().expect("makes a key"))
        }

        /// The public half, as it would be built in.
        pub(in super::super) fn public(&self) -> String {
            openssl::base64::encode_block(&self.0.raw_public_key().expect("has a public half"))
        }

        pub(in super::super) fn keys(&self) -> Keys {
            Keys::from_base64(&[&self.public()])
        }

        /// A signature of `message`, as a line of a signature file.
        pub(in super::super) fn sign(&self, message: &[u8]) -> String {
            let mut signer = Signer::new_without_digest(&self.0).expect("makes a signer");
            let signature = signer.sign_oneshot_to_vec(message).expect("signs");
            format!("{}\n", openssl::base64::encode_block(&signature))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::TestKey;
    use super::*;

    const LIST: &[u8] = b"00ff  azmusic-1.0.0-x86_64.AppImage\n";

    #[test]
    fn the_keys_built_in_can_all_be_read() {
        // A slip in `RELEASE_KEYS` would stop every user's updates.
        for key in RELEASE_KEYS {
            assert!(public_key(key).is_some(), "{key} is not an Ed25519 key");
        }
        assert_eq!(Keys::built_in().keys.len(), RELEASE_KEYS.len());
        assert_eq!(Keys::built_in().required(), !RELEASE_KEYS.is_empty());
    }

    #[test]
    fn a_signature_by_the_key_verifies() {
        let key = TestKey::new();
        assert!(key.keys().verify(LIST, &key.sign(LIST)));
    }

    #[test]
    fn a_changed_list_does_not_verify() {
        let key = TestKey::new();
        let signature = key.sign(LIST);
        let mut changed = LIST.to_vec();
        changed[0] = b'1';
        assert!(!key.keys().verify(&changed, &signature));
        // Not even by one byte at the end.
        let mut longer = LIST.to_vec();
        longer.push(b'\n');
        assert!(!key.keys().verify(&longer, &signature));
    }

    #[test]
    fn a_signature_by_another_key_does_not_verify() {
        let key = TestKey::new();
        let other = TestKey::new();
        assert!(!key.keys().verify(LIST, &other.sign(LIST)));
    }

    #[test]
    fn what_is_not_a_signature_does_not_verify() {
        let key = TestKey::new();
        let keys = key.keys();
        let good = key.sign(LIST);
        let cut = &good.trim()[..40];
        for text in [
            "",
            "\n\n",
            "not base64 at all",
            "AAAA",
            cut,
            // Sixty-four bytes of nothing.
            &openssl::base64::encode_block(&[0; SIGNATURE_BYTES]),
            // The right bytes with one more.
            &openssl::base64::encode_block(&[1; SIGNATURE_BYTES + 1]),
        ] {
            assert!(!keys.verify(LIST, text), "{text:?} was taken");
        }
    }

    #[test]
    fn any_line_by_any_key_will_do() {
        // A release signed with the old key and the new one: a build that
        // knows either takes it.
        let old = TestKey::new();
        let new = TestKey::new();
        let file = format!("# azmusic 1.0.0\n{}\n{}", old.sign(LIST), new.sign(LIST));
        assert!(old.keys().verify(LIST, &file));
        assert!(new.keys().verify(LIST, &file));
        let both = Keys::from_base64(&[&old.public(), &new.public()]);
        assert!(both.verify(LIST, &new.sign(LIST)));
        assert!(!TestKey::new().keys().verify(LIST, &file));
    }

    #[test]
    fn only_the_first_few_lines_are_tried() {
        let key = TestKey::new();
        let wrong = TestKey::new().sign(LIST);
        let file = format!("{}{}", wrong.repeat(MAX_LINES), key.sign(LIST));
        assert!(!key.keys().verify(LIST, &file));
        let file = format!("{}{}", wrong.repeat(MAX_LINES - 1), key.sign(LIST));
        assert!(key.keys().verify(LIST, &file));
    }

    #[test]
    fn a_key_that_cannot_be_read_still_asks_for_a_signature() {
        let keys = Keys::from_base64(&["not a key"]);
        assert!(keys.keys.is_empty());
        assert!(keys.required());
        assert!(!keys.verify(LIST, &TestKey::new().sign(LIST)));
        // And with none built in, none is asked for.
        assert!(!Keys::from_base64(&[]).required());
        // A key of the wrong length is not a key.
        assert!(public_key(&openssl::base64::encode_block(&[7; 31])).is_none());
    }

    #[test]
    fn a_signature_made_with_the_openssl_command_verifies() {
        // Made once with a throwaway key, by the commands the maintainer
        // handbook gives:
        //   openssl genpkey -algorithm ed25519 -out test.pem
        //   openssl pkeyutl -sign -inkey test.pem -rawin -in SHA256SUMS | base64 -w0
        //   openssl pkey -in test.pem -pubout -outform DER | tail -c 32 | base64 -w0
        let list = b"ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb  azmusic-9.9.9-x86_64.AppImage\n";
        let keys = Keys::from_base64(&["sAwMiZYA4wuByuwY2Lc0Pu1J+WvCd2KG7bCWpFRnzFM="]);
        let signature = "XvEMYYKGvzi43PBl3gy887hOxq2f3S5kokAVZpulih+ZDayeAJf/mag0YOqjT/pbZik/obFztQuChpOoRUq8Bg==";
        assert!(keys.verify(list, signature));
        assert!(!keys.verify(&list[1..], signature));
    }
}
