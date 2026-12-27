// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A music source as a program of its own: both ends of the link.
//!
//! Decision record 14 has azmusic load a source that was installed after
//! it. Such an *add-on source* is a program in a folder of its own with a
//! `source.toml` beside it; azmusic starts it and speaks to it over its
//! standard input and output, in lines of JSON ([`wire`]).
//!
//! - **The add-on's end** is [`Link`]: a provider written for azmusic
//!   becomes an add-on with [`Link::serve`], and keeps its sign-in in
//!   azmusic's own store through [`Link::secrets`].
//! - **azmusic's end** is [`RemoteProvider`], which is a
//!   [`Provider`](azmusic_provider::Provider) like any other to the core,
//!   made from a [`Manifest`] that [`find`] read from one of
//!   [`folders_of_this_desktop`].
//!
//! What a provider answers without waiting crosses in what the add-on
//! says of itself ([`Description`]), and in `source.toml` until the
//! program has run: how a server of it is signed in to
//! (`server_sign_in`), the parts its library has (`library_sections`)
//! and what its categories are (`categories_name`) among them. An
//! add-on from before those says none of them and is taken as a
//! provider that leaves them alone. What a source finds to sign in to
//! (`sign_in_choices`) is a call like any other, asked only when the
//! user looks; an add-on that does not know the call, or a way to sign
//! in that is newer than it, fails in words.
//!
//! Three things of the provider interface do not cross the link: a
//! player of the provider's own (`Playback::Session`), the browsers a
//! sign-in could be read out of (`sign_in_browsers`), and what record 14
//! does not offer an add-on at all (`plays_folders`, `application`).
//!
//! An add-on runs with all the user's rights. Nothing here confines it;
//! what this crate guards is azmusic:
//!
//! - a line is read only as far as its limit, what an add-on asks about
//!   its secret is answered at the pace of the store, and one that does
//!   not read what it is sent is ended;
//! - an address an add-on names is checked before it is believed: a
//!   stream and a page to open, and a picture or it is no picture;
//! - an id in an answer is the add-on's own, or the row it is in is
//!   dropped: an add-on cannot have a song of another source rated or
//!   a playlist of another source deleted. And its own text is plain
//!   and at most 256 bytes: ids are written to the log as they are;
//! - words of its own that are shown as a message or logged are made
//!   plain and held to a length, and nothing else a message carries
//!   reaches a log.
//!
//! # When the program is ended
//!
//! With everything it started, as a process group:
//!
//! - when azmusic quits ([`RemoteProvider::shut_down_for_good`]), and when the
//!   provider is dropped;
//! - when its source is switched off: at once if nothing waits for it,
//!   else once nothing has been asked of it for three minutes, which is
//!   also what becomes of one started for a song that was queued before
//!   the source was switched off ([`RemoteProvider::set_switched_on`]);
//! - when it is stuck: a call waited the whole of its time and nothing
//!   at all came from the program in it. A call that is merely late
//!   fails by itself, and the program is told that its answer is no
//!   longer wanted;
//! - when it leaves what it is sent unread, or sends a line longer than
//!   a line may be;
//! - when azmusic is told to end at once, by a second Ctrl+C or because
//!   it did not close in time ([`RemoteProvider::end_now`]).
//!
//! A program that is being ended is given a moment to end by itself.
//! If whoever was ending it gives up half way through that moment, or
//! azmusic quits in it, the program is ended on the spot.
//!
//! **What remains:** azmusic ended from outside with no warning
//! (`SIGKILL`, a crash, the memory running out) ends nothing itself. The
//! program then finds its standard input closed: one built on
//! [`Link::serve`] comes back from it and ends, and should end what it
//! started as it does. A program of another making that does not read
//! its input, or a helper of an add-on's that nothing tells, may stay
//! until the session ends.
//!
//! # For whoever writes an add-on
//!
//! - **Use Tokio's `current_thread` runtime** unless there is a reason
//!   not to (`#[tokio::main(flavor = "current_thread")]`). The default
//!   starts a thread for every processor, and each thread that stays
//!   costs the user a heap of its own for as long as the source is on.
//!   An add-on waits for a service and for azmusic; one thread does
//!   that.
//! - Say in `source.toml` what the program then says in `hello`: until
//!   the program has run, the file is all azmusic knows.
//! - Answer only ids of your own source, pictures at `https` addresses,
//!   and streams at `https` addresses (or plain `http` on this
//!   computer). Anything else is dropped or refused, as above.
//! - Keep what follows `source:` in an id to 256 bytes, with no control
//!   character, no line or paragraph separator and no mark that says
//!   which way text runs. A space and any letter may be in it. If the
//!   service's own ids are not like that, encode them.
//! - Keep the sign-in in [`Link::secrets`] and nowhere else, at most
//!   [`SECRET_LIMIT`] bytes of it, and ask when it changes, not at every
//!   call.
//! - A call is waited for two minutes, `auth_state` and `requirements`
//!   like any other, not counting the time azmusic's own store takes
//!   to answer what the add-on asked about its secret: a keyring may
//!   wait for the user. A late answer is dropped, and `cancel` says so.
//! - Never let the whole program wait on one thing. One that sends
//!   nothing at all, to any call, for as long as a call waits is taken
//!   for stuck and ended, with whatever else it was doing: a save too.

mod answers;
mod guest;
mod host;
mod lines;
mod links;
mod manifest;
pub mod wire;

#[cfg(test)]
mod scratch;
#[cfg(test)]
mod tests;

pub use guest::{About, Link};
pub use host::RemoteProvider;
pub use manifest::{Manifest, ManifestError, SOURCE_FILE, find, folders_of_this_desktop};
pub use wire::{Description, LinkKind, LinkPattern, PROTOCOL, SECRET_LIMIT};
