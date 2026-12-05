/// Parsed Markdown document independent of terminal presentation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Heading {
        level: u8,
        inlines: Vec<Inline>,
    },
    Paragraph {
        inlines: Vec<Inline>,
    },
    List {
        ordered: bool,
        start: usize,
        items: Vec<ListItem>,
    },
    Quote {
        blocks: Vec<Block>,
    },
    Callout {
        kind: CalloutKind,
        title: String,
        blocks: Vec<Block>,
    },
    Code {
        language: Option<String>,
        code: String,
    },
    Mermaid {
        code: String,
    },
    Table {
        alignments: Vec<TableAlign>,
        header: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    Image {
        alt: String,
        src: String,
        title: String,
    },
    Rule,
    FootnoteDefinition {
        label: String,
        blocks: Vec<Block>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItem {
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableAlign {
    None,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl CalloutKind {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Note => "Note",
            Self::Tip => "Tip",
            Self::Important => "Important",
            Self::Warning => "Warning",
            Self::Caution => "Caution",
        }
    }

    #[must_use]
    pub fn icon(self) -> &'static str {
        match self {
            Self::Note => "🛈",
            Self::Tip => "💡",
            Self::Important => "⬥",
            Self::Warning => "⚠",
            Self::Caution => "⛔",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    Code(String),
    Strong(Vec<Inline>),
    Emph(Vec<Inline>),
    Strike(Vec<Inline>),
    Link {
        url: String,
        children: Vec<Inline>,
    },
    Image {
        alt: String,
        src: String,
        title: String,
    },
    LineBreak,
    SoftBreak,
    FootnoteRef(String),
    Math(String),
}

impl Inline {
    #[must_use]
    pub fn plain_text(&self) -> String {
        match self {
            Self::Text(text) | Self::Code(text) | Self::Math(text) => text.clone(),
            Self::Strong(children) | Self::Emph(children) | Self::Strike(children) => {
                plain_text(children)
            }
            Self::Link { children, .. } => plain_text(children),
            Self::Image { alt, .. } => alt.clone(),
            Self::LineBreak => "\n".to_string(),
            Self::SoftBreak => " ".to_string(),
            Self::FootnoteRef(label) => format!("[^{label}]"),
        }
    }
}

#[must_use]
pub fn plain_text(inlines: &[Inline]) -> String {
    inlines.iter().map(Inline::plain_text).collect()
}
