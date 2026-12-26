//! Where the declarations of a target come from: catalog and adapters, custom operators of the project, and what was reviewed or measured.
use super::{Options, TargetInfo, read_file};
use crate::diag::Res;
use crate::registry::{Registry, is_path};
use crate::schema::{Adapters, Catalog, Ports, Target, Texts};
use std::path::{Path, PathBuf};

/// Schema directory, when it is not next to the project or the program.
pub const SCHEMAS_ENV: &str = "TDL_SCHEMAS";

/// Schema directory for a project directory.
pub fn registry(schemas: Option<&Path>, dir: &Path) -> Res<Registry> {
    if let Some(d) = schemas.map(Path::to_path_buf).or_else(|| std::env::var_os(SCHEMAS_ENV).map(PathBuf::from)) {
        return Registry::open(&d);
    }
    let starts = [dir.canonicalize().ok(), std::env::current_exe().and_then(|p| p.canonicalize()).ok()];
    Registry::search(&starts.into_iter().flatten().collect::<Vec<_>>())
}

/// File of a catalog, given as a key of the schema directory or as a path.
fn catalog_file(schemas: Option<&Path>, dir: &Path, catalog: Option<&Path>) -> Res<PathBuf> {
    let name = catalog.map(|p| p.to_string_lossy());
    match (catalog, &name) {
        (Some(p), Some(n)) if is_path(n) => Ok(p.into()),
        _ => Ok(registry(schemas, dir)?.file(name.as_deref())),
    }
}

/// Loads a catalog and an adapter file. Each is a key of the schema directory or a path. Without adapters those of the directory are taken that
/// belong to the catalog.
pub fn load_target(schemas: Option<&Path>, dir: &Path, catalog: Option<&Path>, adapters: Option<&Path>) -> Res<Target> {
    let file = |p: Option<&Path>| p.filter(|p| is_path(&p.to_string_lossy())).map(Path::to_path_buf);
    let name = |p: Option<&Path>| p.map(|p| p.to_string_lossy().into_owned());
    let known = || registry(schemas, dir);
    let from = catalog_file(schemas, dir, catalog)?;
    let c = match file(catalog) {
        Some(p) => Catalog::load(&p)?,
        None => known()?.catalog(name(catalog).as_deref())?,
    };
    let a = match (file(adapters), name(adapters)) {
        (Some(p), _) => Adapters::load(&p)?,
        (None, Some(n)) => known()?.adapters(Some(&n))?,
        (None, None) => known()?.adapters_for(&c)?,
    };
    // A catalog of a project may be older than the files with texts. Those of the default catalog explain nearly all of it.
    let usual = known().ok().map(|r| Texts::beside(&r.file(None)));
    Ok(Target::new(c, a)?.with_texts([Texts::beside(&from)].into_iter().chain(usual).collect()))
}

/// File beside `tdl.toml` with the operators that `tdl schema learn` found.
pub const CUSTOM: &str = "custom-operators.json";

/// Adds the custom operators of a project, if it has any.
pub(super) fn with_custom(dir: &Path, t: Target, learning: bool) -> Res<Target> {
    let p = dir.join(CUSTOM);
    if !p.is_file() {
        return Ok(t);
    }
    let c = crate::custom::Custom::parse(&read_file(&p)?)?;
    if learning && (c.build != t.catalog.build || c.components.values().any(|x| x.build != t.catalog.build)) {
        return Ok(t);
    }
    c.extend(t)
}

/// File in the schema directory with the numbers of inputs that a running TouchDesigner stated.
pub const PORTS: &str = "ports.json";

/// Adds what is known about inputs and references beyond the catalog, if the schema directory has it. Projects with their own catalog files
/// use it too. None of it is part of the fingerprint, which says what an accepted program becomes; `tdl lock` pins it separately.
pub fn with_facts(schemas: Option<&Path>, dir: &Path, mut t: Target) -> Res<Target> {
    let Ok(r) = registry(schemas, dir) else { return Ok(t) };
    let ports = r.dir.join(PORTS);
    if ports.is_file() {
        t = t.with_ports(Ports::parse(&read_file(&ports)?)?);
    }
    Ok(match r.contracts()? {
        Some(c) => t.with_contracts(&c),
        None => t,
    })
}

/// A file named in the manifest is relative to the project. A key stays as it is.
pub(super) fn own(dir: &Path, v: &Option<PathBuf>) -> Option<PathBuf> {
    v.as_ref().map(|p| if is_path(&p.to_string_lossy()) { dir.join(p) } else { p.clone() })
}

/// Everything that is known for a target of the project in `dir`, and the file of its catalog. Options of the command line count before `tdl.toml`.
pub(super) fn load(o: &Options, dir: &Path, info: &TargetInfo) -> Res<(Target, PathBuf)> {
    let schemas = o.schemas.as_deref();
    let pick = |flag: &Option<PathBuf>, v: &Option<PathBuf>| flag.clone().or_else(|| own(dir, v));
    let (catalog, adapters) = (pick(&o.catalog, &info.catalog), pick(&o.adapters, &info.adapters));
    let load = |adapters: Option<&Path>| load_target(schemas, dir, catalog.as_deref(), adapters);
    let target = load(adapters.as_deref()).or_else(|d| {
        // The adapters of tdl.toml belong to its catalog. Another one on the command line may be for a build that they do not cover.
        let only_catalog = o.catalog.is_some() && o.adapters.is_none() && adapters.is_some();
        only_catalog.then(|| load(None).ok()).flatten().ok_or(d)
    })?;
    let target = with_facts(schemas, dir, with_custom(dir, target, o.learning)?)?;
    Ok((target, catalog_file(schemas, dir, catalog.as_deref())?))
}
