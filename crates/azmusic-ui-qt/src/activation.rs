// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Giving Qt the desktop's activation token before a window is raised.
//!
//! Under Wayland a window that asks for the focus gets it only with a
//! token from the compositor (see `ActivationToken` in the core). Qt has
//! no public call that takes one for a window that already exists. What
//! it does have, in its Wayland plugin, is this: a window that is shown
//! or asked to activate (`QWindow::requestActivate`) looks for the
//! `XDG_ACTIVATION_TOKEN` environment variable, uses its value as the
//! token, and removes it. That is how the first window of every Qt
//! application takes the launcher's token, and it works the same for a
//! later one (read in Qt 6.12's `QWaylandXdgSurface::requestActivate`).
//!
//! So the token is put in that variable for the length of the request
//! and no longer: whatever Qt did not take is removed again, so that no
//! program azmusic starts later inherits a token that is spent. The other
//! way in is `QNativeInterface::Private::QWaylandWindow`, which needs Qt's
//! private headers and is tied to one Qt version.

use azmusic_core::ActivationToken;

/// Where Qt's Wayland plugin looks for a token.
const TOKEN_ENV: &str = "XDG_ACTIVATION_TOKEN";

/// Runs `show`, which must show a window and ask for it to be activated
/// before it returns, with `token` where Qt finds it.
///
/// Call it on the Qt thread. Without a token it only runs `show`, and Qt
/// asks the compositor for a token of its own, which a compositor grants
/// or not as it sees fit.
pub(crate) fn with_token(token: Option<&ActivationToken>, show: impl FnOnce()) {
    let Some(token) = token else {
        show();
        return;
    };
    set(Some(token));
    show();
    // On a platform that has no use for it (X11), or with no window to
    // take it, it is still there.
    if std::env::var_os(TOKEN_ENV).is_some() {
        set(None);
    }
}

/// Sets the variable, or removes it.
#[allow(unsafe_code)]
fn set(token: Option<&ActivationToken>) {
    // SAFETY: changing the environment is unsafe because another thread
    // may be reading it at that moment. Rust's own readers, which include
    // starting yt-dlp, are kept out by the standard library's lock. What
    // is left is C code on another thread (libmpv's, say) calling
    // `getenv` in the same instant. glibc's `getenv` has been written to
    // survive that since 2.41, though its manual still forbids changing
    // the environment of a program with threads; with an older glibc
    // such a reader could in principle walk a list that had just been
    // moved. Qt takes the same chance in every Wayland application, when
    // it removes this variable on showing its first window. Here it
    // happens once per launch that brought a token. The value is known to
    // hold no NUL (`ActivationToken::new`), which would make the call
    // panic.
    unsafe {
        match token {
            Some(token) => std::env::set_var(TOKEN_ENV, token.as_str()),
            None => std::env::remove_var(TOKEN_ENV),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test, because the environment is the whole process's.
    #[test]
    fn the_token_is_in_the_environment_only_while_the_window_is_shown() {
        set(None);
        let token = ActivationToken::new("token-for-one-show").expect("a token");
        let seen = |name: &str| std::env::var(name).ok();

        // A platform that leaves it: gone afterwards all the same.
        let mut during = None;
        with_token(Some(&token), || during = seen(TOKEN_ENV));
        assert_eq!(during.as_deref(), Some("token-for-one-show"));
        assert_eq!(seen(TOKEN_ENV), None);

        // Qt's Wayland plugin takes it and removes it itself.
        with_token(Some(&token), || {
            assert_eq!(seen(TOKEN_ENV).as_deref(), Some("token-for-one-show"));
            set(None);
        });
        assert_eq!(seen(TOKEN_ENV), None);

        // No token: nothing is put there.
        let mut during = Some(String::new());
        with_token(None, || during = seen(TOKEN_ENV));
        assert_eq!(during, None);
    }
}
