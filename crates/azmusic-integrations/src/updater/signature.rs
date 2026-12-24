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

/// The public keys anyone can sign for: the points of small order, with
/// the top bit, which says nothing about them, left out. OpenSSL takes
/// them as keys, and for some a fixed signature then verifies whatever
/// the message. Nobody's real key is one of these; a placeholder typed
/// into [`RELEASE_KEYS`] might be.
const NOBODYS_KEYS: [[u8; KEY_BYTES]; 7] = [
    key_of(0x00, 0x00, 0x00),
    key_of(0x01, 0x00, 0x00),
    key_of(0xec, 0xff, 0x7f),
    key_of(0xed, 0xff, 0x7f),
    key_of(0xee, 0xff, 0x7f),
    [
        0x26, 0xe8, 0x95, 0x8f, 0xc2, 0xb2, 0x27, 0xb0, 0x45, 0xc3, 0xf4, 0x89, 0xf2, 0xef, 0x98,
        0xf0, 0xd5, 0xdf, 0xac, 0x05, 0xd3, 0xc6, 0x33, 0x39, 0xb1, 0x38, 0x02, 0x88, 0x6d, 0x53,
        0xfc, 0x05,
    ],
    [
        0xc7, 0x17, 0x6a, 0x70, 0x3d, 0x4d, 0xd8, 0x4f, 0xba, 0x3c, 0x0b, 0x76, 0x0d, 0x10, 0x67,
        0x0f, 0x2a, 0x20, 0x53, 0xfa, 0x2c, 0x39, 0xcc, 0xc6, 0x4e, 0xc7, 0xfd, 0x77, 0x92, 0xac,
        0x03, 0x7a,
    ],
];

/// Thirty-two bytes: `first`, thirty of `middle`, `last`.
const fn key_of(first: u8, middle: u8, last: u8) -> [u8; KEY_BYTES] {
    let mut bytes = [middle; KEY_BYTES];
    bytes[0] = first;
    bytes[KEY_BYTES - 1] = last;
    bytes
}

/// An Ed25519 public key from the base64 of its 32 bytes.
fn public_key(text: &str) -> Option<PKey<Public>> {
    let bytes = openssl::base64::decode_block(text.trim()).ok()?;
    let mut plain: [u8; KEY_BYTES] = bytes.as_slice().try_into().ok()?;
    plain[KEY_BYTES - 1] &= 0x7f;
    if NOBODYS_KEYS.contains(&plain) {
        return None;
    }
    PKey::public_key_from_raw_bytes(&bytes, Id::ED25519).ok()
}

/// The SHA-256 a signed list of checksums gives for the file `name` of
/// the release of `version`, in lower case; `None` when the list is not
/// one to go by.
///
/// A signature says who wrote the list, not what the list is of, so the
/// list is read strictly, and as one release's:
///
/// - Every line is exactly what `sha256sum` writes: the sum, two
///   characters, a name with no space in it. `sha256sum --check` and a
///   looser reader would otherwise disagree about a line with a third
///   space, and whoever signs checks with the first.
/// - `name` is there once. Two sums for one file is a list that says two
///   things.
/// - Every AppImage in it is this version's. A list that also vouches
///   for the AppImage of a version to come could be published again under
///   that version's tag, with that file.
pub(super) fn checksum_in_signed(list: &[u8], name: &str, version: &str) -> Option<String> {
    let list = std::str::from_utf8(list).ok()?;
    let list = list.strip_suffix('\n').unwrap_or(list);
    let ours = format!("azmusic-{version}-");
    let mut found = None;
    for line in list.split('\n') {
        let (sum, rest) = line.split_at_checked(64)?;
        let lower_hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
        if !sum.bytes().all(lower_hex) {
            return None;
        }
        let file = rest
            .strip_prefix("  ")
            .or_else(|| rest.strip_prefix(" *"))?;
        let plain = |byte: u8| byte.is_ascii_graphic() && byte != b'\\';
        if file.is_empty() || !file.bytes().all(plain) {
            return None;
        }
        if let Some(stem) = file.strip_suffix(".AppImage") {
            let arch = stem.strip_prefix(&ours)?;
            let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
            if arch.is_empty() || !arch.bytes().all(word) {
                return None;
            }
        }
        if file == name && found.replace(sum.to_owned()).is_some() {
            return None;
        }
    }
    found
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
    fn a_key_anyone_can_sign_for_is_no_key() {
        // The identity: OpenSSL takes it, and this signature then verifies
        // for any message at all.
        let mut identity = [0_u8; KEY_BYTES];
        identity[0] = 1;
        let mut forged = [0_u8; SIGNATURE_BYTES];
        forged[0] = 1;
        let taken = PKey::public_key_from_raw_bytes(&identity, Id::ED25519)
            .expect("OpenSSL reads the identity as a key");
        assert!(
            signed_by(&taken, LIST, &forged),
            "which is why it has to be refused here"
        );
        let forged = openssl::base64::encode_block(&forged);

        for (index, nobody) in NOBODYS_KEYS.iter().enumerate() {
            for top in [0x00, 0x80] {
                let mut bytes = *nobody;
                bytes[KEY_BYTES - 1] |= top;
                let text = openssl::base64::encode_block(&bytes);
                assert!(public_key(&text).is_none(), "key {index} with {top:#x}");
            }
        }
        let keys = Keys::from_base64(&[&openssl::base64::encode_block(&identity)]);
        assert!(keys.required(), "and it still stops updates");
        assert!(!keys.verify(LIST, &forged));
    }

    const SUM: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const OTHER: &str = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
    const NAME: &str = "azmusic-1.0.0-x86_64.AppImage";

    fn read(list: &str) -> Option<String> {
        checksum_in_signed(list.as_bytes(), NAME, "1.0.0")
    }

    #[test]
    fn a_signed_list_is_read_as_sha256sum_writes_it() {
        let list = format!(
            "{SUM}  {NAME}\n{OTHER}  azmusic-1.0.0-aarch64.AppImage\n\
             {OTHER}  azmusic-1.0.0-x86_64.AppImage.zsync\n{OTHER}  azmusic-1.0.0.cdx.json\n"
        );
        assert_eq!(read(&list).as_deref(), Some(SUM));
        // Binary mode, and no newline at the end.
        assert_eq!(read(&format!("{SUM} *{NAME}")).as_deref(), Some(SUM));
        // A file of a kind this version has not heard of is no harm.
        let list = format!("{OTHER}  azmusic-1.0.0-source.tar.zst\n{SUM}  {NAME}\n");
        assert_eq!(read(&list).as_deref(), Some(SUM));
        assert_eq!(read(&format!("{OTHER}  azmusic-1.0.0.cdx.json\n")), None);
    }

    #[test]
    fn a_line_sha256sum_would_read_otherwise_spoils_a_signed_list() {
        let good = format!("{SUM}  {NAME}\n");
        assert!(read(&good).is_some());
        for bad in [
            // Three spaces: to `sha256sum --check` a file called " azmusic…",
            // which `--ignore-missing` passes over without a word.
            format!("{OTHER}   {NAME}\n{good}"),
            format!("{good}{OTHER}   {NAME}\n"),
            format!("{OTHER}\t{NAME}\n{good}"),
            format!("{OTHER} {NAME}\n{good}"),
            // Upper case, a short sum, a long one.
            format!("{}  {NAME}\n", SUM.to_uppercase()),
            format!("{}  {NAME}\n", &SUM[1..]),
            format!("{SUM}0  {NAME}\n"),
            // What `sha256sum` writes for a name with a backslash in it.
            format!("\\{SUM}  {NAME}\n"),
            // Line endings, blank lines, a comment, a space in a name.
            format!("{SUM}  {NAME}\r\n"),
            format!("{good}\n"),
            format!("\n{good}"),
            format!("# a comment\n{good}"),
            format!("{good}{OTHER}  notes for 1.0.0.txt\n"),
            format!("{good}{OTHER}  \n"),
            // Not text.
            format!("{good}{OTHER}  na\u{ef}ve.txt\n"),
        ] {
            assert_eq!(read(&bad), None, "{bad:?}");
        }
        let mut bytes = good.clone().into_bytes();
        bytes.extend_from_slice(b"\xff\n");
        assert_eq!(checksum_in_signed(&bytes, NAME, "1.0.0"), None);
        assert_eq!(checksum_in_signed(b"", NAME, "1.0.0"), None);
    }

    #[test]
    fn a_signed_list_vouches_for_one_sum_and_one_version() {
        let good = format!("{SUM}  {NAME}\n");
        for bad in [
            // The file twice, with the same sum or another.
            format!("{good}{good}"),
            format!("{OTHER}  {NAME}\n{good}"),
            format!("{good}{OTHER} *{NAME}\n"),
            // An AppImage of a version to come, or of one gone by.
            format!("{good}{OTHER}  azmusic-2.0.0-x86_64.AppImage\n"),
            format!("{OTHER}  azmusic-0.9.0-aarch64.AppImage\n{good}"),
            // A pre-release's, which starts as this version's name does.
            format!("{good}{OTHER}  azmusic-1.0.0-rc.1-x86_64.AppImage\n"),
            // An AppImage that is not azmusic's at all.
            format!("{good}{OTHER}  other.AppImage\n"),
            format!("{good}{OTHER}  azmusic-1.0.0-.AppImage\n"),
        ] {
            assert_eq!(read(&bad), None, "{bad:?}");
        }
        // A list signed for a pre-release says nothing for the release.
        let earlier = format!("{SUM}  azmusic-1.0.0-rc.1-x86_64.AppImage\n");
        assert_eq!(read(&earlier), None);
        assert_eq!(
            checksum_in_signed(
                earlier.as_bytes(),
                "azmusic-1.0.0-rc.1-x86_64.AppImage",
                "1.0.0-rc.1"
            )
            .as_deref(),
            Some(SUM)
        );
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
