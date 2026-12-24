// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Widgets azmusic draws for the plugin. Needs no permission.
//!
//! A plugin never draws. It hands [`render`] a list of widgets for one of
//! four places ([`Slot`]) and azmusic draws them in the user's theme. Each
//! call replaces what the plugin showed there before, so a plugin renders
//! the whole slot again whenever something in it changes. What the user
//! does with a widget comes back through
//! [`Plugin::action`](crate::Plugin::action), named by the widget's id.
//!
//! ```no_run
//! use azmusic_plugin_sdk::ui;
//!
//! ui::render(
//!     ui::Slot::Sidebar,
//!     vec![ui::text("Sleep timer"), ui::button("start", "Start")],
//! );
//! ```

use crate::bindings::azmusic::plugin::ui as host;

pub use host::{Button, Lines, Slider, Slot, Toggle, Widget};

/// Replaces everything the plugin shows in `slot`. An empty list takes it
/// away, as [`clear`] does.
pub fn render(slot: Slot, widgets: Vec<Widget>) {
    host::render(slot, &widgets);
}

/// Removes everything the plugin shows in `slot`.
pub fn clear(slot: Slot) {
    host::render(slot, &[]);
}

/// A line of text.
pub fn text(text: impl Into<String>) -> Widget {
    Widget::Text(text.into())
}

/// A button. Pressing it calls `action(id, None)`.
pub fn button(id: impl Into<String>, label: impl Into<String>) -> Widget {
    Widget::Button(Button {
        id: id.into(),
        label: label.into(),
        icon: None,
    })
}

/// A button with an icon. API 0.1 does not yet say which icon names a host
/// knows; one it does not know is left out and the label is shown. The
/// label is needed either way: it is what a screen reader says.
pub fn icon_button(
    id: impl Into<String>,
    label: impl Into<String>,
    icon: impl Into<String>,
) -> Widget {
    Widget::Button(Button {
        id: id.into(),
        label: label.into(),
        icon: Some(icon.into()),
    })
}

/// A switch. Flipping it calls `action(id, Some("true"))` or
/// `action(id, Some("false"))`.
///
/// The host shows what was last rendered, so render the slot again with
/// the new `on` after handling the action.
pub fn toggle(id: impl Into<String>, label: impl Into<String>, on: bool) -> Widget {
    Widget::Toggle(Toggle {
        id: id.into(),
        label: label.into(),
        on,
    })
}

/// A slider from `min` to `max`. Moving it calls `action(id, Some(number))`
/// with the new value as text.
pub fn slider(
    id: impl Into<String>,
    label: impl Into<String>,
    min: f32,
    max: f32,
    value: f32,
) -> Widget {
    Widget::Slider(Slider {
        id: id.into(),
        label: label.into(),
        min,
        max,
        value,
    })
}

/// A column of lines with one of them picked out, counted from 0: lyrics
/// with the line being sung, for instance.
pub fn lines(items: Vec<String>, highlighted: Option<usize>) -> Widget {
    Widget::Lines(Lines {
        items,
        highlighted: highlighted.and_then(|index| u32::try_from(index).ok()),
        starts_ms: Vec::new(),
    })
}

/// The same, where it is known when each line begins: each is given as
/// its time in the track, in milliseconds, and its words. A press on a
/// line then takes the player to it, which needs no permission of the
/// plugin, since it is the listener who asks.
pub fn timed_lines(items: Vec<(u64, String)>, highlighted: Option<usize>) -> Widget {
    let (starts_ms, items) = items.into_iter().unzip();
    Widget::Lines(Lines {
        items,
        highlighted: highlighted.and_then(|index| u32::try_from(index).ok()),
        starts_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructors_fill_the_widgets() {
        assert_eq!(text("hello"), Widget::Text("hello".to_owned()));
        let Widget::Button(plain) = button("go", "Go") else {
            panic!("not a button");
        };
        assert_eq!((plain.id.as_str(), plain.icon), ("go", None));
        let Widget::Button(icon) = icon_button("go", "Go", "go-next") else {
            panic!("not a button");
        };
        assert_eq!(icon.icon.as_deref(), Some("go-next"));
        let Widget::Lines(lines) = lines(vec!["a".to_owned(), "b".to_owned()], Some(1)) else {
            panic!("not lines");
        };
        assert_eq!(lines.highlighted, Some(1));
        assert!(lines.starts_ms.is_empty());
        let timed = timed_lines(vec![(0, "a".to_owned()), (1500, "b".to_owned())], Some(0));
        let Widget::Lines(timed) = timed else {
            panic!("not lines");
        };
        assert_eq!(timed.items, ["a", "b"]);
        assert_eq!(timed.starts_ms, [0, 1500]);
    }
}
