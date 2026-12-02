//! Document IR and Markdown parsing.

pub mod model;
mod parse;

pub use model::{Block, CalloutKind, Document, Inline, ListItem, TableAlign, plain_text};
pub use parse::parse;
