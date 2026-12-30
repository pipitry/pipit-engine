//! Unified theme token contract (`CONTRACT`) and [`ThemePack`] validation.

use crate::dom::{Document, Sheet};
use pipit_css::{CssError, SourceLoc, Stylesheet, parse_stylesheet};
use std::fmt;

/// Category of a required theme CSS custom property in [`CONTRACT`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThemeTokenKind {
    Color,
    Font,
    Radius,
    Spacing,
    Duration,
}

/// Declarative specification of one required design token in [`CONTRACT`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemeTokenSpec {
    pub name: &'static str,
    pub kind: ThemeTokenKind,
    pub description: &'static str,
}

/// Complete list of design tokens every compliant [`ThemePack`] must define in `:root`.
pub const CONTRACT: &[ThemeTokenSpec] = &[
    // Colors
    ThemeTokenSpec {
        name: "--kit-bg",
        kind: ThemeTokenKind::Color,
        description: "Primary page canvas background color",
    },
    ThemeTokenSpec {
        name: "--kit-surface",
        kind: ThemeTokenKind::Color,
        description: "Elevated panel or card surface color",
    },
    ThemeTokenSpec {
        name: "--kit-surface-alt",
        kind: ThemeTokenKind::Color,
        description: "Secondary or recessed surface color",
    },
    ThemeTokenSpec {
        name: "--kit-border",
        kind: ThemeTokenKind::Color,
        description: "Default hairline or panel border color",
    },
    ThemeTokenSpec {
        name: "--kit-ink",
        kind: ThemeTokenKind::Color,
        description: "Primary foreground text color",
    },
    ThemeTokenSpec {
        name: "--kit-ink-muted",
        kind: ThemeTokenKind::Color,
        description: "Secondary muted text color",
    },
    ThemeTokenSpec {
        name: "--kit-accent",
        kind: ThemeTokenKind::Color,
        description: "Primary interactive accent color",
    },
    ThemeTokenSpec {
        name: "--kit-accent-hover",
        kind: ThemeTokenKind::Color,
        description: "Hovered interactive accent color",
    },
    ThemeTokenSpec {
        name: "--kit-accent-active",
        kind: ThemeTokenKind::Color,
        description: "Pressed interactive accent color",
    },
    ThemeTokenSpec {
        name: "--kit-accent-ink",
        kind: ThemeTokenKind::Color,
        description: "Foreground ink on accent surfaces",
    },
    ThemeTokenSpec {
        name: "--kit-danger",
        kind: ThemeTokenKind::Color,
        description: "Destructive action or error accent color",
    },
    ThemeTokenSpec {
        name: "--kit-danger-hover",
        kind: ThemeTokenKind::Color,
        description: "Hovered destructive action color",
    },
    ThemeTokenSpec {
        name: "--kit-danger-ink",
        kind: ThemeTokenKind::Color,
        description: "Foreground ink on danger surfaces",
    },
    ThemeTokenSpec {
        name: "--kit-focus-ring",
        kind: ThemeTokenKind::Color,
        description: "Keyboard focus-visible outline color",
    },
    ThemeTokenSpec {
        name: "--kit-backdrop",
        kind: ThemeTokenKind::Color,
        description: "Modal scrim backdrop color",
    },
    // Fonts
    ThemeTokenSpec {
        name: "--kit-font-display",
        kind: ThemeTokenKind::Font,
        description: "Display and heading font family",
    },
    ThemeTokenSpec {
        name: "--kit-font-body",
        kind: ThemeTokenKind::Font,
        description: "Body and control label font family",
    },
    // Radii
    ThemeTokenSpec {
        name: "--kit-radius-sm",
        kind: ThemeTokenKind::Radius,
        description: "Small control border radius",
    },
    ThemeTokenSpec {
        name: "--kit-radius-md",
        kind: ThemeTokenKind::Radius,
        description: "Standard button and card border radius",
    },
    ThemeTokenSpec {
        name: "--kit-radius-lg",
        kind: ThemeTokenKind::Radius,
        description: "Modal and panel border radius",
    },
    // Spacing
    ThemeTokenSpec {
        name: "--kit-space-xs",
        kind: ThemeTokenKind::Spacing,
        description: "Extra-small spacing step",
    },
    ThemeTokenSpec {
        name: "--kit-space-sm",
        kind: ThemeTokenKind::Spacing,
        description: "Small spacing step",
    },
    ThemeTokenSpec {
        name: "--kit-space-md",
        kind: ThemeTokenKind::Spacing,
        description: "Medium spacing step",
    },
    ThemeTokenSpec {
        name: "--kit-space-lg",
        kind: ThemeTokenKind::Spacing,
        description: "Large spacing step",
    },
    // Motion durations
    ThemeTokenSpec {
        name: "--kit-duration-fast",
        kind: ThemeTokenKind::Duration,
        description: "Fast micro-interaction transition duration",
    },
    ThemeTokenSpec {
        name: "--kit-duration-normal",
        kind: ThemeTokenKind::Duration,
        description: "Standard panel or focus transition duration",
    },
    ThemeTokenSpec {
        name: "--kit-duration-slow",
        kind: ThemeTokenKind::Duration,
        description: "Modal or screen reveal duration",
    },
];

/// A named CSS token pack conforming to [`CONTRACT`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemePack {
    pub name: &'static str,
    pub css: &'static str,
}

impl ThemePack {
    pub const fn new(name: &'static str, css: &'static str) -> Self {
        Self { name, css }
    }

    pub fn validate(&self) -> Result<Stylesheet, ThemeContractError> {
        validate_theme_pack(self)
    }
}

/// Validation failure returned when a [`ThemePack`] fails CSS parsing or misses required tokens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeContractError {
    ParseError(CssError),
    MissingTokens {
        theme: String,
        missing: Vec<&'static str>,
    },
}

impl fmt::Display for ThemeContractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ParseError(err) => write!(f, "theme CSS parse error: {err}"),
            Self::MissingTokens { theme, missing } => {
                write!(
                    f,
                    "theme '{theme}' is missing {} required CONTRACT tokens: {}",
                    missing.len(),
                    missing.join(", ")
                )
            }
        }
    }
}

impl std::error::Error for ThemeContractError {}

const fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if needle.len() > haystack.len() {
        return false;
    }
    let mut i = 0;
    while i + needle.len() <= haystack.len() {
        let mut j = 0;
        let mut matched = true;
        while j < needle.len() {
            if haystack[i + j] != needle[j] {
                matched = false;
                break;
            }
            j += 1;
        }
        if matched {
            return true;
        }
        i += 1;
    }
    false
}

/// Compile-time check asserting that every [`CONTRACT`] token name appears in `css`.
/// Pair with [`validate_theme_pack`] in unit tests for full CSS AST & `:root` validation.
pub const fn assert_contract_tokens_present(css: &'static str) {
    let bytes = css.as_bytes();
    let mut idx = 0;
    while idx < CONTRACT.len() {
        if !contains_bytes(bytes, CONTRACT[idx].name.as_bytes()) {
            panic!("ThemePack CSS is missing a required pipit_ui::kit::CONTRACT token");
        }
        idx += 1;
    }
}

/// Parse `pack.css` with `pipit-css` and verify every [`CONTRACT`] token is declared in `:root`.
pub fn validate_theme_pack(pack: &ThemePack) -> Result<Stylesheet, ThemeContractError> {
    let sheet = parse_stylesheet(pack.css, pack.name).map_err(ThemeContractError::ParseError)?;
    validate_stylesheet(pack.name, &sheet)?;
    Ok(sheet)
}

fn valid_token(kind: ThemeTokenKind, raw: &str, loc: &SourceLoc) -> bool {
    let raw = raw.trim();
    match kind {
        ThemeTokenKind::Color => pipit_css::color::parse_color(raw, loc).is_ok(),
        ThemeTokenKind::Duration => {
            pipit_css::value::parse_duration_ms(raw, loc).is_ok_and(|ms| ms.is_finite() && ms >= 0.)
        }
        ThemeTokenKind::Spacing | ThemeTokenKind::Radius => {
            pipit_css::value::parse_length(raw, loc).is_ok_and(|v| {
                v.unit != pipit_css::LengthUnit::Fr && v.value.is_finite() && v.value >= 0.
            })
        }
        ThemeTokenKind::Font => {
            let family = raw.trim_matches(['\'', '"']).trim();
            !family.is_empty()
                && (family != raw
                    || family.starts_with(|ch: char| ch.is_alphabetic())
                        && family
                            .chars()
                            .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | ' ')))
        }
    }
}

/// Check the effective default-root tokens after cascade and variable expansion.
pub fn validate_stylesheet(theme_name: &str, sheet: &Stylesheet) -> Result<(), ThemeContractError> {
    let root = Document::default_root_style(sheet);
    let loc = SourceLoc::new(theme_name, 1, 1);
    let missing: Vec<&'static str> = CONTRACT
        .iter()
        .filter(|spec| {
            !root
                .custom_vars
                .get(spec.name)
                .is_some_and(|raw| valid_token(spec.kind, raw, &loc))
        })
        .map(|spec| spec.name)
        .collect();
    if !missing.is_empty() {
        return Err(ThemeContractError::MissingTokens {
            theme: theme_name.to_owned(),
            missing,
        });
    }
    Ok(())
}

/// Default built-in `pipit_ui::kit` theme pack and widget base styles.
pub const DEFAULT_THEME_CSS: &str = r#"
:root {
    --kit-bg: #121724;
    --kit-surface: #1d263b;
    --kit-surface-alt: #283552;
    --kit-border: #3d4f73;
    --kit-ink: #f4f7fc;
    --kit-ink-muted: #a9b8d4;
    --kit-accent: #ffd665;
    --kit-accent-hover: #ffe697;
    --kit-accent-active: #eab73c;
    --kit-accent-ink: #1a1f2c;
    --kit-danger: #d94a4a;
    --kit-danger-hover: #ee6262;
    --kit-danger-ink: #ffffff;
    --kit-focus-ring: #6cf2ff;
    --kit-backdrop: rgba(8, 12, 22, 0.65);
    --kit-font-display: "default";
    --kit-font-body: "default";
    --kit-radius-sm: 6px;
    --kit-radius-md: 10px;
    --kit-radius-lg: 16px;
    --kit-space-xs: 4px;
    --kit-space-sm: 8px;
    --kit-space-md: 16px;
    --kit-space-lg: 24px;
    --kit-duration-fast: 100ms;
    --kit-duration-normal: 180ms;
    --kit-duration-slow: 280ms;
}

.kit-button {
    display: flex;
    flex-direction: row;
    align-items: center;
    justify-content: center;
    gap: var(--kit-space-sm);
    padding: var(--kit-space-sm) var(--kit-space-md);
    border-radius: var(--kit-radius-md);
    background-color: var(--kit-surface-alt);
    color: var(--kit-ink);
    cursor: pointer;
}
.kit-button--primary {
    background-color: var(--kit-accent);
    color: var(--kit-accent-ink);
}
.kit-button--primary:hover { background-color: var(--kit-accent-hover); }
.kit-button--primary:active { background-color: var(--kit-accent-active); }
.kit-button--secondary {
    background-color: var(--kit-surface);
    border: 2px solid var(--kit-border);
    color: var(--kit-ink);
}
.kit-button--ghost {
    background-color: transparent;
    color: var(--kit-ink);
}
.kit-button--danger {
    background-color: var(--kit-danger);
    color: var(--kit-danger-ink);
}
.kit-button--danger:hover { background-color: var(--kit-danger-hover); }
.kit-button:disabled { opacity: 0.45; cursor: default; }
.kit-button:focus-visible { outline: 3px solid var(--kit-focus-ring); outline-offset: 2px; }

.kit-modal-backdrop {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    background-color: var(--kit-backdrop);
    z-index: 100;
}
.kit-modal-backdrop.is-closed { display: none; }
.kit-modal-dialog {
    display: flex;
    flex-direction: column;
    gap: var(--kit-space-md);
    padding: var(--kit-space-lg);
    border-radius: var(--kit-radius-lg);
    background-color: var(--kit-surface);
    border: 2px solid var(--kit-border);
}

.kit-slider {
    display: flex;
    align-items: center;
    height: 32px;
    width: 100%;
    cursor: pointer;
}
.kit-slider-track {
    position: relative;
    width: 100%;
    height: 8px;
    border-radius: var(--kit-radius-sm);
    background-color: var(--kit-surface-alt);
}
.kit-slider-fill {
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    border-radius: var(--kit-radius-sm);
    background-color: var(--kit-accent);
}
.kit-slider-thumb {
    position: absolute;
    top: -6px;
    width: 20px;
    height: 20px;
    border-radius: 10px;
    background-color: var(--kit-ink);
}

.kit-tabs {
    display: flex;
    flex-direction: row;
    gap: var(--kit-space-sm);
}
.kit-tab {
    padding: var(--kit-space-sm) var(--kit-space-md);
    border-radius: var(--kit-radius-md);
    background-color: var(--kit-surface);
    color: var(--kit-ink-muted);
    cursor: pointer;
}
.kit-tab.is-active {
    background-color: var(--kit-accent);
    color: var(--kit-accent-ink);
}
.kit-tab:focus-visible { outline: 3px solid var(--kit-focus-ring); outline-offset: 2px; }

.kit-scroll-root {
    position: relative;
    display: flex;
    flex-direction: row;
    overflow: hidden;
}
.kit-scroll-viewport {
    flex-grow: 1;
    overflow-y: scroll;
    overflow-x: hidden;
    display: flex;
    flex-direction: column;
}
.kit-scroll-content {
    display: flex;
    flex-direction: column;
    width: 100%;
}
.kit-scrollbar-track {
    position: relative;
    width: 8px;
    height: 100%;
    background-color: var(--kit-surface-alt);
    border-radius: var(--kit-radius-sm);
}
.kit-scrollbar-thumb {
    position: absolute;
    left: 0;
    right: 0;
    border-radius: var(--kit-radius-sm);
    background-color: var(--kit-accent);
}
"#;

const _: () = assert_contract_tokens_present(DEFAULT_THEME_CSS);

/// Default built-in [`ThemePack`].
pub const DEFAULT_THEME: ThemePack = ThemePack::new("pipit-ui/kit/default.css", DEFAULT_THEME_CSS);

/// Static [`Sheet`] backed by [`DEFAULT_THEME_CSS`].
pub static DEFAULT_THEME_SHEET: Sheet =
    Sheet::from_static("pipit-ui/kit/default.css", DEFAULT_THEME_CSS, None);
