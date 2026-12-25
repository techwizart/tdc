//! What the program tells about the output of an operator: the names of its channels and its length.
use crate::ir::*;
use std::collections::BTreeSet;
use tdc_schema::resolve::{LengthRule, NameRule, Proof, Setting, expand_names};
use tdc_schema::schema::{Target, nearest};
use tdc_syntax::diag::Diagnostic;
use tdc_types::scalar::Lit;

/// What is wrong with the names of channels in a parameter, or a note if nobody can know that.
pub(super) fn name_of(p: &Program, t: &Target, n: &Native, k: &str, want: &str, s: &Setting) -> Option<Box<Diagnostic>> {
    // A number selects a column or channel by its place, and a pattern may stand for several.
    let all = expand_names(want).filter(|v| !v.is_empty())?;
    if all.iter().any(|w| w.parse::<f64>().is_ok() || w.contains(['/', ':'])) {
        return None;
    }
    // The parameters of a later block belong together.
    let index = t.catalog.classes.get(&n.class).and_then(|c| c.params.block(k));
    let own = |f: &String| match (&index, f.strip_prefix(index.as_ref().map_or("", |i| i.sequence.as_str()))) {
        (Some(i), Some(rest)) if rest.starts_with('0') => format!("{}{}{}", i.sequence, i.index, &rest[1..]),
        _ => f.clone(),
    };
    let input = |f: &str| f.strip_prefix('@').and_then(|i| i.parse::<usize>().ok());
    let source = s.names_from.iter().find_map(|f| match input(f) {
        // Another output than the first has other channels.
        Some(i) => n.inputs.get(i)?.as_ref().map(|w| Some(w.node).filter(|_| w.out == 0)),
        None => n.params.iter().find(|q| q.0 == own(f)).map(|q| if let PVal::Ref(v) = q.1 { Some(v) } else { None }),
    });
    let name = |f: &String| if input(f).is_some() { "a wire".into() } else { format!("`:{}`", own(f)) };
    let from = s.names_from.iter().map(name).collect::<Vec<_>>().join(" or ");
    let Some(v) = source else {
        let m = format!("`{k}` names {want:?}, but the program gives no operator to take it from");
        return Some(Diagnostic::warning("W322", m).contract(&s.source).fix(format!("add {from}"), None));
    };
    let v = v?;
    let Some((known, sure)) = channels(p, t, v, 0) else {
        let m = format!("`{k}` takes {want:?} from `{}`; only TouchDesigner knows whether that is there", p.path(v));
        return Some(Diagnostic::note("N330", m));
    };
    // Brackets are a pattern: it takes what is there, so one of its names is enough.
    let there = |w: &&str| expand_names(w).is_none_or(|v| v.iter().any(|n| known.contains(n)));
    let miss = want.split_whitespace().find(|w| !there(w))?;
    // Only a single plain name is certain. Several, or a pattern, may mean something else here than in the parameters that make channels.
    let alone = miss == want && all.len() == 1;
    let sure = sure && alone;
    let want = miss;
    let list = known.iter().take(8).map(String::as_str).collect::<Vec<_>>().join(", ");
    let more = if known.len() > 8 { " and more" } else { "" };
    let m = format!("`{k}` takes {want:?} from `{}`, which has only {list}{more}", p.path(v));
    let d = if sure && s.evidence == Proof::Confirmed { Diagnostic::error("E313", m) } else { Diagnostic::warning("W322", m) };
    let d = d.contract(&s.source);
    Some(match nearest(want, known.iter().map(String::as_str)) {
        // The text holds other names too, so an editor must not replace all of it.
        Some(n) => d.fix(format!("did you mean {n:?}?"), alone.then(|| format!("{n:?}"))),
        None => d,
    })
}

/// Number of samples or pixels of an operator, if the program fixes it.
pub(super) fn length(p: &Program, t: &Target, v: VId, depth: usize) -> Option<u64> {
    let Rhs::Native(n) = &p.bindings.get(v).filter(|_| depth < 32)?.rhs else { return None };
    let rule = t.length(&n.class)?;
    let value = |name: &str| match n.params.iter().find(|q| q.0 == name) {
        Some((_, PVal::Set(Atom::Lit(l, _)), _)) => Some(l.json()),
        _ => None,
    };
    if !rule.requires.iter().all(|(k, want)| value(k).as_ref() == Some(want)) {
        return None;
    }
    match &rule.rule {
        LengthRule::Params(_) if !n.inputs.is_empty() => None,
        LengthRule::Params(all) => all.iter().map(|k| value(k)?.as_u64()).try_fold(1u64, |a, b| a.checked_mul(b?)),
        LengthRule::Input(i) => length(p, t, n.inputs.get(*i)?.as_ref().filter(|w| w.out == 0)?.node, depth + 1),
    }
}

/// Names of the channels of an operator and whether they are certain, or nothing where the program does not tell.
fn channels(p: &Program, t: &Target, v: VId, depth: usize) -> Option<(Vec<String>, bool)> {
    let Rhs::Native(n) = &p.bindings.get(v).filter(|_| depth < 32)?.rhs else { return None };
    let rule = t.channel_names(&n.class)?;
    if n.params.iter().any(|q| rule.unless.contains(&q.0)) {
        return None;
    }
    let sure = rule.evidence == Proof::Confirmed;
    let input = |i: &Option<PortRef>| channels(p, t, i.as_ref().filter(|i| i.out == 0)?.node, depth + 1);
    Some(match &rule.rule {
        NameRule::Fixed(v) => (v.clone(), sure),
        // With an input the operator may pass on what comes in.
        NameRule::Param(k) => (n.inputs.is_empty().then(|| expand_names(fixed_text(n, k)?))??, sure),
        NameRule::Numbered(name, value) => (numbered_names(t, n, name, value)?, sure),
        NameRule::Input(i) => {
            let (v, s) = input(n.inputs.get(*i)?)?;
            (v, s && sure)
        }
        NameRule::Inputs => {
            let all = n.inputs.iter().map(input).collect::<Option<Vec<_>>>().filter(|v| !v.is_empty())?;
            let s = sure && all.iter().all(|x| x.1);
            let v: Vec<String> = all.into_iter().flat_map(|x| x.0).collect();
            // Equal names get new ones, which nobody describes.
            (Some(v).filter(|v| v.iter().collect::<BTreeSet<_>>().len() == v.len())?, s)
        }
    })
}

/// Names that stand in a numbered list of parameters, of which `name` and `value` are those of the first block.
fn numbered_names(t: &Target, n: &Native, name: &str, value: &str) -> Option<Vec<String>> {
    let c = t.catalog.classes.get(&n.class)?;
    let mut blocks = BTreeSet::new();
    for (k, ..) in &n.params {
        let (first, index) = c.params.block(k).map_or((k.clone(), 0), |b| (b.first, b.index));
        if first == name || first == value {
            blocks.insert(index);
        }
    }
    let one = |i: &u32| fixed_text(n, &if *i == 0 { name.to_string() } else { name.replacen('0', &i.to_string(), 1) }).map(String::from);
    let plain = |v: &Vec<String>| !v.is_empty() && v.iter().all(|n| expand_names(n).is_some_and(|x| x == [n.clone()]));
    blocks.iter().map(one).collect::<Option<Vec<_>>>().filter(plain)
}

/// The text that a program fixes for a parameter.
fn fixed_text<'a>(n: &'a Native, name: &str) -> Option<&'a str> {
    match n.params.iter().find(|q| q.0 == name) {
        Some((_, PVal::Set(Atom::Lit(Lit::Str(s), _)), _)) => Some(s),
        _ => None,
    }
}
