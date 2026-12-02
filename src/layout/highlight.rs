use syntect::{
    easy::HighlightLines,
    highlighting::{FontStyle, Style, Theme as SyntectTheme, ThemeSet},
    parsing::{SyntaxReference, SyntaxSet},
};

use super::{Span, TextStyle};
use crate::theme::{Rgb, Theme};

/// Cached syntect syntax and theme data for layout.
pub(super) struct Highlighter {
    syntax_set: SyntaxSet,
    theme: SyntectTheme,
    code_bg: Rgb,
}

impl Highlighter {
    pub(super) fn new(theme: &Theme) -> Self {
        let syntax_set = SyntaxSet::load_defaults_newlines();
        let theme_set = ThemeSet::load_defaults();
        let syntect_theme = theme_set
            .themes
            .get(theme.syntax_theme_name())
            .cloned()
            .or_else(|| theme_set.themes.values().next().cloned())
            .unwrap_or_default();

        Self {
            syntax_set,
            theme: syntect_theme,
            code_bg: theme.code_bg,
        }
    }

    pub(super) fn syntax_set(&self) -> &SyntaxSet {
        &self.syntax_set
    }

    pub(super) fn syntax(&self, language: Option<&str>) -> &SyntaxReference {
        language
            .and_then(|language| {
                self.syntax_set
                    .find_syntax_by_token(language)
                    .or_else(|| self.syntax_set.find_syntax_by_extension(language))
            })
            .unwrap_or_else(|| self.syntax_set.find_syntax_plain_text())
    }

    pub(super) fn highlighter<'a>(&'a self, syntax: &'a SyntaxReference) -> HighlightLines<'a> {
        HighlightLines::new(syntax, &self.theme)
    }

    pub(super) fn spans(&self, ranges: &[(Style, &str)]) -> Vec<Span> {
        ranges
            .iter()
            .filter(|(_, text)| !text.is_empty())
            .map(|(style, text)| Span {
                text: (*text).to_string(),
                style: TextStyle {
                    fg: Some(Rgb::new(
                        style.foreground.r,
                        style.foreground.g,
                        style.foreground.b,
                    )),
                    bg: Some(self.code_bg),
                    bold: style.font_style.contains(FontStyle::BOLD),
                    italic: style.font_style.contains(FontStyle::ITALIC),
                    underline: style.font_style.contains(FontStyle::UNDERLINE),
                    dim: false,
                    strike: false,
                },
                link: None,
            })
            .collect()
    }
}
