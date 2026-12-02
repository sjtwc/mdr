use std::env;

use crate::options::ThemeChoice;

/// A 24-bit terminal color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    #[must_use]
    pub fn fg(self) -> String {
        format!("\x1b[38;2;{};{};{}m", self.r, self.g, self.b)
    }

    #[must_use]
    pub fn bg(self) -> String {
        format!("\x1b[48;2;{};{};{}m", self.r, self.g, self.b)
    }
}

/// Semantic terminal palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalloutColors {
    pub note: Rgb,
    pub tip: Rgb,
    pub important: Rgb,
    pub warning: Rgb,
    pub caution: Rgb,
}

#[derive(Debug, Clone)]
pub struct Theme {
    pub dark: bool,
    pub body: Rgb,
    pub muted: Rgb,
    pub link: Rgb,
    pub link_underline: Rgb,
    pub headings: [Rgb; 6],
    pub inline_code: Rgb,
    pub code_fg: Rgb,
    pub code_bg: Rgb,
    pub border: Rgb,
    pub quote: Rgb,
    pub table_header: Rgb,
    pub diff_add: Rgb,
    pub diff_remove: Rgb,
    pub focus_bg: Rgb,
    pub search_bg: Rgb,
    pub search_fg: Rgb,
    pub callouts: CalloutColors,
}

impl Theme {
    #[must_use]
    pub fn dark() -> Self {
        Self {
            dark: true,
            body: Rgb::new(230, 230, 230),
            muted: Rgb::new(156, 163, 175),
            link: Rgb::new(95, 175, 255),
            link_underline: Rgb::new(95, 175, 255),
            headings: [
                Rgb::new(255, 95, 135),
                Rgb::new(95, 215, 255),
                Rgb::new(255, 215, 95),
                Rgb::new(135, 255, 175),
                Rgb::new(215, 175, 255),
                Rgb::new(156, 163, 175),
            ],
            inline_code: Rgb::new(255, 175, 95),
            code_fg: Rgb::new(215, 215, 215),
            code_bg: Rgb::new(30, 32, 38),
            border: Rgb::new(95, 135, 135),
            quote: Rgb::new(175, 215, 95),
            table_header: Rgb::new(255, 255, 255),
            diff_add: Rgb::new(95, 255, 135),
            diff_remove: Rgb::new(255, 95, 95),
            focus_bg: Rgb::new(45, 48, 58),
            search_bg: Rgb::new(110, 85, 0),
            search_fg: Rgb::new(255, 255, 255),
            callouts: CalloutColors {
                note: Rgb::new(0, 175, 255),
                tip: Rgb::new(135, 255, 175),
                important: Rgb::new(215, 175, 255),
                warning: Rgb::new(255, 215, 95),
                caution: Rgb::new(255, 0, 0),
            },
        }
    }

    #[must_use]
    pub fn light() -> Self {
        Self {
            dark: false,
            body: Rgb::new(32, 32, 32),
            muted: Rgb::new(96, 96, 96),
            link: Rgb::new(0, 95, 215),
            link_underline: Rgb::new(0, 95, 215),
            headings: [
                Rgb::new(215, 0, 95),
                Rgb::new(0, 95, 175),
                Rgb::new(175, 95, 0),
                Rgb::new(0, 135, 95),
                Rgb::new(95, 0, 175),
                Rgb::new(96, 96, 96),
            ],
            inline_code: Rgb::new(175, 95, 0),
            code_fg: Rgb::new(48, 48, 48),
            code_bg: Rgb::new(238, 240, 244),
            border: Rgb::new(90, 120, 120),
            quote: Rgb::new(75, 130, 30),
            table_header: Rgb::new(0, 0, 0),
            diff_add: Rgb::new(0, 135, 0),
            diff_remove: Rgb::new(175, 0, 0),
            focus_bg: Rgb::new(230, 235, 242),
            search_bg: Rgb::new(255, 235, 130),
            search_fg: Rgb::new(0, 0, 0),
            callouts: CalloutColors {
                note: Rgb::new(0, 95, 215),
                tip: Rgb::new(0, 135, 0),
                important: Rgb::new(95, 0, 175),
                warning: Rgb::new(175, 95, 0),
                caution: Rgb::new(175, 0, 0),
            },
        }
    }

    #[must_use]
    pub fn resolve(choice: ThemeChoice) -> Self {
        match choice {
            ThemeChoice::Light => Self::light(),
            ThemeChoice::Dark => Self::dark(),
            ThemeChoice::Auto => {
                if detect_light_background() {
                    Self::light()
                } else {
                    Self::dark()
                }
            }
        }
    }

    #[must_use]
    pub fn heading(&self, level: u8) -> Rgb {
        let index = usize::from(level.clamp(1, 6)) - 1;
        self.headings[index]
    }

    #[must_use]
    pub fn syntax_theme_name(&self) -> &'static str {
        if self.dark {
            "base16-ocean.dark"
        } else {
            "InspiredGitHub"
        }
    }
}

fn detect_light_background() -> bool {
    let Ok(value) = env::var("COLORFGBG") else {
        return false;
    };
    let Some(background) = value.split(';').next_back() else {
        return false;
    };
    let Ok(index) = background.trim().parse::<u8>() else {
        return false;
    };
    index >= 7
}

#[cfg(test)]
mod tests {
    use super::Theme;
    use crate::options::ThemeChoice;

    #[test]
    fn dark_and_light_palettes_differ() {
        let dark = Theme::dark();
        let light = Theme::light();
        assert!(dark.dark);
        assert!(!light.dark);
        assert_ne!(dark.body, light.body);
        assert_ne!(dark.heading(1), light.heading(1));
    }

    #[test]
    fn explicit_theme_choices_resolve() {
        assert!(Theme::resolve(ThemeChoice::Dark).dark);
        assert!(!Theme::resolve(ThemeChoice::Light).dark);
    }
}
