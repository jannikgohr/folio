//! The Folio editor on Android: the bridge to the soft keyboard, and a
//! demo app.
//!
//! On a desktop this crate builds to almost nothing. Only the parts that
//! need no Android are there, so that they are tested with everything
//! else.

#[cfg(target_os = "android")]
mod demo;
#[cfg(target_os = "android")]
mod keyboard;
#[cfg(any(target_os = "android", test))]
mod mailbox;
pub mod utf16;

#[cfg(target_os = "android")]
pub use keyboard::Keyboard;
