// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The trait a plugin implements and the macro that registers it.

use crate::PlayerState;

/// A plugin: what azmusic calls, and when.
///
/// Every method has a default that does nothing, so a plugin implements
/// only the ones it needs. The value is made with [`Default`] the first
/// time azmusic calls the plugin; register the type with
/// [`export!`](crate::export).
pub trait Plugin: Default + 'static {
    /// Called once when the plugin is switched on, and at start-up for a
    /// plugin that was left on. The place to read [`storage`](crate::storage)
    /// and render the first widgets.
    fn start(&mut self) {}

    /// Called when the track, the status, the volume or the speed changes.
    ///
    /// Only delivered to a plugin with the `player` permission.
    fn player_changed(&mut self, state: &PlayerState) {
        let _ = state;
    }

    /// Called about twice a second while music plays, and after every seek,
    /// with the position in milliseconds.
    ///
    /// Only delivered to a plugin with the `player` permission. This is the
    /// nearest thing a plugin has to a timer; it does not arrive while
    /// playback is paused.
    fn position(&mut self, position_ms: u64) {
        let _ = position_ms;
    }

    /// Called when the user uses a widget the plugin rendered. `id` is the
    /// widget's id. `value` is `None` for a button, `Some("true")` or
    /// `Some("false")` for a toggle and the number as text for a slider.
    fn action(&mut self, id: &str, value: Option<&str>) {
        let _ = (id, value);
    }

    /// Called when the plugin has been switched off or azmusic quits.
    /// Widgets are taken down by the host; there is no need to clear them
    /// here.
    ///
    /// The place to write what is to be found again to
    /// [`storage`](crate::storage), and only that: nothing is said to be
    /// playing any more, every request fails, and the player takes no
    /// orders. A plugin that was in another call when it was switched off
    /// is refused the same for the rest of it, and there it stores nothing
    /// either.
    fn stop(&mut self) {}
}

/// Registers a type as this crate's plugin.
///
/// Use it once, at the top level of the crate, with a type that implements
/// [`Plugin`]:
///
/// ```no_run
/// use azmusic_plugin_sdk::{Plugin, export};
///
/// #[derive(Default)]
/// struct Quiet;
///
/// impl Plugin for Quiet {}
///
/// export!(Quiet);
/// # fn main() {}
/// ```
///
/// The macro writes the functions the WebAssembly component exports. They
/// keep one value of the type and pass each call from azmusic on to it.
#[macro_export]
macro_rules! export {
    ($plugin:ty) => {
        // The generated export glue is `unsafe` code: it reads arguments
        // the host passes by raw pointer.
        #[doc(hidden)]
        #[allow(unsafe_code)]
        mod __azmusic_plugin_export {
            use super::*;
            use $crate::__private as sdk;

            struct Exported;

            impl sdk::Guest for Exported {
                fn start() {
                    sdk::with::<$plugin>(|plugin| sdk::Plugin::start(plugin));
                }
                fn on_player_changed(state: sdk::PlayerState) {
                    sdk::with::<$plugin>(|plugin| sdk::Plugin::player_changed(plugin, &state));
                }
                fn on_position(position_ms: u64) {
                    sdk::with::<$plugin>(|plugin| sdk::Plugin::position(plugin, position_ms));
                }
                fn on_ui_action(
                    widget_id: sdk::String,
                    value: ::core::option::Option<sdk::String>,
                ) {
                    sdk::with::<$plugin>(|plugin| {
                        sdk::Plugin::action(plugin, &widget_id, value.as_deref())
                    });
                }
                fn stop() {
                    sdk::with::<$plugin>(|plugin| sdk::Plugin::stop(plugin));
                }
            }

            sdk::export_bindings!(Exported with_types_in $crate::bindings);
        }
    };
}

/// What [`export!`](crate::export) expands to. Not part of the API.
#[doc(hidden)]
pub mod private {
    use std::any::Any;
    use std::cell::RefCell;

    pub use crate::bindings::export as export_bindings;
    pub use crate::bindings::exports::azmusic::plugin::events::Guest;
    pub use crate::{PlayerState, Plugin};
    pub use std::string::String;

    thread_local! {
        // A guest has one thread, so this is the plugin's one value.
        static PLUGIN: RefCell<Option<Box<dyn Any>>> = const { RefCell::new(None) };
    }

    /// Runs `call` with the plugin's value, making it first if this is the
    /// first call.
    ///
    /// The host never calls a plugin while another call into it is running,
    /// so the value is never borrowed twice; if it somehow were, the second
    /// call is dropped instead of panicking.
    pub fn with<P: Plugin>(call: impl FnOnce(&mut P)) {
        PLUGIN.with(|slot| {
            let Ok(mut slot) = slot.try_borrow_mut() else {
                return;
            };
            let value = slot.get_or_insert_with(|| Box::new(P::default()));
            if let Some(plugin) = value.downcast_mut::<P>() {
                call(plugin);
            }
        });
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[derive(Default)]
        struct Counter {
            calls: u32,
        }

        impl Plugin for Counter {
            fn start(&mut self) {
                self.calls += 1;
            }
        }

        #[test]
        fn one_value_is_kept_between_calls() {
            with::<Counter>(Plugin::start);
            with::<Counter>(Plugin::start);
            let mut seen = 0;
            with::<Counter>(|plugin| seen = plugin.calls);
            assert_eq!(seen, 2);
        }

        #[test]
        fn a_call_made_during_another_is_dropped() {
            let mut inner_ran = false;
            with::<Counter>(|_| with::<Counter>(|_| inner_ran = true));
            assert!(!inner_ran);
        }
    }
}
