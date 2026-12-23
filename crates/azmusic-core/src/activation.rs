// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The token a desktop gives a launch, which lets a window come to the
//! front.
//!
//! Under Wayland a window may not take the focus by asking. The launcher
//! the user clicked gets a token from the compositor and hands it to the
//! program it starts (`XDG_ACTIVATION_TOKEN`); a window shown with that
//! token is one the user asked for, and the compositor lets it forward.
//! The core does nothing with a token but carry it from the client that
//! was given one (a second launch) to the interface, which owns the
//! window.

use std::fmt;

/// The longest token that is carried. The ones compositors make are a few
/// dozen characters; an X11 startup id, which names the host, can be a
/// few hundred.
const LONGEST: usize = 1024;

/// A desktop's permission for one window to come to the front, once and
/// for a short while.
///
/// It is a capability, so it is never logged: `Debug` does not print it.
#[derive(Clone, PartialEq, Eq)]
pub struct ActivationToken(String);

impl ActivationToken {
    /// A token as some other program gave it, or `None` when it is not
    /// one that can be handed on: empty, overlong, or with a control
    /// character in it. It may have come from any program on the session
    /// bus, and ends up in an environment variable, where a NUL cannot
    /// go.
    pub fn new(token: impl Into<String>) -> Option<Self> {
        let token = token.into();
        let usable =
            !token.is_empty() && token.len() <= LONGEST && !token.chars().any(char::is_control);
        usable.then_some(Self(token))
    }

    /// The token, to hand to the desktop. Do not log it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ActivationToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ActivationToken(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_kept_as_it_came() {
        let token = ActivationToken::new("gnome-shell/azmusic/1234-5-host_TIME678").expect("fine");
        assert_eq!(token.as_str(), "gnome-shell/azmusic/1234-5-host_TIME678");
    }

    #[test]
    fn what_cannot_be_a_token_is_refused() {
        assert_eq!(ActivationToken::new(""), None);
        assert_eq!(ActivationToken::new("with\0nul"), None);
        assert_eq!(ActivationToken::new("two\nlines"), None);
        assert_eq!(ActivationToken::new("x".repeat(LONGEST + 1)), None);
        assert!(ActivationToken::new("x".repeat(LONGEST)).is_some());
    }

    #[test]
    fn a_token_is_not_printed() {
        let token = ActivationToken::new("secret-token-value").expect("fine");
        let printed = format!("{token:?} {:?}", Some(&token));
        assert!(!printed.contains("secret"), "{printed}");
    }
}
