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
use tdl::learning::{self, Ports};
use tdl::project::{read_file, registry};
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
    let (mut catalog, texts) = Catalog::import_with_texts(&read.raw, a.texts == Length::Full)?;
    let (key, mut notes, mut dropped) = (catalog.key(), read.notes, vec![]);
    notes.extend(another_platform(&known, &catalog));
    if let Some(p) = known.ports()? {
        p.fill(&mut catalog);
    }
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
    let dir = a.out.clone().unwrap_or_else(|| known.dir.clone());
    let file = dir.join(format!("td-{key}.json"));
    // Answers of this build stay, on top of the new declarations.
    let told = Answers::beside(&file).map_err(elsewhere)?;
    let resolved = told.as_ref().map_or_else(|| Ok(catalog.clone()), |t| t.resolve(catalog.clone()))?;
    // Only a catalog that works is written.
    let (resolved, _) = Target::new(resolved, rules)?.into_parts();
    let fingerprint = catalog.fingerprint();
    if let Some(was) = Catalog::load_declared(&file).ok().map(|c| c.fingerprint()).filter(|f| *f != fingerprint) {
        notes.push(format!("{} was there already and said something else (fingerprint {was}); it is replaced", file.display()));
    }
    let fresh = !dir.join("default.json").is_file();
    let mut files = vec![(dir.join(format!("td-{key}{TEXTS_ENDING}")), texts.to_json().into_bytes())];
    files.extend(own.map(|rules| (dir.join(format!("adapters/{key}.json")), rules.into_bytes())));
    if fresh {
        files.extend(others(&known, &dir, &key)?);
    }
    // The catalog is the last file. Until it is there an earlier one counts, and the same command completes the rest.
    files.extend(match &told {
        Some(told) => told.files(&file, &catalog, &resolved),
        None => vec![(file, catalog.to_json().into_bytes())],
    });
    publish(&files, true).map_err(elsewhere)?;
    if fresh {
        Registry::open(&dir)?.target(None, None)?;
    }
    let written: Vec<&PathBuf> = files.iter().map(|f| &f.0).collect();
    let (count, bytes) = texts.size();
    Ok(json!({
        "ok": true, "key": key, "target": catalog.target(), "fingerprint": resolved.fingerprint(), "python": read.python, "written": written,
        "counts": resolved.counts(), "texts": {"different": count, "bytes": bytes, "complete": texts.complete}, "rules_left_out": dropped,
        "sentences_about_numbers": read.candidates, "notes": notes, "next": next(&dir, &known, &key),
    }))
}

/// A doubt about the platform. A copy often lacks the program file that names it, but a catalog of the directory may have the very same declarations.
fn another_platform(known: &Registry, made: &Catalog) -> Option<String> {
    let all = known.keys().ok()?.into_iter().filter_map(|k| Catalog::load_declared(&known.file(Some(&k))).ok());
    // How sure the numbers of inputs are depends on the platform, and no file of an installation has them.
    let bare = all.map(|mut c| {
        c.classes.values_mut().for_each(|k| k.inputs = None);
        c
    });
    let same: Vec<Catalog> = bare.filter(|c| c.classes == made.classes).collect();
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

/// The reviewed facts of the directory in use and a choice of the catalog, so that the new directory needs no other.
fn others(known: &Registry, dir: &Path, key: &str) -> Res<Vec<(PathBuf, Vec<u8>)>> {
    let usual = known.default_adapters();
    let mut out = vec![];
    // Without a review for this build the rules of the catalog count, and the others are only what they came from.
    let rules = [tdl::resolve::FILE, learning::FILE, Ports::FILE, "cook/offline.json", &format!("adapters/{usual}.json")]
        .map(|n| known.dir.join(n));
    // Accepted answers about other builds show which texts are no secret. Those about this one belong to a catalog that is not here.
    let own = Answers::place(&known.file(Some(key)));
    for from in rules.into_iter().chain(known.answers()?).filter(|p| p.is_file() && *p != own) {
        let name = from.strip_prefix(&known.dir).expect("a file of this directory");
        out.push((dir.join(name), read_file(&from)?.into_bytes()));
    }
    out.push((dir.join("default.json"), Registry::choice(key, usual).into_bytes()));
    Ok(out)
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
