//! The user interface, in airsplice-player's design language.

pub mod output;
pub mod picture;
pub mod station;
mod view;

#[cfg(test)]
mod tests;

// The palette, icons and small components every Airsplice app shares.
pub use airsplice_ui::{icons, theme, widgets};
