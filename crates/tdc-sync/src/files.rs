//! Files that are complete or not there: one at a time, or several that belong together.
use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tdc_schema::canon::sha256_hex;
use tdc_syntax::diag::{Diagnostic, Res};

/// Directory of a file.
fn home(p: &Path) -> &Path {
    p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

/// Makes a new name in a directory durable. Only Unix opens a directory like a file; elsewhere the file system does this on its own.
fn sync_dir(dir: &Path) -> std::io::Result<()> {
    if cfg!(unix) { File::open(dir)?.sync_all() } else { Ok(()) }
}

fn fill(mut f: File, bytes: &[u8]) -> std::io::Result<()> {
    f.write_all(bytes)?;
    f.sync_all()
}

fn failed(p: &Path, e: Error) -> Box<Diagnostic> {
    Diagnostic::error("E801", format!("cannot write {}: {e}", p.display()))
}

fn taken(p: &Path) -> Box<Diagnostic> {
    Diagnostic::error("E801", format!("{} already exists and is not overwritten", p.display()))
        .fix("choose another directory, or pass --replace to overwrite it", None)
}

/// Replaces a file so that a crash leaves either the old or the new content.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Res<()> {
    let dir = home(path);
    let run = || -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let tmp = dir.join(format!(".{name}.{}.{}", std::process::id(), &sha256_hex(bytes)[..8]));
        fill(File::create(&tmp)?, bytes)?;
        std::fs::rename(&tmp, path)?;
        sync_dir(dir)
    };
    run().map_err(|e| failed(path, e))
}

/// Creates several files that belong together. An existing file is never changed unless `replace` is set.
///
/// The last file marks a complete set, so list it last. If only some files exist with exactly the wanted
/// content, an interrupted run is completed. Any failure removes what this call created and restores what it
/// replaced. A name that appears between the check and the write counts as existing.
pub fn publish(files: &[(PathBuf, Vec<u8>)], replace: bool) -> Res<()> {
    let old = files.iter().map(|(p, _)| present(p)).collect::<Res<Vec<_>>>()?;
    if !replace {
        let complete = old.iter().all(Option::is_some);
        if let Some(i) = (0..files.len()).find(|i| old[*i].as_ref().is_some_and(|b| complete || *b != files[*i].1)) {
            return Err(taken(&files[i].0));
        }
    }
    let (mut staged, mut done) = (vec![], vec![]);
    let result = stage(files, &mut staged).and_then(|()| show(files, &old, &staged, &mut done));
    if result.is_err() {
        for i in done.iter().rev() {
            let p = &files[*i].0;
            // The first failure is the one to report.
            let _ = match &old[*i] {
                Some(b) => write_atomic(p, b).ok(),
                None => std::fs::remove_file(p).ok(),
            };
        }
    }
    staged.iter().for_each(|t| drop(std::fs::remove_file(t)));
    result
}

fn present(p: &Path) -> Res<Option<Vec<u8>>> {
    match std::fs::read(p) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(failed(p, e)),
    }
}

/// Writes everything under temporary names, so that a full disk stops before anything is visible. `staged` lists them also after a failure.
fn stage(files: &[(PathBuf, Vec<u8>)], staged: &mut Vec<PathBuf>) -> Res<()> {
    static N: AtomicU64 = AtomicU64::new(0);
    for (p, bytes) in files {
        let dir = home(p);
        std::fs::create_dir_all(dir).map_err(|e| failed(p, e))?;
        let (name, n) = (p.file_name().unwrap_or_default().to_string_lossy(), N.fetch_add(1, Ordering::Relaxed));
        let tmp = dir.join(format!(".{name}.{}.{n}.tmp", std::process::id()));
        staged.push(tmp.clone());
        File::create(&tmp).and_then(|f| fill(f, bytes)).map_err(|e| failed(p, e))?;
    }
    Ok(())
}

/// Gives the files their names. `old` is what stood there, `done` lists what this changed, also after a failure.
fn show(files: &[(PathBuf, Vec<u8>)], old: &[Option<Vec<u8>>], staged: &[PathBuf], done: &mut Vec<usize>) -> Res<()> {
    for (i, (p, bytes)) in files.iter().enumerate() {
        match &old[i] {
            Some(b) if b == bytes => {}
            // Only with `replace`: `publish` refused any other file before.
            Some(_) => {
                std::fs::rename(&staged[i], p).map_err(|e| failed(p, e))?;
                done.push(i);
            }
            None => create(p, bytes, &staged[i], || done.push(i))?,
        }
    }
    files.iter().try_for_each(|(p, _)| sync_dir(home(p)).map_err(|e| failed(p, e)))
}

/// Gives a staged file a name that nothing has. `made` is told as soon as the name exists.
fn create(p: &Path, bytes: &[u8], staged: &Path, made: impl FnOnce()) -> Res<()> {
    let refused = |e: Error| if e.kind() == ErrorKind::AlreadyExists { taken(p) } else { failed(p, e) };
    // A hard link appears at once with full content and refuses an existing name.
    match std::fs::hard_link(staged, p) {
        Ok(()) => made(),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => return Err(taken(p)),
        // Some file systems have no hard links. Exclusive creation still never overwrites.
        Err(_) => {
            let f = OpenOptions::new().write(true).create_new(true).open(p).map_err(refused)?;
            made();
            fill(f, bytes).map_err(|e| failed(p, e))?;
        }
    }
    Ok(())
}
