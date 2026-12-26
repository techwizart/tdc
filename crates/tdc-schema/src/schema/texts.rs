//! What the help says about operators, parameters, menu items and inputs. It explains and decides nothing, so it stands in a file of its own
//! beside the catalog, `td-KEY.help.json`, which no build reads and no fingerprint covers. Without the file everything works, only silently.
use super::{Catalog, bad};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use tdc_syntax::diag::{Diagnostic, Res};

pub const TEXTS_FORMAT: &str = "tdl.texts/1";
/// Ending of the file, in place of `.json`.
pub const TEXTS_ENDING: &str = ".help.json";

/// Label and description, as numbers in the list of texts.
type Pair = (Option<u32>, Option<u32>);

/// Texts of one catalog. Each one is stored once, because hundreds of parameters say the same.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Texts {
    pub format: String,
    pub build: String,
    pub platform: String,
    /// Whether the texts are complete, or only their first sentences.
    pub complete: bool,
    texts: Vec<String>,
    classes: BTreeMap<String, Entry>,
    /// Why there are none, or why they are those of another build.
    #[serde(skip)]
    pub problem: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    about: Pair,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    inputs: BTreeMap<u32, u32>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    params: BTreeMap<String, Pair>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    items: BTreeMap<String, BTreeMap<String, u32>>,
}

/// Label and description of one thing, empty where nobody wrote one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Told<'a> {
    #[serde(skip_serializing_if = "str::is_empty")]
    pub label: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub about: &'a str,
}

/// The texts of one class before equal ones are joined.
#[derive(Default)]
pub(super) struct Said {
    pub about: (String, String),
    pub inputs: BTreeMap<u32, String>,
    pub params: BTreeMap<String, (String, String)>,
    pub items: BTreeMap<String, BTreeMap<String, String>>,
}

/// The first sentence, and the second one if that says nearly nothing. A long sentence is cut between words.
pub fn shorten(text: &str) -> String {
    const LEAST: usize = 30;
    const MOST: usize = 180;
    let ends = text.match_indices(['.', '!', '?']).map(|(i, s)| i + s.len()).filter(|i| {
        // `e.g. this`, `0.5` and `U.S.` end no sentence: a new one starts with a capital, a digit or a bracket behind a space.
        let next = text[*i..].strip_prefix(' ').and_then(|r| r.chars().next());
        *i == text.len() || next.is_some_and(|c| c.is_uppercase() || c.is_ascii_digit() || matches!(c, '(' | '"' | '\''))
    });
    let end = ends.into_iter().find(|i| *i >= LEAST).unwrap_or(text.len());
    if end <= MOST {
        return text[..end].into();
    }
    let cut = text.char_indices().take_while(|(i, _)| *i <= MOST).filter(|(_, c)| *c == ' ').last().map_or(end, |x| x.0);
    if cut == text.len() { text.into() } else { format!("{}...", text[..cut].trim_end_matches([',', ';', ':'])) }
}

impl Texts {
    pub(super) fn join(c: &Catalog, said: BTreeMap<String, Said>, complete: bool) -> Texts {
        let fit = |s: &str| if complete { s.to_string() } else { shorten(s) };
        let mut all: BTreeSet<String> = BTreeSet::new();
        let mut note = |s: &str| {
            if !s.is_empty() {
                all.insert(s.into());
            }
        };
        for x in said.values() {
            let pairs = x.params.values().chain([&x.about]);
            pairs.for_each(|(l, a)| [l.clone(), fit(a)].iter().for_each(|s| note(s)));
            x.inputs.values().chain(x.items.values().flat_map(|i| i.values())).for_each(|s| note(&fit(s)));
        }
        let texts: Vec<String> = all.into_iter().collect();
        let at = |s: &str| texts.binary_search_by(|t| t.as_str().cmp(s)).ok().and_then(|i| u32::try_from(i).ok());
        let pair = |(l, a): &(String, String)| (at(l), at(&fit(a)));
        let entry = |x: &Said| Entry {
            about: pair(&x.about),
            inputs: x.inputs.iter().filter_map(|(i, s)| Some((*i, at(&fit(s))?))).collect(),
            params: x.params.iter().map(|(p, s)| (p.clone(), pair(s))).filter(|(_, s)| *s != (None, None)).collect(),
            items: x
                .items
                .iter()
                .map(|(p, m)| (p.clone(), m.iter().filter_map(|(n, s)| Some((n.clone(), at(&fit(s))?))).collect()))
                .collect(),
        };
        let classes = said.iter().map(|(n, x)| (n.clone(), entry(x))).collect();
        let (build, platform) = (c.build.clone(), c.platform.clone());
        Texts { format: TEXTS_FORMAT.into(), build, platform, complete, texts, classes, problem: None }
    }

    /// The file that belongs to a catalog.
    pub fn beside(catalog: &Path) -> PathBuf {
        catalog.with_extension(&TEXTS_ENDING[1..])
    }

    pub fn parse(bytes: &[u8]) -> Res<Texts> {
        let t: Texts = serde_json::from_slice(bytes).map_err(|e| Diagnostic::error("E401", format!("invalid texts: {e}")))?;
        if t.format != TEXTS_FORMAT { bad(format!("unsupported format `{}` of texts", t.format)) } else { Ok(t) }
    }

    /// Texts for a catalog from its own file, or else from the first of the others, which describe a similar build and say so. Without any there
    /// are none: a missing explanation is no reason to stop.
    pub(super) fn load(files: &[PathBuf], c: &Catalog) -> Texts {
        let Some((own, others)) = files.split_first() else { return Texts::default() };
        let read = |p: &Path| std::fs::read(p).ok().map(|b| Texts::parse(&b));
        let why = match read(own) {
            Some(Ok(t)) if (&t.build, &t.platform) == (&c.build, &c.platform) => return t,
            Some(Ok(t)) => format!("{} describes {} {} and not {}", own.display(), t.build, t.platform, c.target()),
            Some(Err(d)) => format!("{}: {}", own.display(), d.message),
            None => format!("there are no descriptions of {}: {} is missing; `tdl schema generate` writes it", c.target(), own.display()),
        };
        match others.iter().find_map(|p| read(p)?.ok()) {
            Some(t) => Texts { problem: Some(format!("{why}. These come from the help of {} {}", t.build, t.platform)), ..t },
            None => Texts { problem: Some(why), ..Texts::default() },
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("texts serialize") + "\n"
    }

    fn text(&self, i: Option<u32>) -> &str {
        i.and_then(|i| self.texts.get(i as usize)).map_or("", String::as_str)
    }

    fn told(&self, p: Option<&Pair>) -> Told<'_> {
        p.map_or(Told::default(), |(l, a)| Told { label: self.text(*l), about: self.text(*a) })
    }

    pub fn class(&self, class: &str) -> Told<'_> {
        self.told(self.classes.get(class).map(|c| &c.about))
    }

    /// Descriptions of the inputs, by number.
    pub fn inputs(&self, class: &str) -> impl Iterator<Item = (u32, &str)> {
        self.classes.get(class).into_iter().flat_map(|c| &c.inputs).map(|(i, t)| (*i, self.text(Some(*t))))
    }

    pub(super) fn param(&self, class: &str, name: &str) -> Told<'_> {
        self.told(self.classes.get(class).and_then(|c| c.params.get(name)))
    }

    pub(super) fn item(&self, class: &str, name: &str, value: &str) -> &str {
        self.text(self.classes.get(class).and_then(|c| c.items.get(name)?.get(value)).copied())
    }

    /// Number of different texts, and their length in bytes.
    pub fn size(&self) -> (usize, usize) {
        (self.texts.len(), self.texts.iter().map(String::len).sum())
    }
}

#[cfg(test)]
#[test]
fn a_short_text_is_a_sentence() {
    let long = "word ".repeat(60);
    for (text, want) in [
        ("", ""),
        ("Then multiply by this value.", "Then multiply by this value."),
        ("Off. Everything that comes in goes out again. More.", "Off. Everything that comes in goes out again."),
        ("Limits a value, e.g. to 0.5 or to 1. Then it stops.", "Limits a value, e.g. to 0.5 or to 1."),
        ("No end and no full stop, however long it may go", "No end and no full stop, however long it may go"),
    ] {
        assert_eq!(shorten(text), want);
    }
    let cut = shorten(&long);
    assert!(cut.ends_with("word...") && cut.len() < 190, "{cut}");
    // Never inside a character.
    assert!(shorten(&"ж".repeat(400)).starts_with('ж'));
}
