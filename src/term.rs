use std::io::{self, IsTerminal};

use anyhow::{Context, Result};
use crossterm::{
    cursor,
    event::{DisableMouseCapture, EnableMouseCapture},
    style::Print,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};

/// Enters the alternate screen and restores the terminal on drop.
pub struct TerminalGuard {
    active: bool,
}

impl TerminalGuard {
    pub fn enter() -> Result<Self> {
        terminal::enable_raw_mode().context("failed to enable raw mode")?;
        let guard = Self { active: true };
        crossterm::execute!(
            io::stdout(),
            EnterAlternateScreen,
            cursor::Hide,
            EnableMouseCapture
        )
        .context("failed to enter the alternate screen")?;
        Ok(guard)
    }

    pub fn restore(&mut self) {
        if self.active {
            best_effort_restore();
            self.active = false;
        }
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        self.restore();
    }
}

/// Restore the terminal without assuming it is currently in the alternate screen.
pub fn best_effort_restore() {
    if io::stdout().is_terminal() {
        let _ = crossterm::execute!(io::stdout(), Print(crate::kitty::encode::delete_all()));
    }
    let _ = crossterm::execute!(
        io::stdout(),
        DisableMouseCapture,
        LeaveAlternateScreen,
        cursor::Show
    );
    let _ = terminal::disable_raw_mode();
}

/// Restore the terminal before propagating a panic.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        best_effort_restore();
        previous(info);
    }));
}
