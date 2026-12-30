//! Stylesheet wrapper supporting static compile-time sheets and opt-in `hot-reload`.

use crate::dom::PseudoState;
use pipit_css::{CompoundSelector, CssError, ElementView, Stylesheet, parse_stylesheet};
#[cfg(feature = "hot-reload")]
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
#[cfg(feature = "hot-reload")]
use std::time::SystemTime;

/// Identifier of an attached stylesheet inside a [`Document`](crate::dom::Document).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SheetId(pub usize);

/// A lazily parsed static or runtime stylesheet with optional disk source path for hot-reload.
pub struct Sheet {
    source_name: &'static str,
    source_css: &'static str,
    disk_path: Option<&'static str>,
    parsed: OnceLock<Arc<Stylesheet>>,
}

impl Sheet {
    /// Construct a compile-time validated stylesheet suitable for `static` storage.
    pub const fn from_static(
        source_name: &'static str,
        source_css: &'static str,
        disk_path: Option<&'static str>,
    ) -> Self {
        Self {
            source_name,
            source_css,
            disk_path,
            parsed: OnceLock::new(),
        }
    }

    pub fn source_name(&self) -> &'static str {
        self.source_name
    }

    pub fn source_css(&self) -> &'static str {
        self.source_css
    }

    pub fn disk_path(&self) -> Option<&'static str> {
        self.disk_path
    }

    pub fn stylesheet(&self) -> Arc<Stylesheet> {
        self.parsed
            .get_or_init(|| {
                Arc::new(
                    parse_stylesheet(self.source_css, self.source_name)
                        .expect("static Sheet must be validated at compile time"),
                )
            })
            .clone()
    }
}

/// Live stylesheet slot stored inside a [`Document`](crate::dom::Document), supporting hot-reload.
#[derive(Clone, Debug)]
pub(in crate::dom) struct LiveSheet {
    pub source_name: String,
    pub static_css: Option<&'static str>,
    pub stylesheet: Arc<Stylesheet>,
    dependencies: Vec<(CompoundSelector, PseudoState)>,
    #[cfg(feature = "hot-reload")]
    pub source_path: Option<PathBuf>,
    #[cfg(feature = "hot-reload")]
    pub last_modified: Option<SystemTime>,
    #[cfg(feature = "hot-reload")]
    pub last_source: Option<String>,
    #[cfg(feature = "hot-reload")]
    pub last_error: Option<CssError>,
}

impl LiveSheet {
    // Include ancestor compounds as well as subjects: `section:hover > span`
    // can change a child even when the section itself has no matching rule.
    fn dependencies(sheet: &Stylesheet) -> Vec<(CompoundSelector, PseudoState)> {
        sheet
            .rules
            .iter()
            .flat_map(|rule| &rule.selectors.0)
            .flat_map(|selector| &selector.parts)
            .filter_map(|part| {
                let mut mask = PseudoState::NONE;
                for &pseudo in &part.pseudos {
                    mask.set(PseudoState::flag(pseudo), true);
                }
                if mask == PseudoState::NONE {
                    return None;
                }
                let mut predicate = part.clone();
                predicate
                    .pseudos
                    .retain(|&p| PseudoState::flag(p) == PseudoState::NONE);
                Some((predicate, mask))
            })
            .collect()
    }

    pub(in crate::dom) fn add_dependencies(&self, el: &impl ElementView, mask: &mut PseudoState) {
        for (part, flags) in &self.dependencies {
            if part.matches(el) {
                mask.set(*flags, true);
            }
        }
    }

    pub fn from_static_sheet(sheet: &Sheet) -> Self {
        let stylesheet = sheet.stylesheet();
        Self {
            source_name: sheet.source_name().to_owned(),
            static_css: Some(sheet.source_css()),
            dependencies: Self::dependencies(&stylesheet),
            stylesheet,
            #[cfg(feature = "hot-reload")]
            source_path: sheet.disk_path().map(PathBuf::from),
            #[cfg(feature = "hot-reload")]
            last_modified: None,
            // Compare disk edits against the CSS actually applied at mount time.
            #[cfg(feature = "hot-reload")]
            last_source: Some(sheet.source_css().to_owned()),
            #[cfg(feature = "hot-reload")]
            last_error: None,
        }
    }

    pub fn from_css(source_name: impl Into<String>, css: &str) -> Result<Self, CssError> {
        let name = source_name.into();
        let stylesheet = Arc::new(parse_stylesheet(css, &name)?);
        Ok(Self {
            source_name: name,
            static_css: None,
            dependencies: Self::dependencies(&stylesheet),
            stylesheet,
            #[cfg(feature = "hot-reload")]
            source_path: None,
            #[cfg(feature = "hot-reload")]
            last_modified: None,
            #[cfg(feature = "hot-reload")]
            last_source: Some(css.to_owned()),
            #[cfg(feature = "hot-reload")]
            last_error: None,
        })
    }

    #[cfg(feature = "hot-reload")]
    pub fn with_source_path(mut self, path: impl AsRef<Path>) -> Self {
        let path_buf = path.as_ref().to_path_buf();
        self.last_modified = std::fs::metadata(&path_buf)
            .ok()
            .and_then(|m| m.modified().ok());
        self.source_path = Some(path_buf);
        self
    }

    pub fn reload_css(&mut self, css: &str) -> Result<(), CssError> {
        let parsed = parse_stylesheet(css, &self.source_name)?;
        self.dependencies = Self::dependencies(&parsed);
        self.stylesheet = Arc::new(parsed);
        #[cfg(feature = "hot-reload")]
        {
            self.last_source = Some(css.to_owned());
            self.last_error = None;
        }
        Ok(())
    }

    /// Check `mtime` and source contents on disk and reload if modified.
    /// On CSS syntax error, keeps the previous valid stylesheet intact, persists `last_error`
    /// until the next successful reload, and returns `Err` only on the poll that saw the edit.
    #[cfg(feature = "hot-reload")]
    pub fn poll_disk(&mut self) -> Result<bool, CssError> {
        let Some(path) = &self.source_path else {
            return Ok(false);
        };
        let Ok(meta) = std::fs::metadata(path) else {
            return Ok(false);
        };
        let mtime = meta.modified().ok();
        let Ok(contents) = std::fs::read_to_string(path) else {
            return Ok(false);
        };
        let mtime_unchanged = mtime.is_some() && self.last_modified == mtime;
        let content_unchanged = self.last_source.as_deref() == Some(contents.as_str());
        if mtime_unchanged && content_unchanged {
            return Ok(false);
        }
        self.last_modified = mtime;
        if content_unchanged {
            return Ok(false);
        }
        match self.reload_css(&contents) {
            Ok(()) => Ok(true),
            Err(err) => {
                self.last_source = Some(contents);
                self.last_error = Some(err.clone());
                Err(err)
            }
        }
    }
}
