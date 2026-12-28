//! Finds catalogs and adapter files at run time. No catalog is compiled into the program.
//!
//! A schema directory holds `default.json`, catalogs `td-KEY.json` with their texts `td-KEY.help.json` and sources, and `adapters/NAME.json`. A key
//! contains build and platform, for example `2025.33550-windows`. `adapters/KEY.json` is for one catalog only, for a build that the default
//! file does not cover. `contracts.json` holds what was reviewed. Only `schema generate`, `learn` and `audit` read
//! `ports.json`, the inputs that were counted, and `learning.json`, the rules for asking a TouchDesigner.
use crate::learned::{Answers, LEARNED_ENDING};
use crate::learning::{self, Learning, Ports};
use crate::resolve::{self, Contracts};
use crate::schema::{Adapters, Catalog, DECLARED_ENDING, TEXTS_ENDING, Target, Texts};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tdc_syntax::diag::{Diagnostic, Res, err};

pub const FORMAT: &str = "tdl.schemas/1";

#[derive(Clone, Debug, Serialize, Deserialize)]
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

    /// File of a catalog, whether it exists or not. Here and below a catalog and an adapter file are a key of this directory or a path.
    pub fn file(&self, catalog: Option<&str>) -> PathBuf {
        match catalog.unwrap_or(&self.default.catalog) {
            v if is_path(v) => v.into(),
            key => self.dir.join(format!("td-{key}.json")),
        }
    }

    pub fn catalog(&self, catalog: Option<&str>) -> Res<Catalog> {
        let p = self.file(catalog);
        let key = catalog.unwrap_or(&self.default.catalog);
        if is_path(key) {
            return Catalog::load(&p);
        }
        if !plain(key) || !p.is_file() {
            let m = format!("no catalog `{key}` in {}; available: {}", self.dir.display(), self.keys()?.join(", "));
            return Err(Diagnostic::error("E401", m).fix("`tdl schema generate --install PATH` makes one from an installation", None));
        }
        let c = Catalog::load(&p)?;
        if c.key() != key {
            return err("E401", format!("{} describes {}, its name says {key}", p.display(), c.key()));
        }
        Ok(c)
    }

    pub fn adapters(&self, name: Option<&str>) -> Res<Adapters> {
        let name = name.unwrap_or(&self.default.adapters);
        if is_path(name) {
            return Adapters::load(Path::new(name));
        }
        if !plain(name) {
            return err("E401", format!("adapter name {name:?} is not a plain word"));
        }
        Adapters::load(&self.dir.join("adapters").join(format!("{name}.json")))
    }

    /// The adapters for a catalog: the default ones if somebody reviewed them for its build, else those that were made for this catalog.
    fn adapters_for(&self, c: &Catalog) -> Res<Adapters> {
        let usual = self.adapters(None)?;
        let own = c.key();
        let made = !usual.reviewed(&c.build) && self.dir.join("adapters").join(format!("{own}.json")).is_file();
        if made { self.adapters(Some(&own)) } else { Ok(usual) }
    }

    pub fn default_adapters(&self) -> &str {
        &self.default.adapters
    }

    /// Text of a `default.json` that selects a catalog. Its adapters follow from the build.
    pub fn choice(catalog: &str, adapters: &str) -> String {
        let d = Default { format: FORMAT.into(), catalog: catalog.into(), adapters: adapters.into() };
        serde_json::to_string_pretty(&d).expect("serializable") + "\n"
    }

    /// Reviewed corrections of the catalogs, if the directory has them.
    pub fn contracts(&self) -> Res<Option<Contracts>> {
        self.text(resolve::FILE)?.map(|t| Contracts::parse(&t)).transpose()
    }

    /// Files with accepted answers about any build, sorted.
    pub fn answers(&self) -> Res<Vec<PathBuf>> {
        let mut all: Vec<PathBuf> = self.names()?.into_iter().filter(|n| n.ends_with(LEARNED_ENDING)).map(|n| self.dir.join(n)).collect();
        all.sort();
        Ok(all)
    }

    /// What `tdl schema learn` may ask and keep. A directory without the rules allows nothing unasked.
    pub fn learning(&self) -> Res<Learning> {
        let mut out = self.text(learning::FILE)?.map_or_else(|| Ok(Learning::default()), |t| Learning::parse(&t))?;
        out.made = self.ports()?.into_iter().flat_map(|p| p.classes.into_keys()).collect();
        // A file of an older form shows nothing.
        self.answers()?.iter().filter_map(|p| Answers::load(p).ok()).for_each(|a| out.review(&a));
        Ok(out)
    }

    /// Numbers of inputs that somebody counted, for `schema generate`.
    pub fn ports(&self) -> Res<Option<Ports>> {
        self.text(Ports::FILE)?.map(|t| Ports::parse(&t)).transpose()
    }

    /// A file of the directory, if it is there.
    fn text(&self, name: &str) -> Res<Option<String>> {
        let p = self.dir.join(name);
        let read = || std::fs::read_to_string(&p).map_err(|e| Diagnostic::error("E801", format!("cannot read {}: {e}", p.display())));
        p.is_file().then(read).transpose()
    }

    fn names(&self) -> Res<Vec<String>> {
        let files = std::fs::read_dir(&self.dir).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", self.dir.display())))?;
        Ok(files.filter_map(|f| f.ok()?.file_name().into_string().ok()).collect())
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
        let mut v: Vec<String> = self.names()?.iter().filter_map(|n| key_of(n)).map(str::to_string).collect();
        v.sort();
        Ok(v)
    }

    /// Everything that is published about a target: the finished catalog, its adapters, the texts and the reviewed contracts. All commands and projects begin here. A
    /// project adds its own operators with `Custom::extend`.
    pub fn target(&self, catalog: Option<&str>, adapters: Option<&str>) -> Res<Target> {
        let c = self.catalog(catalog)?;
        let a = if adapters.is_some() { self.adapters(adapters)? } else { self.adapters_for(&c)? };
        // A catalog of a project may be older than the files with texts. Those of the default catalog explain nearly all of it.
        let texts = [self.file(catalog), self.file(None)].map(|f| Texts::beside(&f));
        self.with_contracts(Target::new(c, a)?.with_texts(texts.into()))
    }

    /// The contracts name operators, so they are applied again to a target that got more of them.
    pub fn with_contracts(&self, t: Target) -> Res<Target> {
        Ok(match self.contracts()? {
            Some(c) => t.with_contracts(&c),
            None => t,
        })
    }
}

/// Key of a file `td-KEY.json`, but not of the texts and the sources beside it.
fn key_of(name: &str) -> Option<&str> {
    name.strip_prefix("td-")?
        .strip_suffix(".json")
        .filter(|_| ![TEXTS_ENDING, LEARNED_ENDING, DECLARED_ENDING].iter().any(|e| name.ends_with(e)))
}

fn plain(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}
