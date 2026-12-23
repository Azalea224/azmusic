// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The example plugin: counts the songs played since azmusic started and
//! shows the count in the sidebar, with a switch in Settings to hide it.

use azmusic_plugin_sdk::{PlayerState, Plugin, export, info, storage, ui};

#[derive(Default)]
struct Example {
    /// The id of the last track seen, to tell a new song from a pause.
    last_track: Option<String>,
    /// How many songs have started.
    count: u32,
    /// Whether the user wants the count in the sidebar.
    shown: bool,
}

impl Plugin for Example {
    fn start(&mut self) {
        self.shown = storage::get_flag("shown", true);
        info!("started, shown in the sidebar: {}", self.shown);
        self.render();
    }

    fn player_changed(&mut self, state: &PlayerState) {
        let track = state.track.as_ref().map(|track| track.id.clone());
        if track.is_some() && track != self.last_track {
            self.count += 1;
            self.render();
        }
        self.last_track = track;
    }

    fn action(&mut self, id: &str, value: Option<&str>) {
        if id == "shown" {
            self.shown = value == Some("true");
            storage::set_flag("shown", self.shown);
            self.render();
        }
    }
}

impl Example {
    /// Draws both slots again. A render replaces what was there.
    fn render(&self) {
        let toggle = ui::toggle("shown", "Show the count in the sidebar", self.shown);
        ui::render(ui::Slot::Settings, vec![toggle]);
        if self.shown {
            let line = format!("{} songs played this session", self.count);
            ui::render(ui::Slot::Sidebar, vec![ui::text(line)]);
        } else {
            ui::clear(ui::Slot::Sidebar);
        }
    }
}

export!(Example);
