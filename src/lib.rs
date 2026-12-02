//! Core library for `mdr`.
//!
//! The viewer is currently a scaffold. The library will grow the document IR,
//! layout engine, renderer, and Kitty transport in subsequent milestones.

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
