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

/// Inverse of `relative`. Text that leaves the root stays as it is.
pub fn resolve(from: &str, text: &str) -> String {
    if text.starts_with('/') {
        return text.into();
    }
    let mut at: Vec<&str> = folder_of(from).split('/').filter(|s| !s.is_empty()).collect();
    for s in text.split('/') {
        if s != ".." {
            at.push(s);
        } else if at.pop().is_none() {
            return text.into();
        }
    }
    at.join("/")
}
