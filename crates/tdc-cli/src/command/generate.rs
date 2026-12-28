//! `tdl schema generate`: the declarations of an installed TouchDesigner as a schema directory, made from its files alone.
use super::args::Common;
use super::schema::here;
use clap::{Args, ValueEnum};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tdl::diag::{Diagnostic, Res, err};
use tdl::extract::extract;
use tdl::files::{publish, write_atomic};
use tdl::learned::Answers;
use tdl::project::{PORTS, read_file, registry};
use tdl::registry::Registry;
use tdl::schema::{Catalog, TEXTS_ENDING, Target};

#[derive(Args)]
pub(super) struct GenerateArgs {
    /// Folder of the installation, or a copy that holds bin/lib/tdi, Config/TDParameterHelp.json and the folder https.docs.derivative.ca
    #[arg(long)]
    install: PathBuf,
    /// Build as TouchDesigner shows it, such as 2025.33550. Needed where the files do not say it
    #[arg(long)]
    build: Option<String>,
    /// Platform of the installation, which may differ from this computer. Needed where the files do not say it
    #[arg(long)]
    platform: Option<String>,
    /// Schema directory to write to. A new one becomes complete: `--schemas DIR` or a folder `schemas` in a project selects it. Default: the
    /// one in use
    #[arg(long)]
    out: Option<PathBuf>,
    /// How much of the help is kept: first sentences, or all of it
    #[arg(long, value_enum, default_value = "short")]
    texts: Length,
    /// Python 3.9 or newer. Default: python3, python, py, or the one in the installation
    #[arg(long)]
    python: Option<PathBuf>,
    /// Also keep what was read, before anything was decided. Its `candidates` are sentences about defaults and ranges for a review
    #[arg(long)]
    raw: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Length {
    Short,
    Full,
}

pub(super) fn generate(c: &Common, a: &GenerateArgs) -> Res<Value> {
    if let Some(b) = a.build.as_ref().filter(|b| b.split('.').count() != 2 || !b.split('.').all(number)) {
        return err("E801", format!("--build is a year and a number, as TouchDesigner shows it, not {b:?}"));
    }
    if a.platform.as_ref().is_some_and(|p| p.trim().is_empty()) {
        return err("E801", "--platform is empty");
    }
    let known = registry(c.schemas.as_deref(), &here(c))?;
    let read = extract(&a.install, a.build.as_deref(), a.platform.as_deref(), a.python.as_deref())?;
    if let Some(p) = &a.raw {
        write_atomic(p, &read.raw)?;
    }
    let (catalog, texts) = Catalog::import_with_texts(&read.raw, a.texts == Length::Full)?;
    let (key, mut notes, mut dropped) = (catalog.key(), read.notes, vec![]);
    notes.extend(another_platform(&known, &catalog));
    let mut rules = known.adapters(None)?;
    let reviewed = rules.reviewed(&catalog.build);
    if !reviewed {
        let (from, build) = (rules.builds.join(", "), &catalog.build);
        notes.push(format!(
            "the rules of the adapter were reviewed for {from}; for {build} they are assumed: they refuse and simplify nothing"
        ));
        (rules, dropped) = rules.assumed_for(&catalog);
    }
    let own = (!reviewed).then(|| rules.to_json());
    // Only declarations that work are written.
    let made = Target::new(catalog, rules)?;
    let (catalog, fingerprint) = (&made.catalog, made.catalog.fingerprint());
    let mut out = Out { dir: a.out.clone().unwrap_or_else(|| known.dir.clone()), written: vec![] };
    let file = out.dir.join(format!("td-{key}.json"));
    if let Some(was) = Catalog::load_declared(&file).ok().map(|c| c.fingerprint()).filter(|f| *f != fingerprint) {
        notes.push(format!("{} was there already and said something else (fingerprint {was}); it is replaced", file.display()));
    }
    let fresh = !out.dir.join("default.json").is_file();
    // Answers of this build stay, on top of the new declarations.
    let (resolved, files) = match Answers::beside(&file)? {
        Some(told) => {
            let resolved = told.resolve(catalog.clone())?;
            let files = told.files(&file, catalog, &resolved);
            (resolved, files)
        }
        None => (catalog.clone(), vec![(file, catalog.to_json().into_bytes())]),
    };
    publish(&files, true).map_err(elsewhere)?;
    out.written.extend(files.into_iter().map(|f| f.0));
    out.put(&format!("td-{key}{TEXTS_ENDING}"), &texts.to_json())?;
    if let Some(rules) = own {
        out.put(&format!("adapters/{key}.json"), &rules)?;
    }
    if fresh {
        complete(&known, &mut out, &key)?;
    }
    let (count, bytes) = texts.size();
    Ok(json!({
        "ok": true, "key": key, "target": catalog.target(), "fingerprint": resolved.fingerprint(), "python": read.python, "written": out.written,
        "counts": catalog.counts(), "texts": {"different": count, "bytes": bytes, "complete": texts.complete}, "rules_left_out": dropped,
        "sentences_about_numbers": read.candidates, "notes": notes, "next": next(&out.dir, &known, &key),
    }))
}

/// A doubt about the platform. A copy often lacks the program file that names it, but a catalog of the directory may have the very same declarations.
fn another_platform(known: &Registry, made: &Catalog) -> Option<String> {
    let all = known.keys().ok()?.into_iter().filter_map(|k| Catalog::load_declared(&known.file(Some(&k))).ok());
    let same: Vec<Catalog> = all.filter(|c| c.classes == made.classes).collect();
    let other = !same.is_empty() && same.iter().all(|c| c.platform != made.platform);
    let names = same.iter().map(Catalog::target).collect::<Vec<_>>().join(", ");
    other.then(|| {
        format!(
            "these are exactly the declarations of {names}, so the files may come from there and not from {}; check `--platform`",
            made.platform
        )
    })
}

fn number(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

fn elsewhere(d: Box<Diagnostic>) -> Box<Diagnostic> {
    d.fix("choose another place with `--out DIR`", None)
}

/// Files of a schema directory, and which ones were written.
struct Out {
    dir: PathBuf,
    written: Vec<PathBuf>,
}

impl Out {
    fn put(&mut self, name: &str, text: &str) -> Res<()> {
        let p = self.dir.join(name);
        write_atomic(&p, text.as_bytes()).map_err(elsewhere)?;
        self.written.push(p);
        Ok(())
    }

    fn copy(&mut self, from: &Path, name: &str) -> Res<()> {
        let p = from.join(name);
        if p.is_file() { self.put(name, &read_file(&p)?) } else { Ok(()) }
    }
}

/// Adds the reviewed facts of the directory in use, so that the new one needs no other.
fn complete(known: &Registry, out: &mut Out, key: &str) -> Res<()> {
    let usual = known.default_adapters();
    // Without a review for this build the rules of the catalog count, and the others are only what they came from.
    for name in [tdl::resolve::FILE, PORTS, "cook/offline.json", &format!("adapters/{usual}.json")] {
        out.copy(&known.dir, name)?;
    }
    out.put("default.json", &Registry::choice(key, usual))?;
    Registry::open(&out.dir)?.target(None, None).map(|_| ())
}

fn next(dir: &Path, known: &Registry, key: &str) -> Vec<String> {
    if dir.canonicalize().ok() == known.dir.canonicalize().ok() {
        return vec![
            format!("tdl schema diff {key}"),
            format!("tdl schema audit --catalog {key}"),
            format!(
                "in tdl.toml: catalog = {key:?} and no `adapters`, then `tdl lock`; for a new project: tdl new DIR URL --catalog {key}"
            ),
        ];
    }
    vec![
        format!("tdl schema diff {}", dir.join(format!("td-{key}.json")).display()),
        format!("tdl schema audit --schemas {} --catalog {key}", dir.display()),
        "a folder `schemas` beside tdl.toml is used by itself; then no `catalog` and no `adapters` in tdl.toml, and `tdl lock`".into(),
    ]
}
