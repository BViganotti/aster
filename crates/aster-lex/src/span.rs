//! Source locations and diagnostic rendering.

/// A half-open byte range in a source file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub const fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }

    pub fn is_empty(self) -> bool {
        self.start == self.end
    }

    pub fn len(self) -> u32 {
        self.end.saturating_sub(self.start)
    }

    pub fn join(self, other: Span) -> Span {
        Span {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }

    pub fn contains(self, offset: u32) -> bool {
        self.start <= offset && offset < self.end
    }
}

impl std::fmt::Display for Span {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}..{}", self.start, self.end)
    }
}

/// A source file text plus its name. The source map computes line and column
/// numbers lazily and never assumes UTF-8 boundaries when rendering a span.
#[derive(Clone, Debug)]
pub struct SourceFile {
    pub name: String,
    pub text: String,
}

impl SourceFile {
    pub fn new(name: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            text: text.into(),
        }
    }

    /// One-based line and column for a byte offset.
    pub fn line_col(&self, offset: u32) -> (u32, u32) {
        let mut line = 1;
        let mut col = 1;
        let limit = (offset as usize).min(self.text.len());
        for (idx, ch) in self.text.char_indices() {
            if idx >= limit {
                break;
            }
            if ch == '\n' {
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
        }
        (line, col)
    }

    /// The full source line containing `offset`, without its terminator.
    pub fn line_text(&self, offset: u32) -> &str {
        let limit = (offset as usize).min(self.text.len());
        let start = self.text[..limit].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[start..]
            .find('\n')
            .map_or(self.text.len(), |i| start + i);
        &self.text[start..end]
    }

    pub fn render_span(&self, span: Span) -> String {
        let (line, col) = self.line_col(span.start);
        let text = self.line_text(span.start);
        let width = span.end.saturating_sub(span.start).max(1) as usize;
        let caret_pad = " ".repeat(col.saturating_sub(1) as usize);
        let carets = "^".repeat(width.min(text.len().max(1)));
        format!(
            " --> {}:{}:{}\n  |\n{} | {}\n  | {}{}",
            self.name, line, col, line, text, caret_pad, carets
        )
    }
}

/// A compiler diagnostic with an optional span and optional note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub message: String,
    pub span: Option<Span>,
    pub note: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

impl Diagnostic {
    pub fn error(message: impl Into<String>, span: impl Into<Option<Span>>) -> Self {
        Self {
            severity: Severity::Error,
            message: message.into(),
            span: span.into(),
            note: None,
        }
    }

    pub fn warning(message: impl Into<String>, span: impl Into<Option<Span>>) -> Self {
        Self {
            severity: Severity::Warning,
            message: message.into(),
            span: span.into(),
            note: None,
        }
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    pub fn render(&self, file: &SourceFile) -> String {
        let label = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        let mut out = format!("{label}: {}", self.message);
        if let Some(span) = self.span {
            out.push('\n');
            out.push_str(&file.render_span(span));
        }
        if let Some(note) = &self.note {
            out.push_str("\nnote: ");
            out.push_str(note);
        }
        out
    }
}

/// Hard limit shared by the front end. Sources larger than this are rejected
/// before lexing so memory use stays bounded.
pub const MAX_SOURCE_BYTES: usize = 1_048_576;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_columns_are_one_based() {
        let f = SourceFile::new("t.aster", "a\nbc\ndef");
        assert_eq!(f.line_col(0), (1, 1));
        assert_eq!(f.line_col(2), (2, 1));
        assert_eq!(f.line_col(3), (2, 2));
        assert_eq!(f.line_col(5), (3, 1));
        assert_eq!(f.line_text(3), "bc");
    }

    #[test]
    fn span_join_and_contains() {
        let a = Span::new(2, 5);
        let b = Span::new(4, 9);
        assert_eq!(a.join(b), Span::new(2, 9));
        assert!(a.contains(2));
        assert!(!a.contains(5));
    }
}
