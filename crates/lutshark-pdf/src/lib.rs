// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! PDF documents, typeset in process with Typst (ADR-0012).
//!
//! The caller passes a Typst template and its data as JSON text. The
//! template reads the data with `json(bytes(sys.inputs.data))`; the data is
//! never pasted into markup, so text in it (review comments, file names,
//! code) is set as text and cannot change the layout or run Typst code.
//!
//! # Invariants
//!
//! * Nothing is read from the file system or the network: the Typst world
//!   serves the template and nothing else; every other file and every
//!   package import is refused.
//! * Only the fonts embedded in this crate are used: Roboto (Apache-2.0)
//!   for text and Go Mono (BSD-3-Clause) for code, both with the Polish
//!   letters; their licences are in `fonts/`.
//! * The PDF carries no timestamp from the clock, and `datetime.today()` is
//!   unavailable to templates: dates come from the data.

use std::sync::OnceLock;

use typst::diag::{FileError, FileResult, SourceDiagnostic};
use typst::foundations::{Bytes, Datetime, Dict, Duration, Value};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;

/// Font family for text.
pub const FONT_TEXT: &str = "Roboto";

/// Font family for code.
pub const FONT_CODE: &str = "Go Mono";

/// The embedded font files.
const FONT_FILES: [&[u8]; 6] = [
    include_bytes!("../fonts/Roboto-Regular.ttf"),
    include_bytes!("../fonts/Roboto-Bold.ttf"),
    include_bytes!("../fonts/Roboto-Italic.ttf"),
    include_bytes!("../fonts/Roboto-BoldItalic.ttf"),
    include_bytes!("../fonts/Go-Mono.ttf"),
    include_bytes!("../fonts/Go-Mono-Bold.ttf"),
];

/// Compilations a cached Typst result survives without being used.
const CACHE_AGE: usize = 10;

/// Why no PDF was made.
#[derive(Debug, thiserror::Error)]
pub enum PdfError {
    /// The template did not typeset (a bug in the template, or data it did
    /// not expect).
    #[error("typesetting failed: {0}")]
    Typeset(String),
    /// The typeset document could not be written as PDF.
    #[error("PDF export failed: {0}")]
    Export(String),
}

/// The parsed fonts, shared by all documents.
fn fonts() -> &'static (Vec<Font>, LazyHash<FontBook>) {
    static FONTS: OnceLock<(Vec<Font>, LazyHash<FontBook>)> = OnceLock::new();
    FONTS.get_or_init(|| {
        let fonts: Vec<Font> = FONT_FILES
            .iter()
            .flat_map(|data| Font::iter(Bytes::new(*data)))
            .collect();
        let book = LazyHash::new(FontBook::from_fonts(&fonts));
        (fonts, book)
    })
}

/// A Typst world with one source file and the embedded fonts.
struct Document {
    library: LazyHash<Library>,
    main: Source,
}

impl World for Document {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &fonts().1
    }

    fn main(&self) -> FileId {
        self.main.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main.id() {
            Ok(self.main.clone())
        } else {
            Err(FileError::AccessDenied)
        }
    }

    fn file(&self, _id: FileId) -> FileResult<Bytes> {
        Err(FileError::AccessDenied)
    }

    fn font(&self, index: usize) -> Option<Font> {
        fonts().0.get(index).cloned()
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None
    }
}

fn messages(diagnostics: &[SourceDiagnostic]) -> String {
    diagnostics
        .iter()
        .map(|d| d.message.to_string())
        .collect::<Vec<_>>()
        .join("; ")
}

/// Typesets `template` with `data` (JSON text, available to the template
/// as `sys.inputs.data`) and returns the PDF.
///
/// # Errors
///
/// [`PdfError`] if the template does not typeset or the PDF cannot be
/// written.
pub fn render(template: &str, data: &str) -> Result<Vec<u8>, PdfError> {
    let mut inputs = Dict::new();
    inputs.insert("data".into(), Value::Str(data.into()));
    let path = VirtualPath::new("main.typ").map_err(|e| PdfError::Typeset(format!("{e:?}")))?;
    let document = Document {
        library: LazyHash::new(Library::builder().with_inputs(inputs).build()),
        main: Source::new(
            FileId::new(RootedPath::new(VirtualRoot::Project, path)),
            template.to_owned(),
        ),
    };
    let compiled = typst::compile::<PagedDocument>(&document).output;
    let pdf = match compiled {
        Ok(doc) => typst_pdf::pdf(&doc, &typst_pdf::PdfOptions::default())
            .map_err(|e| PdfError::Export(messages(&e))),
        Err(e) => Err(PdfError::Typeset(messages(&e))),
    };
    // Typst memoises across compilations; keep the cache from growing with
    // every report a long-running server makes.
    typst::comemo::evict(CACHE_AGE);
    pdf
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEMPLATE: &str = "#let d = json(bytes(sys.inputs.data))\n\
        #set text(font: \"Roboto\")\n#show raw: set text(font: \"Go Mono\")\n\
        = #d.title\n#d.body\n\n#raw(d.code)\n";

    #[test]
    fn data_becomes_a_pdf_with_the_embedded_fonts() {
        let pdf = render(
            TEMPLATE,
            r#"{"title": "Raport", "body": "Zażółć gęślą jaźń", "code": "assign a = b;"}"#,
        )
        .unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        let has = |s: &[u8]| pdf.windows(s.len()).any(|w| w == s);
        assert!(has(b"Roboto-Regular"));
        assert!(has(b"GoMono"));
    }

    #[test]
    fn markup_in_the_data_is_text() {
        // Evaluated as markup, the panic would stop the compilation.
        let pdf = render(
            TEMPLATE,
            r##"{"title": "#panic(\"title\")", "body": "#panic(\"body\") *x* $y$ ] [", "code": "#panic(\"code\")"}"##,
        );
        assert!(pdf.is_ok(), "{pdf:?}");
    }

    #[test]
    fn templates_cannot_read_files_or_import_packages() {
        for t in [
            "#read(\"/etc/passwd\")",
            "#read(\"main.typ\")",
            "#image(\"x.png\")",
            "#import \"@preview/example:0.1.0\": *",
            "#datetime.today().display()",
        ] {
            assert!(matches!(render(t, "{}"), Err(PdfError::Typeset(_))), "{t}");
        }
    }
}
