//! What a project permits: the policy level, the manifest entries for files with code, and access to the files themselves.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tdc_schema::canon::sha256_hex;
use tdc_syntax::diag::{Diagnostic, Res, Span};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    #[default]
    Native,
    References,
    Declared,
    /// No restriction: every file of the project, every class, every expression.
    Open,
}

impl Level {
    pub fn name(self) -> &'static str {
        ["native", "references", "declared", "open"][self as usize]
    }
}

/// Manifest entry that permits one file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetRule {
    pub path: String,
    #[serde(default)]
    pub sha256: Option<String>,
    /// Files that this one needs, such as includes. They must be listed too, and a build depends on them.
    #[serde(default)]
    pub includes: Vec<String>,
}

pub trait Assets {
    fn read(&self, path: &str) -> Res<String>;

    /// A file that is no text, such as a component. `None` if it does not exist.
    fn bytes(&self, path: &str) -> Res<Option<Vec<u8>>> {
        Ok(self.read(path).ok().map(String::into_bytes))
    }
}

impl Assets for BTreeMap<String, String> {
    fn read(&self, path: &str) -> Res<String> {
        self.get(path).cloned().ok_or_else(|| Diagnostic::error("E104", format!("asset {path:?} does not exist")))
    }
}

/// Assets below one directory. Paths stay inside it after symlink resolution.
pub struct Dir(pub std::path::PathBuf);

impl Dir {
    /// Place of a file below the directory.
    fn place(&self, path: &str) -> Res<std::path::PathBuf> {
        let p = std::path::Path::new(path);
        if p.is_absolute() || path.contains('\\') || p.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
            return Err(Diagnostic::error("E610", format!("asset path {path:?} must be relative and stay inside the project")));
        }
        let io = |e: std::io::Error| Diagnostic::error("E104", format!("cannot read asset {path:?}: {e}"));
        let root = self.0.canonicalize().map_err(io)?;
        let full = root.join(p).canonicalize().map_err(io)?;
        if !full.starts_with(&root) {
            return Err(Diagnostic::error("E610", format!("asset {path:?} resolves outside the project")));
        }
        Ok(full)
    }
}

impl Assets for Dir {
    fn read(&self, path: &str) -> Res<String> {
        let io = |e: std::io::Error| Diagnostic::error("E104", format!("cannot read asset {path:?}: {e}"));
        std::fs::read_to_string(self.place(path)?).map_err(io)
    }

    fn bytes(&self, path: &str) -> Res<Option<Vec<u8>>> {
        match self.place(path) {
            Err(d) if d.code == "E104" && !self.0.join(path).exists() => Ok(None),
            Err(d) => Err(d),
            Ok(p) => std::fs::read(p).map(Some).map_err(|e| Diagnostic::error("E104", format!("cannot read asset {path:?}: {e}"))),
        }
    }
}

pub struct Policy<'a> {
    pub level: Level,
    pub rules: Vec<AssetRule>,
    pub assets: &'a dyn Assets,
}

impl Policy<'_> {
    /// Text of a permitted asset, after the same check of all files that the manifest says it needs.
    pub(super) fn asset(&self, path: &str, at: &Span) -> Res<String> {
        if self.level < Level::Declared {
            return Err(Diagnostic::error("E610", format!("policy `{}` does not permit code from {path:?}", self.level.name())).at(at));
        }
        let text = self.listed(path, at)?;
        for p in self.needs(path) {
            self.listed(&p, at)?;
        }
        Ok(text)
    }

    /// Every file that the manifest says a file needs, directly or through another one.
    pub(super) fn needs(&self, path: &str) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        let mut open = vec![path.to_string()];
        while let Some(p) = open.pop() {
            for x in self.rules.iter().filter(|r| r.path == p).flat_map(|r| &r.includes).filter(|x| *x != path) {
                if !out.contains(x) {
                    out.push(x.clone());
                    open.push(x.clone());
                }
            }
        }
        out
    }

    /// Text of a file that is listed, or of any one without a restriction. Compares the pinned hash.
    pub fn listed(&self, path: &str, at: &Span) -> Res<String> {
        let rule = self.rules.iter().find(|r| r.path == path);
        if rule.is_none() && self.level != Level::Open {
            return Err(Diagnostic::error("E610", format!("{path:?} is not listed in the project manifest")).at(at));
        };
        let text = self.assets.read(path).map_err(|d| d.at(at))?;
        if let Some(h) = rule.and_then(|r| r.sha256.as_ref())
            && *h != sha256_hex(text.as_bytes())
        {
            return Err(Diagnostic::error("E610", format!("{path:?} differs from the hash pinned in the manifest"))
                .at(at)
                .types(h, sha256_hex(text.as_bytes())));
        }
        Ok(text)
    }

    /// Whether the project permits a component from a file, which may hold code. Returns whether the file is there. It must be the one whose
    /// interface was learned.
    pub(super) fn component(&self, x: &tdc_schema::custom::Tox, at: &Span) -> Res<bool> {
        if self.level < Level::Declared {
            let m = format!("policy `{}` does not permit {:?}, which may hold code", self.level.name(), x.path);
            return Err(Diagnostic::error("E610", m).at(at));
        }
        let rule = self.rules.iter().find(|r| r.path == x.path);
        if rule.is_none() && self.level != Level::Open {
            return Err(Diagnostic::error("E610", format!("{:?} is not listed in the project manifest", x.path)).at(at));
        }
        if let Some(h) = rule.and_then(|r| r.sha256.as_ref()).filter(|h| **h != x.sha256) {
            let m = format!("the interface of {:?} was learned from another file than the one pinned in the manifest", x.path);
            return Err(Diagnostic::error("E610", m).at(at).types(h, &x.sha256));
        }
        let Some(data) = self.assets.bytes(&x.path).map_err(|d| d.at(at))? else { return Ok(false) };
        let now = sha256_hex(&data);
        if now != x.sha256 {
            return Err(Diagnostic::error("E401", format!("{:?} is another file than the one whose interface was learned", x.path))
                .at(at)
                .types(&x.sha256, now)
                .fix(format!("run `tdl schema learn {}`", x.path), None));
        }
        Ok(true)
    }
}
