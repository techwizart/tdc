//! Where the declarations of a target come from: the published schemas, and the custom operators of the project.
use super::{Options, TargetInfo, read_file};
use crate::custom::Custom;
use crate::diag::Res;
use crate::registry::{Registry, is_path};
use crate::schema::Target;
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

/// File beside `tdl.toml` with the operators that `tdl schema learn` found: plugins, and components from `.tox` files.
pub const CUSTOM: &str = "custom-operators.json";

/// Everything that is known for a target of the project in `dir`, and the file of its catalog: what is published, and then what belongs to this project alone.
/// Options of the command line count before `tdl.toml`.
pub(super) fn load(o: &Options, dir: &Path, info: &TargetInfo) -> Res<(Target, PathBuf)> {
    let r = registry(o.schemas.as_deref(), dir)?;
    // A file named in the manifest is relative to the project. A key stays as it is.
    let own = |p: &Path| if is_path(&p.to_string_lossy()) { dir.join(p) } else { p.into() };
    let pick = |flag: &Option<PathBuf>, v: &Option<PathBuf>| {
        flag.clone().or_else(|| v.as_deref().map(own)).map(|p| p.to_string_lossy().into_owned())
    };
    let (catalog, adapters) = (pick(&o.catalog, &info.catalog), pick(&o.adapters, &info.adapters));
    let published = r.target(catalog.as_deref(), adapters.as_deref()).or_else(|d| {
        // The adapters of tdl.toml belong to its catalog. Another one on the command line may be for a build that they do not cover.
        let only_catalog = o.catalog.is_some() && o.adapters.is_none() && adapters.is_some();
        only_catalog.then(|| r.target(catalog.as_deref(), None).ok()).flatten().ok_or(d)
    })?;
    let file = r.file(catalog.as_deref());
    let list = dir.join(CUSTOM);
    if !list.is_file() {
        return Ok((published, file));
    }
    let custom = Custom::parse(&read_file(&list)?)?;
    // Whoever learns again may have a list of an earlier build.
    if o.learning && !custom.is_of(&published.catalog.build) {
        return Ok((published, file));
    }
    Ok((r.with_contracts(custom.extend(published)?)?, file))
}
