// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the desktop says about appearance, through the XDG desktop
//! portal: whether it prefers dark or light, its accent colour and whether
//! it asks for more contrast.
//!
//! This is the setting GNOME applications follow, and KDE Plasma and
//! several other desktops answer it too. The values are passed on as the
//! portal gives them; what they mean for a theme is `azmusic-theme`'s to
//! say.

use std::collections::HashMap;
use std::pin::Pin;
use std::time::Duration;

use zbus::proxy::SignalStream;
use zbus::{Connection, Message, OwnedVariant, Proxy, Variant};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SETTINGS_INTERFACE: &str = "org.freedesktop.portal.Settings";
const NAMESPACE: &str = "org.freedesktop.appearance";

/// How long the portal has to answer. It is asked while the window waits
/// to be drawn, so not long.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(2);

/// The portal's appearance settings, as the portal gives them.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Appearance {
    /// 1 for dark, 2 for light and 0 for no preference.
    pub color_scheme: u32,
    /// Red, green and blue from 0 to 1. Numbers outside that range are
    /// how the portal says there is no accent.
    pub accent: Option<(f64, f64, f64)>,
    /// 1 when more contrast is asked for, otherwise 0.
    pub contrast: u32,
}

/// Why the portal's settings could not be read: there is no portal on
/// this desktop, or it does not offer them.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the desktop's appearance settings could not be read: {0}")]
pub struct AppearanceError(String);

fn failed(error: &zbus::Error) -> AppearanceError {
    AppearanceError(error.to_string())
}

/// A setting's value without the extra wrapping some portals give it.
fn unwrapped<'a>(mut value: &'a Variant<'a>) -> &'a Variant<'a> {
    while let Variant::Variant(inner) = value {
        value = inner;
    }
    value
}

impl Appearance {
    /// Takes up one setting. Settings it does not know, and values of the
    /// wrong kind, change nothing.
    fn take(&mut self, key: &str, value: &Variant<'_>) {
        match (key, unwrapped(value)) {
            ("color-scheme", Variant::U32(scheme)) => self.color_scheme = *scheme,
            ("contrast", Variant::U32(contrast)) => self.contrast = *contrast,
            ("accent-color", Variant::Structure(color)) => {
                self.accent = match color.fields() {
                    [Variant::F64(red), Variant::F64(green), Variant::F64(blue)] => {
                        Some((*red, *green, *blue))
                    }
                    _ => None,
                };
            }
            _ => {}
        }
    }
}

async fn read_from(connection: &Connection) -> Result<Appearance, AppearanceError> {
    let namespaces = (vec![NAMESPACE],);
    let call = connection.call_method(
        Some(SERVICE),
        PORTAL_PATH,
        Some(SETTINGS_INTERFACE),
        "ReadAll",
        &namespaces,
    );
    let reply = match tokio::time::timeout(ANSWER_TIMEOUT, call).await {
        Ok(Ok(reply)) => reply,
        Ok(Err(error)) => return Err(failed(&error)),
        Err(_) => return Err(AppearanceError("the desktop did not answer".into())),
    };
    let all: HashMap<String, HashMap<String, OwnedVariant>> =
        reply.body().deserialize().map_err(|error| failed(&error))?;
    let mut appearance = Appearance::default();
    for (key, value) in all.get(NAMESPACE).into_iter().flatten() {
        appearance.take(key, value);
    }
    Ok(appearance)
}

/// Reads the desktop's appearance settings once.
pub async fn read() -> Result<Appearance, AppearanceError> {
    let connection = Connection::session()
        .await
        .map_err(|error| failed(&error))?;
    read_from(&connection).await
}

async fn next_signal(stream: &mut SignalStream<'_>) -> Option<Message> {
    use zbus::export::futures_core::Stream;
    std::future::poll_fn(|context| Pin::new(&mut *stream).poll_next(context)).await
}

/// Follows the desktop's appearance settings: calls `changed` with them
/// as they are now, and again whenever one changes. Returns an error if
/// they cannot be read at all, and otherwise only when the session bus
/// goes away or `changed` answers `false`.
pub async fn follow(
    mut changed: impl FnMut(Appearance) -> bool + Send,
) -> Result<(), AppearanceError> {
    let connection = Connection::session()
        .await
        .map_err(|error| failed(&error))?;
    let proxy = Proxy::new(&connection, SERVICE, PORTAL_PATH, SETTINGS_INTERFACE)
        .await
        .map_err(|error| failed(&error))?;
    // Listening starts before the first reading, so a change between the
    // two is not missed.
    let mut changes = proxy
        .receive_signal("SettingChanged")
        .await
        .map_err(|error| failed(&error))?;
    let mut appearance = read_from(&connection).await?;
    if !changed(appearance) {
        return Ok(());
    }
    while let Some(signal) = next_signal(&mut changes).await {
        let body = signal.body();
        let Ok((namespace, key, value)) = body.deserialize::<(String, String, OwnedVariant)>()
        else {
            continue;
        };
        if namespace != NAMESPACE {
            continue;
        }
        let before = appearance;
        appearance.take(&key, &value);
        if appearance != before && !changed(appearance) {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_taken_as_the_portal_gives_them() {
        let mut appearance = Appearance::default();
        appearance.take("color-scheme", &Variant::U32(1));
        appearance.take("contrast", &Variant::U32(1));
        appearance.take("accent-color", &Variant::from((0.2_f64, 0.5_f64, 0.9_f64)));
        assert_eq!(
            appearance,
            Appearance {
                color_scheme: 1,
                accent: Some((0.2, 0.5, 0.9)),
                contrast: 1,
            }
        );
    }

    #[test]
    fn a_value_wrapped_twice_is_still_read() {
        // What the portal's older `Read` call, and some portals' change
        // signals, give.
        let mut appearance = Appearance::default();
        let wrapped = Variant::Variant(Box::new(Variant::U32(2)));
        appearance.take("color-scheme", &wrapped);
        assert_eq!(appearance.color_scheme, 2);
    }

    #[test]
    fn what_is_not_understood_changes_nothing() {
        let mut appearance = Appearance {
            color_scheme: 1,
            accent: Some((0.1, 0.1, 0.1)),
            contrast: 0,
        };
        let before = appearance;
        appearance.take("color-scheme", &Variant::from("dark"));
        appearance.take("something-new", &Variant::U32(5));
        assert_eq!(appearance, before);
        // An accent of the wrong shape is no accent.
        appearance.take("accent-color", &Variant::from((1_u32, 2_u32)));
        assert_eq!(appearance.accent, None);
    }
}
