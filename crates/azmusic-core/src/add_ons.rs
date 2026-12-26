// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The add-on sources azmusic knows of: music sources that are programs
//! of their own, installed after azmusic by whoever wants one.
//!
//! This is a list of words and addresses to show. azmusic fetches none of
//! them and installs none of them: decision record 14.

/// A music source that can be installed beside azmusic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AddOn {
    /// The id of the provider it is once installed.
    pub id: &'static str,
    /// Its name, for showing.
    pub name: &'static str,
    /// What it is, in a sentence.
    pub about: &'static str,
    /// What the user risks with it, in a sentence or two.
    pub risk: &'static str,
    /// The page that says how to get it. Always `https`.
    pub page: &'static str,
}

/// Every add-on source azmusic knows of.
pub(crate) const KNOWN: [AddOn; 1] = [AddOn {
    id: "tidal",
    name: "Tidal",
    about: "Tidal, played and saved by azmusic itself, as a separate program you install.",
    risk: "It signs in to Tidal as one of Tidal's own applications, which Tidal's terms of use \
           do not allow. Tidal could close an account for it.",
    page: "https://github.com/Azalea224/azmusic-tidal",
}];

#[cfg(test)]
mod tests {
    use azmusic_model::ProviderId;

    use super::*;

    #[test]
    fn every_add_on_has_an_id_that_can_be_one_words_and_a_page_to_open() {
        for add_on in KNOWN {
            assert!(ProviderId::new(add_on.id).is_ok(), "{}", add_on.id);
            assert!(!add_on.name.is_empty());
            assert!(!add_on.about.is_empty());
            assert!(!add_on.risk.is_empty());
            assert!(add_on.page.starts_with("https://"), "{}", add_on.page);
        }
    }
}
