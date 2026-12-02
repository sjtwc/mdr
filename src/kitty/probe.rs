use std::env;

/// Graphics capabilities inferred from the terminal environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub graphics: bool,
    pub tmux: bool,
}

/// Detect Kitty graphics support.
///
/// Kitty and Ghostty both expose reliable environment markers. We deliberately
/// avoid an active terminal query here: the fast path stays synchronous and
/// safe for tests and redirected output. Unknown terminals fall back to text.
#[must_use]
pub fn detect() -> Capabilities {
    let tmux = env::var_os("TMUX").is_some() || env::var_os("STY").is_some();
    let graphics = if tmux {
        false
    } else if let Some(value) = env::var_os("MDR_GRAPHICS") {
        env_flag(&value.to_string_lossy())
    } else {
        kitty_or_ghostty()
    };

    Capabilities { graphics, tmux }
}

fn kitty_or_ghostty() -> bool {
    if env::var_os("KITTY_WINDOW_ID").is_some() {
        return true;
    }
    let term = env::var("TERM").unwrap_or_default().to_ascii_lowercase();
    let program = env::var("TERM_PROGRAM")
        .unwrap_or_default()
        .to_ascii_lowercase();
    term.contains("kitty") || term.contains("ghostty") || program == "kitty" || program == "ghostty"
}

fn env_flag(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "on" | "true" | "yes"
    )
}

#[cfg(test)]
mod tests {
    use super::env_flag;

    #[test]
    fn graphics_environment_flags_parse() {
        for value in ["1", "on", "true", "yes", "ON"] {
            assert!(env_flag(value));
        }
        for value in ["0", "off", "false", "no", ""] {
            assert!(!env_flag(value));
        }
    }
}
