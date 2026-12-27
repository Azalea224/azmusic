// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The ids this provider hands out, and what each stands for.
//!
//! A media server's own ids are whatever it likes, and are only ever
//! handed back to the server that gave them. So an id of this provider
//! is a digest of the server's own id for the device and for the thing,
//! and what it stands for is looked up here, among what the server has
//! listed in this run. An id that was not handed out stands for nothing:
//! no id and no address from outside is ever sent to a server.
//!
//! The digest is the same from run to run, so a track that was saved or
//! queued keeps its id; it plays again once its album or folder has been
//! listed, which is when the server says where it is.
//!
//! What is kept is bounded ([`MOST`]): past that, what was longest ago
//! listed or asked for is forgotten.

use std::collections::HashMap;

use sha2::{Digest, Sha256};

use crate::didl::Kind;

/// How many things are remembered. A row is some hundred bytes.
pub(crate) const MOST: usize = 20_000;

/// One thing a server listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    /// The server's own id for it.
    pub(crate) object: String,
    pub(crate) kind: Kind,
    /// When it was last listed or asked for, as a count.
    used: u64,
}

/// What the chosen server has listed.
#[derive(Debug)]
pub(crate) struct Known {
    entries: HashMap<String, Entry>,
    uses: u64,
    most: usize,
}

impl Known {
    pub(crate) fn new() -> Self {
        Self::holding(MOST)
    }

    fn holding(most: usize) -> Self {
        Self {
            entries: HashMap::new(),
            uses: 0,
            most,
        }
    }

    /// Notes that the server with this id listed a thing, and gives the
    /// id it goes out under.
    pub(crate) fn note(&mut self, udn: &str, object: &str, kind: Kind) -> String {
        let id = id_of(udn, object);
        self.uses += 1;
        self.entries.insert(
            id.clone(),
            Entry {
                object: object.to_owned(),
                kind,
                used: self.uses,
            },
        );
        if self.entries.len() > self.most {
            // A quarter at a time, so that this is not done at every row.
            let mut ages: Vec<u64> = self.entries.values().map(|entry| entry.used).collect();
            ages.sort_unstable();
            let oldest_kept = ages[ages.len() - self.most * 3 / 4];
            self.entries.retain(|_, entry| entry.used >= oldest_kept);
        }
        id
    }

    /// What an id stands for, if it is one that was handed out. What is
    /// asked for is in use, and is as new as what was just listed.
    pub(crate) fn find(&mut self, id: &str) -> Option<&Entry> {
        let entry = self.entries.get_mut(id)?;
        self.uses += 1;
        entry.used = self.uses;
        Some(entry)
    }

    /// Forgets everything: the server is another, or none.
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// The id a thing goes out under: thirty-two hexadecimal digits that say
/// nothing of the server's own id.
pub(crate) fn id_of(udn: &str, object: &str) -> String {
    let mut digest = Sha256::new();
    // The length first, or the two could be cut elsewhere and come to
    // the same.
    digest.update((udn.len() as u64).to_le_bytes());
    digest.update(udn.as_bytes());
    digest.update(object.as_bytes());
    digest.finalize()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const UDN: &str = "uuid:4d696e69-444c-164e-9d41-000000000001";

    #[test]
    fn an_id_is_a_digest_and_holds_nothing_of_the_servers() {
        let id = id_of(UDN, "../../etc/passwd?x=<y>");
        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(id, id_of(UDN, "../../etc/passwd?x=<y>"));
        assert_ne!(id, id_of(UDN, "64$1"));
        // The same id at another server is another thing.
        assert_ne!(id_of(UDN, "64$1"), id_of("uuid:other", "64$1"));
        assert_ne!(id_of("uuid:a", "b64"), id_of("uuid:ab", "64"));
    }

    #[test]
    fn only_what_was_handed_out_is_found() {
        let mut known = Known::new();
        let id = known.note(UDN, "64$1", Kind::Album);
        let entry = known.find(&id).expect("noted");
        assert_eq!((entry.object.as_str(), entry.kind), ("64$1", Kind::Album));
        for stranger in ["64$1", "", "0", &id_of(UDN, "64$2"), &id.to_uppercase()] {
            assert_eq!(known.find(stranger), None, "{stranger}");
        }
        known.clear();
        assert_eq!(known.find(&id), None);
    }

    #[test]
    fn what_is_asked_for_is_kept_over_what_is_only_listed() {
        let mut known = Known::holding(100);
        let queued = known.note(UDN, "queued", Kind::Track);
        let left = known.note(UDN, "left", Kind::Track);
        // Far more rows than are kept, and one id in use all the while.
        for n in 0..1_000 {
            known.note(UDN, &format!("row-{n}"), Kind::Track);
            if n % 50 == 0 {
                assert!(known.find(&queued).is_some(), "gone after {n} rows");
            }
        }
        assert!(known.find(&queued).is_some());
        assert_eq!(known.find(&left), None);
        assert!(known.len() <= 100);
    }

    #[test]
    fn what_was_listed_longest_ago_goes_first() {
        let mut known = Known::holding(100);
        let ids: Vec<String> = (0..100)
            .map(|n| known.note(UDN, &n.to_string(), Kind::Track))
            .collect();
        // Listed again, the first is as new as any.
        known.note(UDN, "0", Kind::Track);
        known.note(UDN, "100", Kind::Track);
        assert!(known.len() <= 100 && known.len() >= 75, "{}", known.len());
        assert!(known.find(&ids[0]).is_some());
        assert!(known.find(&ids[1]).is_none());
        assert!(known.find(&ids[99]).is_some());
        // However much is listed, no more is kept.
        for n in 0..10_000 {
            known.note(UDN, &format!("more-{n}"), Kind::Track);
        }
        assert!(known.len() <= 100);
    }
}
