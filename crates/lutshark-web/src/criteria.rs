// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Catalogues of evaluation criteria (Common Criteria assurance components
//! and others) that findings are tagged with.
//!
//! A catalogue is data, not code: a TOML file with a key, a name, a version
//! and families of components (id, title, optional description). CC 3.1 R5
//! and CC:2022 are built in (`catalogues/` next to this crate's sources);
//! administrators add their own, for example the components of a
//! certification body, as `*.toml` files in `[review] catalogue_dir`.
//!
//! # Invariants
//!
//! * Keys are unique across all loaded catalogues, and component and
//!   family ids are unique within a catalogue; a file that breaks this is
//!   refused at start, with its name, instead of being half used.
//! * Findings store the catalogue name, version, component id and title
//!   they were tagged with, so editing or removing a catalogue never
//!   changes what was recorded.

use std::path::{Path, PathBuf};

use lutshark_store::review::ComponentRef;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The built-in catalogues, in display order.
const BUILT_IN: &[(&str, &str)] = &[
    ("cc-3.1r5.toml", include_str!("../catalogues/cc-3.1r5.toml")),
    ("cc-2022.toml", include_str!("../catalogues/cc-2022.toml")),
];

/// Longest catalogue file accepted from the catalogue directory.
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// A catalogue that cannot be used.
#[derive(Debug, Error)]
pub enum CatalogueError {
    /// A file or the directory could not be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// The file or directory.
        path: PathBuf,
        /// The I/O error.
        source: std::io::Error,
    },
    /// A file is not a valid catalogue.
    #[error("invalid catalogue {file}: {reason}")]
    Invalid {
        /// File name.
        file: String,
        /// What is wrong.
        reason: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileFormat {
    key: String,
    name: String,
    version: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    family: Vec<FamilyFormat>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FamilyFormat {
    id: String,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    components: Vec<ComponentFormat>,
}

/// `["ID", "Title"]` or `{ id = "ID", title = "Title", description = "…" }`.
#[derive(Deserialize)]
#[serde(untagged)]
enum ComponentFormat {
    Pair(String, String),
    Full {
        id: String,
        title: String,
        #[serde(default)]
        description: String,
    },
}

/// Where a catalogue comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Shipped with lutshark.
    BuiltIn,
    /// A file of the catalogue directory.
    File(PathBuf),
}

/// One component.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Component {
    /// Id, e.g. `ADV_ARC.1`.
    pub id: String,
    /// Title.
    pub title: String,
    /// Description; may be empty.
    pub description: String,
}

/// A family of components.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Family {
    /// Id, e.g. `ADV_ARC`.
    pub id: String,
    /// Title.
    pub title: String,
    /// Description; may be empty.
    pub description: String,
    /// Components in catalogue order.
    pub components: Vec<Component>,
}

/// A catalogue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Catalogue {
    /// Short unique key (letters, digits, `.`, `_`, `-`).
    pub key: String,
    /// Name shown and recorded in findings, e.g. `CC 3.1 R5`.
    pub name: String,
    /// Version recorded in findings.
    pub version: String,
    /// The document the catalogue is taken from.
    pub source: String,
    /// A remark shown with the catalogue (for example what still needs
    /// checking).
    pub note: Option<String>,
    /// Families in catalogue order.
    pub families: Vec<Family>,
    /// Built in or from a file.
    pub origin: Origin,
}

impl Catalogue {
    /// The component with `id`, and its family.
    #[must_use]
    pub fn component(&self, id: &str) -> Option<(&Family, &Component)> {
        self.families
            .iter()
            .find_map(|f| f.components.iter().find(|c| c.id == id).map(|c| (f, c)))
    }

    /// The reference a finding stores for component `c`.
    #[must_use]
    pub fn reference(&self, c: &Component) -> ComponentRef {
        ComponentRef {
            catalogue: self.name.clone(),
            version: self.version.clone(),
            id: c.id.clone(),
            title: c.title.clone(),
        }
    }

    /// Whether a stored reference names a component of this catalogue.
    #[must_use]
    pub fn contains(&self, r: &ComponentRef) -> bool {
        r.catalogue == self.name && r.version == self.version && self.component(&r.id).is_some()
    }

    /// Number of components.
    #[must_use]
    pub fn len(&self) -> usize {
        self.families.iter().map(|f| f.components.len()).sum()
    }

    /// Whether the catalogue has no components.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn invalid(file: &str, reason: impl Into<String>) -> CatalogueError {
    CatalogueError::Invalid {
        file: file.to_owned(),
        reason: reason.into(),
    }
}

fn parse(file: &str, text: &str, origin: Origin) -> Result<Catalogue, CatalogueError> {
    let f: FileFormat = toml::from_str(text).map_err(|e| invalid(file, e.to_string()))?;
    if f.key.is_empty()
        || f.key.len() > 64
        || !f
            .key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(invalid(
            file,
            "key must be 1 to 64 letters, digits, '.', '_' or '-'",
        ));
    }
    for (what, v) in [("name", &f.name), ("version", &f.version)] {
        if v.trim().is_empty() || v.len() > 128 {
            return Err(invalid(file, format!("{what} must be 1 to 128 bytes")));
        }
    }
    let mut families = Vec::with_capacity(f.family.len());
    let mut ids = std::collections::BTreeSet::new();
    for fam in f.family {
        if fam.id.trim().is_empty() || !ids.insert(format!("family {}", fam.id)) {
            return Err(invalid(
                file,
                format!("empty or repeated family id {:?}", fam.id),
            ));
        }
        let mut components = Vec::with_capacity(fam.components.len());
        for c in fam.components {
            let (id, title, description) = match c {
                ComponentFormat::Pair(id, title) => (id, title, String::new()),
                ComponentFormat::Full {
                    id,
                    title,
                    description,
                } => (id, title, description),
            };
            if id.trim().is_empty()
                || id.len() > 128
                || title.trim().is_empty()
                || title.len() > 512
            {
                return Err(invalid(
                    file,
                    format!("component {id:?} needs an id and a title"),
                ));
            }
            if !ids.insert(id.clone()) {
                return Err(invalid(file, format!("component {id} is listed twice")));
            }
            components.push(Component {
                id,
                title,
                description,
            });
        }
        families.push(Family {
            id: fam.id,
            title: fam.title,
            description: fam.description,
            components,
        });
    }
    Ok(Catalogue {
        key: f.key,
        name: f.name,
        version: f.version,
        source: f.source,
        note: f.note,
        families,
        origin,
    })
}

/// All loaded catalogues.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Catalogues(Vec<Catalogue>);

impl Catalogues {
    /// The built-in catalogues only. (They are checked by the tests; one
    /// that failed to parse would be logged and left out.)
    #[must_use]
    pub fn built_in() -> Self {
        Self(
            BUILT_IN
                .iter()
                .filter_map(|(name, text)| match parse(name, text, Origin::BuiltIn) {
                    Ok(c) => Some(c),
                    Err(e) => {
                        tracing::error!(error = %e, "built-in catalogue left out");
                        None
                    }
                })
                .collect(),
        )
    }

    /// The built-in catalogues and every `*.toml` file of `dir`, in name
    /// order.
    ///
    /// # Errors
    ///
    /// [`CatalogueError::Read`] if the directory or a file cannot be read;
    /// [`CatalogueError::Invalid`] if a file is not a valid catalogue, is
    /// larger than 4 MiB, or reuses the key of another catalogue.
    pub fn load(dir: Option<&Path>) -> Result<Self, CatalogueError> {
        let mut all = Self::built_in();
        let Some(dir) = dir else {
            return Ok(all);
        };
        let read_err = |path: &Path, source| CatalogueError::Read {
            path: path.to_owned(),
            source,
        };
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .map_err(|e| read_err(dir, e))?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "toml") && p.is_file())
            .collect();
        files.sort();
        for path in files {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let size = std::fs::metadata(&path)
                .map_err(|e| read_err(&path, e))?
                .len();
            if size > MAX_FILE_BYTES {
                return Err(invalid(&name, "larger than 4 MiB"));
            }
            let text = std::fs::read_to_string(&path).map_err(|e| read_err(&path, e))?;
            let c = parse(&name, &text, Origin::File(path.clone()))?;
            if all.0.iter().any(|o| o.key == c.key) {
                return Err(invalid(&name, format!("key {:?} is already used", c.key)));
            }
            all.0.push(c);
        }
        Ok(all)
    }

    /// All catalogues, built-in first.
    #[must_use]
    pub fn all(&self) -> &[Catalogue] {
        &self.0
    }

    /// The catalogue with `key`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Catalogue> {
        self.0.iter().find(|c| c.key == key)
    }

    /// The catalogue a stored reference belongs to, if it is loaded.
    #[must_use]
    pub fn of(&self, r: &ComponentRef) -> Option<&Catalogue> {
        self.0.iter().find(|c| c.contains(r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_catalogues_are_valid_and_complete() {
        let all = Catalogues::built_in();
        let r5 = all.get("cc-3.1r5").unwrap();
        assert_eq!(r5.len(), 69);
        let (fam, arc) = r5.component("ADV_ARC.1").unwrap();
        assert_eq!(fam.id, "ADV_ARC");
        assert_eq!(arc.title, "Security architecture description");
        // CC has no ADV_ARC.2.
        assert!(r5.component("ADV_ARC.2").is_none());
        let cc22 = all.get("cc-2022").unwrap();
        assert!(cc22.component("ALC_TDA.1").is_some());
        assert!(cc22.note.is_some());
        for c in all.all() {
            for f in &c.families {
                for comp in &f.components {
                    assert!(comp.id.starts_with(&f.id), "{} in {}", comp.id, f.id);
                }
            }
        }
    }

    #[test]
    fn references_record_name_version_and_title() {
        let all = Catalogues::built_in();
        let r5 = all.get("cc-3.1r5").unwrap();
        let (_, c) = r5.component("AVA_VAN.5").unwrap();
        let r = r5.reference(c);
        assert_eq!(r.catalogue, "CC 3.1 R5");
        assert_eq!(r.version, "3.1 Revision 5");
        assert_eq!(all.of(&r).map(|c| c.key.as_str()), Some("cc-3.1r5"));
    }

    fn dir(files: &[(&str, &str)]) -> PathBuf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!(
            "lutshark-criteria-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for (name, text) in files {
            std::fs::write(d.join(name), text).unwrap();
        }
        d
    }

    #[test]
    fn administrators_add_catalogues_from_files() {
        let d = dir(&[
            (
                "lab.toml",
                r#"key = "lab-1"
name = "Lab scheme"
version = "2026.1"
[[family]]
id = "LAB_HW"
title = "Hardware"
components = [
  { id = "LAB_HW.1", title = "JTAG locked", description = "Full text from the scheme." },
  ["LAB_HW.2", "Debug UART disabled"],
]
"#,
            ),
            ("readme.txt", "ignored"),
        ]);
        let all = Catalogues::load(Some(&d)).unwrap();
        let lab = all.get("lab-1").unwrap();
        assert_eq!(lab.origin, Origin::File(d.join("lab.toml")));
        assert_eq!(
            lab.component("LAB_HW.1").unwrap().1.description,
            "Full text from the scheme."
        );
        assert_eq!(all.all().len(), 3);
    }

    #[test]
    fn broken_or_clashing_files_are_refused_by_name() {
        for (file, text, why) in [
            (
                "dup.toml",
                "key = \"cc-2022\"\nname = \"x\"\nversion = \"1\"\n",
                "already used",
            ),
            (
                "bad.toml",
                "key = \"a b\"\nname = \"x\"\nversion = \"1\"\n",
                "key must be",
            ),
            (
                "twice.toml",
                "key = \"t\"\nname = \"x\"\nversion = \"1\"\n[[family]]\nid = \"F\"\ntitle = \"F\"\ncomponents = [[\"F.1\", \"a\"], [\"F.1\", \"b\"]]\n",
                "listed twice",
            ),
            ("syntax.toml", "key = ", "invalid catalogue"),
            (
                "extra.toml",
                "key = \"e\"\nname = \"x\"\nversion = \"1\"\nfoo = 1\n",
                "unknown field",
            ),
        ] {
            let d = dir(&[(file, text)]);
            let err = Catalogues::load(Some(&d)).unwrap_err().to_string();
            assert!(err.contains(file) && err.contains(why), "{file}: {err}");
        }
        assert!(matches!(
            Catalogues::load(Some(Path::new("/nonexistent/lutshark"))),
            Err(CatalogueError::Read { .. })
        ));
    }
}
