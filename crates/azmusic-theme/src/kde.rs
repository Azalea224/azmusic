// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading the accent colour from KDE Plasma's `kdeglobals`.
//!
//! This parses the same INI file KConfig writes, so no KDE libraries are
//! needed. The file lives at `$XDG_CONFIG_HOME/kdeglobals`, normally
//! `~/.config/kdeglobals`.

use std::collections::BTreeMap;

use crate::Color;

/// Keys that can hold the accent, most specific first. Plasma only writes
/// `AccentColor` when the user picked a custom accent; otherwise the colour
/// scheme's focus and selection colours are the accent.
const CANDIDATES: [(&str, &str); 6] = [
    ("General", "AccentColor"),
    ("General", "accentColor"),
    ("Colors:Button", "DecorationFocus"),
    ("Colors:Button", "ForegroundActive"),
    ("Colors:Selection", "BackgroundNormal"),
    ("Colors:View", "DecorationFocus"),
];

/// Finds the accent colour in the text of a `kdeglobals` file.
pub fn accent_from_kdeglobals(content: &str) -> Option<Color> {
    let ini = parse_ini(content);
    CANDIDATES
        .iter()
        .filter_map(|(section, key)| ini.get(*section)?.get(*key))
        .find_map(|value| parse_color(value))
}

pub(crate) fn parse_ini(content: &str) -> BTreeMap<&str, BTreeMap<&str, &str>> {
    let mut sections: BTreeMap<&str, BTreeMap<&str, &str>> = BTreeMap::new();
    let mut current = "";
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            current = name;
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            sections
                .entry(current)
                .or_default()
                .insert(key.trim(), value.trim());
        }
    }
    sections
}

/// KDE writes colours as `r,g,b` (sometimes with a fourth alpha value) and
/// occasionally as hex.
pub(crate) fn parse_color(value: &str) -> Option<Color> {
    if let Ok(color) = value.parse::<Color>() {
        return Some(color);
    }
    if value.len() == 6
        && let Ok(color) = format!("#{value}").parse::<Color>()
    {
        return Some(color);
    }
    let mut parts = value.split(',').map(|p| p.trim().parse::<u8>());
    match (parts.next(), parts.next(), parts.next()) {
        (Some(Ok(r)), Some(Ok(g)), Some(Ok(b))) => Some(Color::rgb(r, g, b)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_the_explicit_accent() {
        let file = "\
[Colors:Selection]
BackgroundNormal=61,174,233

[General]
AccentColor=233,61,130
ColorScheme=BreezeDark
";
        assert_eq!(accent_from_kdeglobals(file), Some(Color::rgb(233, 61, 130)));
    }

    #[test]
    fn falls_back_to_the_colour_scheme() {
        let file = "[Colors:Selection]\nBackgroundNormal=61,174,233\n[General]\nName=Breeze\n";
        assert_eq!(accent_from_kdeglobals(file), Some(Color::rgb(61, 174, 233)));
    }

    #[test]
    fn skips_values_it_cannot_read() {
        let file = "[General]\nAccentColor=not a colour\n[Colors:View]\nDecorationFocus=#3daee9\n";
        assert_eq!(
            accent_from_kdeglobals(file),
            Some(Color::rgb(0x3d, 0xae, 0xe9))
        );
        assert_eq!(accent_from_kdeglobals("[General]\nName=Breeze\n"), None);
        assert_eq!(accent_from_kdeglobals(""), None);
    }
}
