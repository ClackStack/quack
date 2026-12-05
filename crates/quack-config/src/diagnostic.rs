use std::ops::Range;
use std::path::{Path, PathBuf};

/// A problem in one config file, with the offending span when available.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct FileDiagnostic {
    pub message: String,
    pub path: PathBuf,
    span: Option<LocatedSpan>,
    pub help: Option<String>,
}

#[derive(Debug, Clone)]
struct LocatedSpan {
    bytes: Range<usize>,
    line: usize,
    column: usize,
}

impl FileDiagnostic {
    pub fn new(
        path: &Path,
        text: &str,
        message: impl Into<String>,
        span: Option<Range<usize>>,
    ) -> Self {
        let span = span.map(|bytes| {
            let before = &text[..text.floor_char_boundary(bytes.start)];
            LocatedSpan {
                bytes,
                line: before.matches('\n').count() + 1,
                column: before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1,
            }
        });
        Self {
            message: message.into(),
            path: path.to_path_buf(),
            span,
            help: None,
        }
    }

    pub fn from_toml(path: &Path, text: &str, err: &toml::de::Error) -> Self {
        Self::new(path, text, err.message().trim(), err.span())
    }

    pub fn io(path: &Path, err: &std::io::Error) -> Self {
        Self::new(path, "", format!("cannot read file: {err}"), None)
    }

    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// The byte range in the original config text.
    pub fn span(&self) -> Option<Range<usize>> {
        self.span.as_ref().map(|s| s.bytes.clone())
    }

    /// `path:line:col`, without the message.
    pub fn location(&self) -> String {
        let path = self.path.display();
        match &self.span {
            Some(s) => format!("{path}:{}:{}", s.line, s.column),
            None => path.to_string(),
        }
    }

    /// `path:line:col: message`, for the startup panel and logs.
    pub fn one_line(&self) -> String {
        format!("{}: {}", self.location(), self.message)
    }
}

/// Read a UTF-8 config file, stripping a BOM (Notepad adds one).
pub(crate) fn read_text(path: &Path) -> std::io::Result<String> {
    let text = std::fs::read_to_string(path)?;
    Ok(match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_owned(),
        None => text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn span_uses_bytes_but_location_counts_characters() {
        let d = FileDiagnostic::new(
            Path::new("config.toml"),
            "x\r\né?",
            "invalid value",
            Some(5..6),
        )
        .with_help("check the value");
        assert_eq!(d.span(), Some(5..6));
        assert_eq!(d.one_line(), "config.toml:2:2: invalid value");
        assert_eq!(d.to_string(), "invalid value");
        assert_eq!(d.help.as_deref(), Some("check the value"));
    }
}
