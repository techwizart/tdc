//! Names and positions of operators in the network.
use std::collections::BTreeMap;
use tdc_ir::graph::{Driver, Node, ROOT_NAME, container, is_root, valid_name};
use tdc_schema::canon::sha256_hex;

/// Name of an operator from the root: one name per component on the way.
pub(super) fn node_name(id: &str) -> String {
    let Some(home) = container(id) else { return own_name(id, id.split_once('/').map_or(id, |x| x.1)) };
    format!("{}/{}", node_name(home), own_name(id, &id[home.len() + 1..]))
}

fn own_name(id: &str, rel: &str) -> String {
    if is_root(id) {
        return ROOT_NAME.into();
    }
    let rel = rel.strip_suffix("/@").unwrap_or(rel);
    if valid_name(rel) {
        return rel.to_string();
    }
    // Plain segments joined by `_` cannot meet the name of another such path, so they stay readable.
    let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric());
    if rel.split('/').all(plain) && !rel.starts_with(|c: char| c.is_ascii_digit()) {
        return rel.replace('/', "_");
    }
    let clean: String = tdc_ir::ir::unescape(rel).chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let lead = if clean.starts_with(|c: char| c.is_ascii_digit()) { "n" } else { "" };
    format!("{lead}{clean}_{}", &sha256_hex(id.as_bytes())[..6])
}

/// The operators or components in one network through which `a` reads `b`.
fn siblings<'x>(mut a: &'x str, mut b: &'x str) -> Option<(&'x str, &'x str)> {
    let depth = |x: &str| x.matches("/@/").count();
    while container(a) != container(b) {
        if depth(a) > depth(b) {
            a = container(a)?;
        } else if depth(b) > depth(a) {
            b = container(b)?;
        } else {
            (a, b) = (container(a)?, container(b)?);
        }
    }
    (a != b).then_some((a, b))
}

/// Columns by distance from the sources, rows in program order. Only new operators use these positions.
pub(super) fn arrange(nodes: &mut [Node]) {
    let index: BTreeMap<String, usize> = nodes.iter().enumerate().map(|(i, n)| (n.id.clone(), i)).collect();
    let mut needs: Vec<Vec<usize>> = vec![vec![]; nodes.len()];
    for n in nodes.iter() {
        let wires = n.inputs.iter().flatten().map(|w| w.src.as_str());
        for k in wires.chain(n.params.values().flat_map(Driver::sources)).filter(|k| !is_root(k)) {
            if let Some((a, b)) = siblings(&n.id, k)
                && let (Some(a), Some(b)) = (index.get(a), index.get(b))
            {
                needs[*a].push(*b);
            }
        }
    }
    // Longest path by relaxation. A feedback loop would grow for ever, so the number of rounds is bounded.
    let mut column = vec![0usize; nodes.len()];
    for _ in 0..nodes.len().min(64) {
        let mut moved = false;
        for i in 0..nodes.len() {
            let c = needs[i].iter().filter(|j| **j != i).map(|j| column[*j] + 1).max().unwrap_or(0).min(63);
            moved |= c > column[i];
            column[i] = column[i].max(c);
        }
        if !moved {
            break;
        }
    }
    let mut rows = BTreeMap::new();
    for (n, c) in nodes.iter_mut().zip(column) {
        let row = rows.entry((container(&n.id).map(String::from), c)).or_insert(0i64);
        n.position = [240 * c as i64, -150 * *row];
        *row += 1;
    }
}
