//! Core library for `mdr`.

pub mod app;
pub mod cli;
pub mod config;
pub mod doc;
pub mod image;
pub mod kitty;
pub mod layout;
pub mod options;
pub mod render;
pub mod source;
pub mod term;
pub mod theme;
pub mod ui;
pub mod watch;

/// The crate version, as reported by `mdr --version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::VERSION;

    #[test]
    fn version_is_not_empty() {
        assert!(!VERSION.is_empty());
    }
}
