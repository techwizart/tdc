//! Which items a menu has, from the lists in the help. A list may stand there twice, may name one item for several labels, and may go on with the
//! parameters that share the line. What is useful is kept, and what disagrees is written down.
use super::super::{Cause, Discrepancy, Evidence, Menu, Param};
use super::Raw;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

/// Start of every conflict that quotes the help. What it says beside that is a text and no fact.
pub const QUOTES: &str = "the help gives";
/// Begins the source of a list that other classes have.
pub const BORROWED: &str = "not listed for this class";
/// The conflicts of a list that was read completely all the same.
pub const REPEATED: &str = "the help lists items of the menu twice";
pub const NEIGHBOURS: &str = "the list of the help goes on with parameters of the same line, which are left out";

#[derive(Clone, Deserialize)]
pub(super) struct Row {
    pub name: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    about: Option<String>,
}

impl Row {
    pub(super) fn words(&self) -> (&str, &str) {
        (self.label.as_deref().unwrap_or(""), self.about.as_deref().unwrap_or(""))
    }
}

/// What the lists of one parameter say.
#[derive(Default)]
pub(super) struct Read {
    pub values: Vec<String>,
    labels: BTreeMap<String, String>,
    /// What the help says about an item.
    pub about: BTreeMap<String, String>,
    pub conflicts: Vec<Discrepancy>,
    /// The one item that the help marks as the default.
    pub default: Option<String>,
}

/// Rows of a list that are items. From the name of the parameter itself on they are its neighbours, if every one is a parameter.
fn items<'a>(rows: &'a [Row], own: &str, is_param: &dyn Fn(&str) -> bool) -> &'a [Row] {
    let at = rows.iter().position(|r| r.name == own).filter(|i| rows.len() - i > 1 && rows[*i..].iter().all(|r| is_param(&r.name)));
    &rows[..at.unwrap_or(rows.len())]
}

fn read(lists: &[Vec<Row>], own: &str, is_param: &dyn Fn(&str) -> bool) -> Read {
    let mut out = Read::default();
    let kept: Vec<&[Row]> = lists.iter().map(|l| items(l, own, is_param)).collect();
    if kept.iter().zip(lists).any(|(k, l)| k.len() < l.len()) {
        out.conflicts.push(Discrepancy::new(Cause::Listing, NEIGHBOURS));
    }
    let unclear = |what: String| Discrepancy::new(Cause::Items, format!("{QUOTES} {what}"));
    let mut labels: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut names: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let (mut twice, mut defaults) = (false, BTreeSet::new());
    for r in kept.into_iter().flatten() {
        let label = r.label.as_deref().unwrap_or(&r.name);
        if r.name.is_empty() {
            out.conflicts.push(unclear(format!("no name for the item {label:?}")));
            continue;
        }
        let known = labels.entry(&r.name).or_default();
        twice |= known.contains(&label);
        if known.is_empty() {
            out.values.push(r.name.clone());
            if label != r.name {
                out.labels.insert(r.name.clone(), label.into());
            }
        }
        if !known.contains(&label) {
            known.push(label);
            names.entry(label).or_default().push(&r.name);
        }
        let about = r.about.as_deref().unwrap_or("");
        if !about.is_empty() {
            out.about.entry(r.name.clone()).or_insert_with(|| about.into());
        }
        if format!("{label} {about}").to_lowercase().contains("(default)") {
            defaults.insert(r.name.clone());
        }
    }
    if twice {
        out.conflicts.push(Discrepancy::new(Cause::Listing, REPEATED));
    }
    let quoted = |v: &[&str]| v.iter().map(|x| format!("{x:?}")).collect::<Vec<_>>().join(", ");
    for (n, l) in labels.iter().filter(|x| x.1.len() > 1) {
        out.conflicts.push(unclear(format!("one name, {n:?}, for several items: {}; the names of the others are missing", quoted(l))));
    }
    for (l, n) in names.iter().filter(|x| x.1.len() > 1) {
        out.conflicts.push(unclear(format!("several names for the item {l:?}: {}", quoted(n))));
    }
    out.default = defaults.pop_first().filter(|_| defaults.is_empty());
    out
}

/// The menu of a parameter. A list below the heading of its group counts where it has none of its own.
pub(super) fn of(name: &str, x: &Raw, group: Option<&Raw>, is_param: &dyn Fn(&str) -> bool) -> Read {
    // Below a group the help describes its parameters in the same way.
    let whole = |g: &&Raw| g.lists.iter().flatten().any(|r| !is_param(&r.name));
    let lists = if x.lists.is_empty() { group.filter(whole).map_or(&[][..], |g| &g.lists) } else { &x.lists };
    read(lists, name, is_param)
}

impl Read {
    pub(super) fn menu(self, source: String) -> Option<Menu> {
        let Read { values, labels, .. } = self;
        (!values.is_empty()).then_some(Menu { values, closed: false, evidence: Evidence::Hint, source, numbers: None, labels })
    }
}

/// Classes of one family with a menu, as an example for a parameter that the help leaves without one.
#[derive(Default)]
pub(super) struct Examples(BTreeMap<[String; 3], Vec<Example>>);

/// Class, parameter and menu.
type Example = (String, String, Menu);

/// How many others have to agree. Tried on every documented menu of a build, two of them predict the third in more than 99 of 100 cases.
const AGREE: usize = 2;
/// A shorter text, such as "Unit", says nothing about the items.
const TEXT: usize = 40;

impl Examples {
    /// Parameters that are the same: one name on one page, or one long text of the help.
    fn keys(family: &str, name: &str, page: &str, help: &str) -> impl Iterator<Item = [String; 3]> {
        let named = Some([family.into(), name.into(), page.into()]);
        let told = (help.len() > TEXT).then(|| [family.into(), String::new(), help.into()]);
        named.into_iter().chain(told)
    }

    pub(super) fn add(&mut self, class: &str, family: &str, name: &str, help: &str, p: &Param) {
        for k in Self::keys(family, name, &p.page, help).filter(|_| p.menu.is_some()) {
            self.0.entry(k).or_default().extend(p.menu.clone().map(|m| (class.to_string(), name.to_string(), m)));
        }
    }

    /// The menu, and the first class and parameter that it comes from.
    pub(super) fn find(&self, family: &str, name: &str, help: &str, p: &Param) -> Option<Example> {
        let same = |k: [String; 3]| {
            let all = self.0.get(&k)?;
            let classes: BTreeSet<&str> = all.iter().map(|x| x.0.as_str()).collect();
            let agree = classes.len() >= AGREE && all.iter().all(|x| x.2.values == all[0].2.values);
            let few = classes.into_iter().take(3).collect::<Vec<_>>().join(", ");
            let source = format!("{BORROWED}; the same parameter of {few}");
            agree.then(|| (all[0].0.clone(), all[0].1.clone(), Menu { source, ..all[0].2.clone() }))
        };
        Self::keys(family, name, &p.page, help).find_map(same)
    }
}
