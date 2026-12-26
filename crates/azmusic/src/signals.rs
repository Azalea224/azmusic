// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Ending when a signal says to: Ctrl+C in a terminal, `kill`, the
//! session logging out.
//!
//! Left to itself a signal ends azmusic on the spot, and nothing it
//! started hears of it. A song being saved goes on being fetched by a
//! program in a group of its own, as the account, with the sign-in in a
//! file beside it; a player a source plays in plays on. So the first
//! signal is taken as *Quit*: the window closes and everything is ended
//! in its order (`App::shut_down`). A second one, or a window that does
//! not close, ends azmusic at once as before.
//!
//! At once means that nothing azmusic would do on its way out is done,
//! and a program it started in a group of its own would be left behind
//! with nobody to end it. Whoever starts such programs hands over what
//! ends them without waiting (`last` in [`quit_when_told`]), and that is
//! run first.

use std::time::Duration;

use azmusic_core::{App, Command};
use tokio::signal::unix::{Signal, SignalKind, signal};

/// How long the window is given to close before azmusic is ended
/// anyway. Closing takes a second or two.
const PATIENCE: Duration = Duration::from_secs(10);

/// Waits for either signal.
async fn told(interrupt: &mut Signal, terminate: &mut Signal) {
    tokio::select! {
        _ = interrupt.recv() => {}
        _ = terminate.recv() => {}
    }
}

/// Starts the task that turns a signal to end into a quit.
///
/// `last` is what is done when azmusic has to be ended at once after
/// all: ending the programs that would otherwise outlive it. It must
/// wait for nothing, since what it runs in may be what hangs.
pub(crate) fn quit_when_told(
    runtime: &tokio::runtime::Handle,
    app: App,
    last: impl FnOnce() + Send + 'static,
) {
    let _inside_runtime = runtime.enter();
    let signals = (
        signal(SignalKind::interrupt()),
        signal(SignalKind::terminate()),
    );
    let (Ok(mut interrupt), Ok(mut terminate)) = signals else {
        tracing::debug!("signals cannot be listened for; one ends azmusic at once");
        return;
    };
    runtime.spawn(async move {
        told(&mut interrupt, &mut terminate).await;
        tracing::info!("told to end by a signal; closing as Quit does");
        if let Err(error) = app.dispatch(Command::Quit).await {
            tracing::debug!(%error, "could not ask the window to close");
        }
        // The task goes with the runtime when azmusic has closed. Still
        // here after this, it has not.
        tokio::select! {
            () = told(&mut interrupt, &mut terminate) => {}
            () = tokio::time::sleep(PATIENCE) => {}
        }
        end_now(last);
    });
}

/// Ends azmusic as a signal nobody listens for would have: at once, with
/// nothing run on the way out but `last`. The window may be the thing
/// that hangs.
fn end_now(last: impl FnOnce()) -> ! {
    // Whatever becomes of it, azmusic ends.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(last));
    let _ = rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::KILL);
    std::process::abort()
}
