//! Cook contracts: declarative facts about operator classes, each with its level of evidence.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use tdc_schema::canon;
use tdc_schema::schema::Catalog;
use tdc_syntax::diag::{Diagnostic, Res, err};

pub const FORMAT: &str = "tdl.cook/1";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    #[default]
    Unknown,
    Inferred,
    Documented,
    /// Reserved. Only a measurement on a real build may claim it.
    ExperimentallyVerified,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    /// Reasoning behind an inferred fact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measurement: Option<String>,
}

/// Holds when the parameter has one of the values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct When {
    pub param: String,
    #[serde(rename = "in")]
    pub values: Vec<Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case<T> {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<When>,
    pub is: T,
}

/// One property. The first case that holds gives its value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "T: Deserialize<'de>"))]
pub struct Fact<T> {
    #[serde(default = "none", skip_serializing_if = "Option::is_none")]
    pub is: Option<T>,
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub cases: Vec<Case<T>>,
    pub level: Level,
    pub evidence: Vec<String>,
}

fn none<T>() -> Option<T> {
    None
}

macro_rules! words {
    ($($(#[$m:meta])* $name:ident { $($v:ident),+ })+) => {$(
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($v),+ }
    )+};
}

words! {
    /// Gives itself a reason to cook.
    Time { Never, Timeline, Always, Unknown }
    /// Asks for its own cook.
    Demand { None, EveryFrame, Unknown }
    Flag { Yes, No, Unknown }
    /// What gives readers a reason: every cook, or only a changed result.
    Output { Cook, Change, Unknown }
    State { None, Kept, Unknown }
    Effects { None, Reads, Writes, Code, Unknown }
    Domain { Cpu, Gpu, Unknown }
    /// Copy of a result from the GPU to the CPU.
    Transfer { None, Immediate, NextFrame, Unknown }
    Slice { Whole, Sliced, Unknown }
    InputRule { All, Weighted, IndexedByFirst, Unknown }
}

/// Which wired inputs a request is passed on to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Inputs {
    Index {
        index: String,
        #[serde(default)]
        blend: bool,
    },
    Rule(InputRule),
}

/// Dependencies that are read from the previous frame.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delayed {
    #[serde(default)]
    pub wires: bool,
    #[serde(default)]
    pub params: Vec<String>,
}

/// Value that a parameter is assumed to have while nobody sets it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    pub value: Value,
    pub level: Level,
    pub evidence: Vec<String>,
}

macro_rules! contract {
    ($($name:ident: $t:ty),+) => {
        /// Facts of a class, a family or a shared behavior. What is absent is unknown.
        #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct Contract {
            /// Shared behaviors, applied before the facts of this entry.
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            pub is: Vec<String>,
            $(#[serde(default, skip_serializing_if = "Option::is_none")] pub $name: Option<Fact<$t>>,)+
            /// Whether an operator that a parameter names is asked too.
            #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
            pub references: BTreeMap<String, Fact<Flag>>,
            #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
            pub defaults: BTreeMap<String, Preset>,
        }

        impl Contract {
            pub const PROPERTIES: &'static [&'static str] = &[$(stringify!($name)),+];

            fn add(&mut self, o: &Contract) {
                $(if o.$name.is_some() { self.$name = o.$name.clone(); })+
                self.references.extend(o.references.clone());
                self.defaults.extend(o.defaults.clone());
            }

            /// Level and evidence of every property, in the order of `PROPERTIES`.
            pub fn levels(&self) -> Vec<(Level, &[String])> {
                vec![$(self.$name.as_ref().map_or((Level::Unknown, &[][..]), |f| (f.level, &f.evidence[..]))),+]
            }

            fn each(&self, f: &mut dyn FnMut(&str, Level, &[String])) {
                $(if let Some(x) = &self.$name { f(stringify!($name), x.level, &x.evidence); })+
                for (k, x) in &self.references { f(k, x.level, &x.evidence); }
                for (k, x) in &self.defaults { f(k, x.level, &x.evidence); }
            }
        }
    };
}

contract! {
    runs: Flag, time: Time, demand: Demand, inputs: Inputs, output: Output, through: Flag, delayed: Delayed, state: State,
    effects: Effects, domain: Domain, transfer: Transfer, slice: Slice, interface: Flag
}

/// Properties that decide when an operator cooks. The others describe it.
pub const SCHEDULING: &[&str] = &["runs", "time", "demand", "inputs", "output", "through", "delayed"];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contracts {
    pub format: String,
    pub name: String,
    pub revision: u32,
    /// Builds whose documentation the facts come from.
    pub builds: Vec<String>,
    pub evidence: BTreeMap<String, Evidence>,
    /// Rules of the scheduler itself.
    pub rules: BTreeMap<String, Fact<Value>>,
    pub default: Contract,
    pub families: BTreeMap<String, Contract>,
    pub behaviors: BTreeMap<String, Contract>,
    pub classes: BTreeMap<String, Contract>,
    #[serde(skip)]
    pub sha256: String,
}

impl Contracts {
    pub fn load(path: &Path) -> Res<Contracts> {
        let text = std::fs::read_to_string(path).map_err(|e| Diagnostic::error("E801", format!("cannot read {}: {e}", path.display())))?;
        Contracts::parse(&text).map_err(|mut e| {
            e.message = format!("{}: {}", path.display(), e.message);
            e
        })
    }

    pub fn parse(text: &str) -> Res<Contracts> {
        let mut c: Contracts = serde_json::from_str(text).map_err(|e| Diagnostic::error("E801", format!("cook contracts: {e}")))?;
        if c.format != FORMAT {
            return err("E801", format!("unsupported cook contract format `{}`", c.format));
        }
        c.sha256 = canon::sha256_hex(text.as_bytes());
        c.validate()?;
        Ok(c)
    }

    /// A level needs matching evidence, so that no file can claim more than it shows.
    fn validate(&self) -> Res<()> {
        let mut bad = None;
        let mut look = |place: &str, what: &str, level: Level, ids: &[String]| {
            let rows: Vec<&Evidence> = ids.iter().filter_map(|i| self.evidence.get(i)).collect();
            let backed = match level {
                Level::Unknown => true,
                Level::Inferred => !rows.is_empty(),
                Level::Documented => rows.iter().any(|e| e.page.is_some() && e.quote.as_ref().is_some_and(|q| !q.is_empty())),
                Level::ExperimentallyVerified => rows.iter().any(|e| e.measurement.is_some()),
            };
            if (!backed || rows.len() != ids.len()) && bad.is_none() {
                bad = Some(format!("{place}.{what} claims `{level:?}` without the evidence for it"));
            }
        };
        for (k, f) in &self.rules {
            look("rules", k, f.level, &f.evidence);
        }
        let groups = [("families", &self.families), ("behaviors", &self.behaviors), ("classes", &self.classes)];
        self.default.each(&mut |w, l, e| look("default", w, l, e));
        for (g, m) in groups {
            for (k, c) in m {
                c.each(&mut |w, l, e| look(&format!("{g}.{k}"), w, l, e));
            }
        }
        if let Some(m) = bad {
            return err("E801", m);
        }
        for (k, c) in &self.classes {
            if let Some(b) = c.is.iter().find(|b| !self.behaviors.contains_key(*b)) {
                return err("E801", format!("class {k} names the behavior `{b}`, which does not exist"));
            }
        }
        Ok(())
    }

    /// Everything known about a class. The more specific entry wins, property by property.
    pub fn of(&self, class: &str, family: &str) -> Contract {
        let mut c = Contract::default();
        c.add(&self.default);
        if let Some(f) = self.families.get(family) {
            c.add(f);
        }
        if let Some(own) = self.classes.get(class) {
            for b in &own.is {
                c.add(&self.behaviors[b]);
            }
            c.add(own);
            c.is = own.is.clone();
        }
        c
    }

    /// Documentation of another build is a hint only.
    pub fn cap(&self, build: &str) -> Level {
        if self.builds.iter().any(|b| b == build) { Level::ExperimentallyVerified } else { Level::Inferred }
    }

    /// Classes of a catalog by property and level.
    pub fn coverage(&self, c: &Catalog) -> Coverage {
        let mut v = Coverage::default();
        for (class, x) in &c.classes {
            let k = self.of(class, &x.family);
            let levels = k.levels();
            let family = v.families.entry(x.family.clone()).or_default();
            family.classes += 1;
            let mut weakest = Level::ExperimentallyVerified;
            for (p, (l, _)) in Contract::PROPERTIES.iter().zip(&levels) {
                // Present for interface operators only, so its absence says nothing.
                if *p != "interface" {
                    v.properties.entry(p.to_string()).or_default().count(*l);
                }
                if SCHEDULING.contains(p) {
                    weakest = weakest.min(*l);
                }
            }
            v.classes += 1;
            v.scheduling.count(weakest);
            family.scheduling.count(weakest);
            family.described += usize::from(self.classes.contains_key(class));
            if weakest == Level::Unknown {
                let open = Contract::PROPERTIES.iter().zip(&levels).filter(|(p, l)| SCHEDULING.contains(p) && l.0 == Level::Unknown);
                v.open.insert(class.clone(), open.map(|(p, _)| p.to_string()).collect());
            }
        }
        v
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Counts {
    pub unknown: usize,
    pub inferred: usize,
    pub documented: usize,
    pub experimentally_verified: usize,
}

impl Counts {
    pub fn count(&mut self, l: Level) {
        match l {
            Level::Unknown => self.unknown += 1,
            Level::Inferred => self.inferred += 1,
            Level::Documented => self.documented += 1,
            Level::ExperimentallyVerified => self.experimentally_verified += 1,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct FamilyCoverage {
    pub classes: usize,
    /// Classes with an entry of their own. The others have only the facts of their family.
    pub described: usize,
    pub scheduling: Counts,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Coverage {
    pub classes: usize,
    /// Classes by the weakest fact that decides when they cook.
    pub scheduling: Counts,
    pub properties: BTreeMap<String, Counts>,
    pub families: BTreeMap<String, FamilyCoverage>,
    /// Classes that cannot be scheduled exactly, with the open properties.
    pub open: BTreeMap<String, Vec<String>>,
}

/// Values that a fact can have, given what is known about the parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct Found<T> {
    pub options: Vec<T>,
    pub level: Level,
}

/// `true`, `1` and `1.0` are one value for a switch.
pub fn same_value(a: &Value, b: &Value) -> bool {
    let n = |v: &Value| v.as_bool().map(|b| f64::from(u8::from(b))).or_else(|| v.as_f64());
    match (n(a), n(b)) {
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    }
}

impl<T: Clone + PartialEq> Fact<T> {
    /// `read` gives the value of a parameter, or nothing if it is open, and the level of that knowledge.
    pub fn find(&self, read: &dyn Fn(&str) -> (Option<Value>, Level)) -> Found<T> {
        let mut f = Found { options: vec![], level: self.level };
        if let Some(v) = &self.is {
            f.options.push(v.clone());
            return f;
        }
        for c in &self.cases {
            if let Some(w) = &c.when {
                let (value, level) = read(&w.param);
                f.level = f.level.min(level);
                match value {
                    Some(v) if w.values.iter().any(|x| same_value(x, &v)) => {}
                    Some(_) => continue,
                    None => {
                        if !f.options.contains(&c.is) {
                            f.options.push(c.is.clone());
                        }
                        continue;
                    }
                }
            }
            if !f.options.contains(&c.is) {
                f.options.push(c.is.clone());
            }
            return f;
        }
        f
    }
}
