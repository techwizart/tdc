//! Identities and names of operators: ids with their components, special fields, and paths between operators.

pub fn valid_name(n: &str) -> bool {
    n.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Path segment of an id that stands for the inside of a component. `main/leg/@` is the component `leg` itself and
/// `main/leg/@/knee` an operator in it. Names in a program cannot contain the sign.
pub const INSIDE: &str = "@";

/// Field of a component that lists its controls as JSON text. No parameter of a class can have this name.
pub const CONTROLS: &str = "@controls";

/// Parameter of a component that names the one whose copy it is. The copy has the custom parameters of that one, with values of its own.
pub const CLONE: &str = "clone";

/// Whether a parameter is a custom one. Only their names begin with a capital letter.
pub fn is_custom(param: &str) -> bool {
    param.starts_with(|c: char| c.is_ascii_uppercase())
}

/// Beginning of the field for a switch of an operator, followed by its name in the host. A switch that the program does not name has no field.
pub const FLAG: &str = "@flag.";

/// The switch with which an operator drives the parameters that the names of its channels say.
pub const EXPORTS: &str = "@flag.export";

/// Field of a component that holds nothing of what the host puts into a new one. Its only value is `EMPTY`.
pub const INITIAL: &str = "@initial";
pub const EMPTY: &str = "empty";

/// Field of a component that comes from a file: which file, and its hash, as JSON text. Such a component is opaque. The program manages its
/// parameters, switches and wires, and nothing ever looks at or changes what is inside. The others are managed, if their id ends with `INSIDE`,
/// or only referenced, if they are externals.
pub const TOX: &str = "@tox";

/// Field of a component that stands under another one: a wire from the bottom of that one to its top, which makes it the parent of a 3D object or
/// a panel. Its value is a reference, and its default is no wire.
pub const UNDER: &str = "@under";

/// Field with the name of an operator in the host, where the program says it apart from the identity. The compiler takes it away when it gives the
/// names, so no finished graph has it.
pub const NAMED: &str = "@named";

/// Whether a field is a switch or a state of the operator and not a parameter. The host has no default to go back to.
pub fn is_state(param: &str) -> bool {
    param.starts_with(FLAG) || param == INITIAL || param == TOX
}

/// Name of the managed root itself, which is in the graph only when it has controls. Its id is `main/@`.
pub const ROOT_NAME: &str = ".";

/// Whether an id stands for the managed root.
pub fn is_root(id: &str) -> bool {
    id.split_once('/').is_some_and(|x| x.1 == INSIDE)
}

/// Whether an id stands for a component of the program, the managed root included.
pub fn is_component(id: &str) -> bool {
    id.strip_suffix(INSIDE).is_some_and(|x| x.ends_with('/'))
}

/// Path segments of the operators that lead a wire into and out of a component.
pub const ENTER: &str = "in";
pub const LEAVE: &str = "out";

/// Component and side, for the id of an operator at a border.
pub fn border(id: &str) -> Option<(&str, &'static str)> {
    let home = container(id)?;
    let side = id[home.len() + 1..].split('/').next()?;
    [ENTER, LEAVE].into_iter().find(|s| *s == side).map(|s| (home, s))
}

/// Id of the component that holds an operator, or `None` directly in the root.
pub fn container(id: &str) -> Option<&str> {
    id.rfind("/@/").map(|i| &id[..i + 2])
}

/// Names separated by `/`.
pub fn valid_path(n: &str) -> bool {
    n.split('/').all(valid_name)
}

/// Path of the component in an operator name, empty directly in the root.
pub fn folder_of(name: &str) -> &str {
    name.rsplit_once('/').map_or("", |x| x.0)
}

/// How operator `from` names operator `to`. Both are names inside the root.
pub fn relative(from: &str, to: &str) -> String {
    if to.starts_with('/') {
        return to.into();
    }
    let up: Vec<&str> = folder_of(from).split('/').filter(|s| !s.is_empty()).collect();
    let down: Vec<&str> = to.split('/').collect();
    let same = up.iter().zip(&down[..down.len() - 1]).take_while(|(a, b)| a == b).count();
    format!("{}{}", "../".repeat(up.len() - same), down[same..].join("/"))
}

/// How code in operator `from` calls operator `to`. A component around it is its parent; `op` would look for a neighbor.
pub fn call(from: &str, to: &str) -> String {
    let depth = |n: &str| n.matches('/').count();
    let up = match to {
        ROOT_NAME => depth(from) + 1,
        _ if from.starts_with(&format!("{to}/")) => depth(from) - depth(to),
        _ => return format!("op('{}')", relative(from, to)),
    };
    if up == 1 { "parent()".into() } else { format!("parent({up})") }
}

/// Inverse of `call`: the name of the operator, if the text is such a call.
pub fn called(from: &str, text: &str) -> Option<String> {
    if let Some(n) = text.strip_prefix("op('").and_then(|t| t.strip_suffix("')")) {
        return Some(resolve(from, n));
    }
    let n = text.strip_prefix("parent(")?.strip_suffix(')')?;
    let up: usize = if n.is_empty() { 1 } else { n.parse().ok()? };
    let parts: Vec<&str> = from.split('/').collect();
    match parts.len().checked_sub(up)? {
        _ if up == 0 => None,
        0 => Some(ROOT_NAME.into()),
        k => Some(parts[..k].join("/")),
    }
}

/// Whether the host reads a word as one operator: `clock`, `../clock`, `./leg//knee`, or dots alone. Patterns are none.
fn is_way(w: &str) -> bool {
    !w.is_empty() && w.split('/').all(|s| matches!(s, "" | "." | "..") || valid_name(s))
}

/// The names from the root after a walk from there. Empty ones and `.` lead nowhere. `None` above the root.
fn follow<'a>(mut at: Vec<&'a str>, word: &'a str) -> Option<String> {
    for s in word.split('/') {
        match s {
            "" | "." => {}
            ".." => drop(at.pop()?),
            s => at.push(s),
        }
    }
    Some(at.join("/"))
}

/// Where a path leads from an operator, empty for the root and `None` if it leaves the root or is a full path. `.` in front starts at the
/// operator itself, and so do dots alone that end with `..`; everything else starts in the network around it. Observed in build 2025.33230,
/// in parameters and in `op('...')`. `rules.py` has the same rule; tests/fixtures/bridge/paths.json holds cases for both.
fn walk(from: &str, word: &str) -> Option<String> {
    if word.is_empty() || word.starts_with('/') {
        return None;
    }
    let dots = word.ends_with("..") && word.split('/').all(|s| s == "." || s == "..");
    let own = word.split('/').next() == Some(".") || dots;
    let start = if own && from != ROOT_NAME { from } else { folder_of(from) };
    follow(start.split('/').filter(|s| !s.is_empty()).collect(), word)
}

/// The full path to which a word leads from the operator with the full path `at`. `None` if it leads out of the project.
fn place(at: &str, word: &str) -> Option<String> {
    let path = if word.starts_with('/') { follow(vec![], word) } else { walk(at.trim_start_matches('/'), word) };
    path.map(|p| format!("/{p}"))
}

/// Inverse of `relative`. Text that leaves the root stays as it is. Unlike a parameter, `op` finds nothing by a name with a slash behind it.
pub fn resolve(from: &str, text: &str) -> String {
    if text.ends_with('/') && text != "/" && !text.ends_with("../") {
        return text.into();
    }
    match if text.starts_with('/') { place(from, text) } else { walk(from, text) } {
        Some(root) if root.is_empty() => ROOT_NAME.into(),
        Some(name) => name,
        None => text.into(),
    }
}

/// The words of an operator parameter, or `None` for a pattern and everything else that stays what it is.
fn ways(text: &str) -> Option<Vec<&str>> {
    let words: Vec<&str> = text.split_whitespace().collect();
    (!words.is_empty() && words.iter().all(|w| w.starts_with('/') || is_way(w))).then_some(words)
}

/// Names from the root for what an operator parameter of the operator with the full path `at` holds. Text of an operator directly in the root is
/// such a name already.
pub fn inward(root: &str, at: &str, text: &str) -> String {
    let Some(words) = ways(text) else { return text.into() };
    if words.len() == 1 && text.starts_with('/') {
        return place(at, words[0]).unwrap_or_else(|| text.into());
    }
    if folder_of(at) == root && words.iter().all(|w| w.starts_with('/') || place(at, w) == Some(format!("{root}/{w}"))) {
        return text.into();
    }
    let one =
        |w: &&str| place(at, w).and_then(|f| Some(f.strip_prefix(root)?.strip_prefix('/')?.to_string())).unwrap_or_else(|| w.to_string());
    words.iter().map(one).collect::<Vec<_>>().join(" ")
}

/// Inverse of `inward`.
pub fn outward(root: &str, at: &str, text: &str) -> String {
    let Some(words) = ways(text).filter(|w| folder_of(at) != root && !w[0].starts_with('.')) else { return text.into() };
    let one = |w: &&str| {
        let full = format!("{root}/{w}");
        if w.starts_with(['/', '.']) { w.to_string() } else { relative(at.trim_start_matches('/'), full.trim_start_matches('/')) }
    };
    words.iter().map(one).collect::<Vec<_>>().join(" ")
}
