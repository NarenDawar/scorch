use std::io::IsTerminal;

use ariadne::{Config, Label, Report, ReportKind, sources};

use crate::span::{SourceMap, Span};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: &'static str,
    pub message: String,
    pub primary: Span,
    pub labels: Vec<(Span, String)>,
    pub notes: Vec<String>,
    pub help: Option<String>,
}

impl Diagnostic {
    pub fn new(code: &'static str, message: impl Into<String>, primary: Span) -> Self {
        Self {
            code,
            message: message.into(),
            primary,
            labels: Vec::new(),
            notes: Vec::new(),
            help: None,
        }
    }

    pub fn with_label(mut self, span: Span, message: impl Into<String>) -> Self {
        self.labels.push((span, message.into()));
        self
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }
}

pub fn render(diags: &[Diagnostic], map: &SourceMap) -> String {
    let color = std::io::stdout().is_terminal();
    let config = Config::default().with_color(color);
    let mut cache = sources(
        map.files()
            .map(|(_, path, text)| (path.display().to_string(), text.to_owned())),
    );
    let mut out = Vec::new();
    for diag in diags {
        let id = map.path(diag.primary.file).display().to_string();
        let range = diag.primary.start as usize..diag.primary.end as usize;
        let mut report = Report::build(ReportKind::Error, id.clone(), diag.primary.start as usize)
            .with_code(diag.code)
            .with_message(&diag.message)
            .with_config(config);
        for (label_span, label_text) in &diag.labels {
            let label_id = map.path(label_span.file).display().to_string();
            report = report.with_label(
                Label::new((label_id, label_span.start as usize..label_span.end as usize))
                    .with_message(label_text),
            );
        }
        if let Some(help) = &diag.help {
            report = report.with_help(help.as_str());
        }
        for note in &diag.notes {
            report = report.with_note(note.as_str());
        }
        report
            .with_label(Label::new((id, range)).with_message(&diag.message))
            .finish()
            .write(&mut cache, &mut out)
            .expect("writing diagnostics to a Vec cannot fail");
    }
    String::from_utf8(out).expect("ariadne emits UTF-8")
}
