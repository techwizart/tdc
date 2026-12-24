//! Finds catalogs and adapter files at run time. No catalog is compiled into the program.
//!
//! A schema directory holds `default.json`, catalogs `td-KEY.json` and `adapters/NAME.json`. A key contains
//! build and platform, for example `2025.33550-windows`.
use crate::resolve::{self, Contracts};
use crate::schema::{Adapters, Catalog, Target};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use tdc_syntax::diag::{Diagnostic, Res, err};

pub const FORMAT: &str = "tdl.schemas/1";

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Default {
    format: String,
    catalog: String,
    adapters: String,
}

#[derive(Clone, Debug)]
pub struct Registry {
    pub dir: PathBuf,
    default: Default,
}

/// A value with a separator or a `.json` ending is a file. Anything else is a key.
pub fn is_path(v: &str) -> bool {
    v.contains(['/', '\\']) || v.ends_with(".json")
}

impl Registry {
    pub fn open(dir: &Path) -> Res<Registry> {
        let p = dir.join("default.json");
        let b = std::fs::read(&p).map_err(|e| Diagnostic::error("E801", format!("cannot read {}: {e}", p.display())))?;
        let default: Default = serde_json::from_slice(&b).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", p.display())))?;
        if default.format != FORMAT {
            return err("E801", format!("{}: unsupported format `{}`", p.display(), default.format));
        }
        Ok(Registry { dir: dir.into(), default })
    }

    /// Searches `schemas/` and `share/tdl/schemas/` in the given directories and their parents.
    pub fn search(starts: &[PathBuf]) -> Res<Registry> {
        for d in starts.iter().flat_map(|s| s.ancestors()) {
            for sub in ["schemas", "share/tdl/schemas"] {
                let dir = d.join(sub);
                if dir.join("default.json").is_file() {
                    return Registry::open(&dir);
                }
            }
        }
        err("E801", "no schema directory found; pass --schemas DIR or set TDL_SCHEMAS")
    }

    pub fn catalog(&self, key: Option<&str>) -> Res<Catalog> {
        let key = key.unwrap_or(&self.default.catalog);
        let p = self.dir.join(format!("td-{key}.json"));
        if !plain(key) || !p.is_file() {
            return err("E401", format!("no catalog `{key}` in {}; available: {}", self.dir.display(), self.keys()?.join(", ")));
        }
        let c = Catalog::load(&p)?;
        if c.key() != key {
            return err("E401", format!("{} describes {}, its name says {key}", p.display(), c.key()));
        }
        Ok(c)
    }

    pub fn adapters(&self, name: Option<&str>) -> Res<Adapters> {
        let name = name.unwrap_or(&self.default.adapters);
        if !plain(name) {
            return err("E401", format!("adapter name {name:?} is not a plain word"));
        }
        Adapters::load(&self.dir.join("adapters").join(format!("{name}.json")))
    }

    /// Reviewed corrections of the catalogs, if the directory has them.
    pub fn contracts(&self) -> Res<Option<Contracts>> {
        let p = self.dir.join(resolve::FILE);
        if !p.is_file() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(&p).map_err(|e| Diagnostic::error("E801", format!("cannot read {}: {e}", p.display())))?;
        Contracts::parse(&text).map(Some)
    }

    /// File of a set of cook contracts.
    pub fn cook(&self, name: &str) -> Res<PathBuf> {
        if !plain(name) {
            return err("E401", format!("contract name {name:?} is not a plain word"));
        }
        Ok(self.dir.join("cook").join(format!("{name}.json")))
    }

    pub fn default_key(&self) -> &str {
        &self.default.catalog
    }

    /// Keys of all catalogs in the directory, sorted.
    pub fn keys(&self) -> Res<Vec<String>> {
        let files = std::fs::read_dir(&self.dir).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", self.dir.display())))?;
        let mut v: Vec<String> =
            files.filter_map(|f| f.ok()?.file_name().to_str()?.strip_prefix("td-")?.strip_suffix(".json").map(str::to_string)).collect();
        v.sort();
        Ok(v)
    }

    pub fn target(&self, catalog: Option<&str>, adapters: Option<&str>) -> Res<Target> {
        let t = Target::new(self.catalog(catalog)?, self.adapters(adapters)?)?;
        Ok(match self.contracts()? {
            Some(c) => t.with_contracts(&c),
            None => t,
        })
    }
}

fn plain(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}
