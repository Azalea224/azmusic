// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Something a provider needs only once it is asked something.
//!
//! Every provider is made at every start-up, whether its source is on or
//! not, so making one must cost next to nothing. What is dear to make,
//! as an HTTP client is, which reads the system's certificates, is kept
//! in a [`Later`] and made at the first use.

use std::fmt;
use std::sync::{Arc, OnceLock};

use crate::Result;

/// A value made the first time it is wanted and kept from then on. A
/// copy shares it with the one it was copied from.
pub struct Later<T> {
    inner: Arc<Inner<T>>,
}

struct Inner<T> {
    made: OnceLock<T>,
    make: Box<dyn Fn() -> Result<T> + Send + Sync>,
}

impl<T> Later<T> {
    /// A value that `make` makes when it is first wanted.
    pub fn new(make: impl Fn() -> Result<T> + Send + Sync + 'static) -> Self {
        Self {
            inner: Arc::new(Inner {
                made: OnceLock::new(),
                make: Box::new(make),
            }),
        }
    }

    /// The value, made now if it has not been. Making that failed is
    /// tried again the next time.
    pub fn made(&self) -> Result<&T> {
        if let Some(made) = self.inner.made.get() {
            return Ok(made);
        }
        // Two that come at once may both make one; the first is kept.
        let made = (self.inner.make)()?;
        Ok(self.inner.made.get_or_init(|| made))
    }

    /// Whether it has been made.
    pub fn is_made(&self) -> bool {
        self.inner.made.get().is_some()
    }
}

impl<T> Clone for Later<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T> fmt::Debug for Later<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Later")
            .field("made", &self.is_made())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::ProviderError;

    #[test]
    fn it_is_made_once_and_only_when_wanted() {
        let times = Arc::new(AtomicUsize::new(0));
        let later = Later::new({
            let times = Arc::clone(&times);
            move || Ok(times.fetch_add(1, Ordering::Relaxed) + 1)
        });
        let copy = later.clone();
        assert!(!later.is_made() && times.load(Ordering::Relaxed) == 0);
        assert_eq!(format!("{later:?}"), "Later { made: false }");

        assert_eq!(*later.made().expect("made"), 1);
        assert_eq!(*copy.made().expect("the same one"), 1);
        assert_eq!(*later.made().expect("still"), 1);
        assert!(copy.is_made());
        assert_eq!(times.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn making_that_failed_is_tried_again() {
        let times = Arc::new(AtomicUsize::new(0));
        let later = Later::new({
            let times = Arc::clone(&times);
            move || match times.fetch_add(1, Ordering::Relaxed) {
                0 => Err(ProviderError::Other("not this time".into())),
                tries => Ok(tries),
            }
        });
        assert!(later.made().is_err());
        assert!(!later.is_made());
        assert_eq!(*later.made().expect("made"), 1);
    }
}
