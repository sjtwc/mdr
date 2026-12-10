use clap::ValueEnum;
use serde::{Deserialize, Serialize};

/// Theme selection for the renderer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    Auto,
    Light,
    Dark,
}

/// Mermaid rendering policy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MermaidMode {
    #[default]
    Auto,
    On,
    Off,
}

/// OSC 66 text-sizing policy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TextSizingMode {
    #[default]
    Auto,
    On,
    Off,
}

/// Sidebar visibility policy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SidebarMode {
    #[default]
    Auto,
    On,
    Off,
}
