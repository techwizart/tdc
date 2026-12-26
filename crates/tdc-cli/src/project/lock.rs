//! What `tdl.lock` pins, and whether the declarations in use are still those.
use super::declarations::{load_target, own, with_custom, with_facts};
use super::{Project, config, read_file};
use crate::diag::{Diagnostic, Res, err};
use crate::files::write_atomic;
use crate::optimizer;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const FILE: &str = "tdl.lock";
/// Changes when the same input could compile to a different graph.
pub const ABI: &str = "tdl-abi/1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lock {
    pub abi: String,
    /// Fingerprint of catalog and adapters per target.
    pub targets: BTreeMap<String, String>,
    /// Digests of what decides beside them which programs are accepted: contracts of parameters, numbers of inputs, components from files. Lock
    /// files of earlier versions lack them and pin only `targets`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub facts: BTreeMap<String, BTreeMap<String, String>>,
    /// Level and version of the optimizer rules, if the optimizer is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optimizer: Option<String>,
}

impl Project {
    fn lock(&self) -> Res<Option<Lock>> {
        let path = self.dir.join(FILE);
        if !path.is_file() {
            return Ok(None);
        }
        toml::from_str(&read_file(&path)?).map(Some).map_err(|e| config(format!("tdl.lock: {e}")))
    }

    /// Refuses declarations and optimizer rules other than those that the lock file pins, if there is one.
    pub(super) fn check_lock(&self) -> Res<()> {
        let Some(l) = self.lock()? else { return Ok(()) };
        let now = self.target.fingerprint();
        // Lock files written before the optimizer had versions name none.
        let rules = optimizer::ruleset(self.manifest.optimization.level);
        if l.optimizer.is_some() && l.optimizer != rules {
            let m = "the optimizer differs from tdl.lock, so the network would change; run `tdl lock` after reviewing a plan";
            return Err(Diagnostic::error("E401", m).types(l.optimizer.unwrap_or_default(), rules.unwrap_or("O0".into())));
        }
        match l.targets.get(&self.name) {
            _ if l.abi != ABI => err(
                "E401",
                format!("tdl.lock was written for {}, this compiler is {ABI}; run `tdl lock` after reviewing the change", l.abi),
            ),
            Some(f) if *f != now => Err(Diagnostic::error(
                "E401",
                "the catalog or the adapters differ from tdl.lock; compare them with `tdl schema diff` and run `tdl lock`",
            )
            .types(f, now)
            .fix("a newer `tdl` may know more about the same operators: after `tdl lock`, `tdl plan` shows whether the network changes; neither sends anything", None)),
            _ => self.check_facts(l.facts.get(&self.name)),
        }
    }

    /// Compares what a lock file says about contracts, inputs and components. One without them says nothing.
    fn check_facts(&self, locked: Option<&BTreeMap<String, String>>) -> Res<()> {
        let Some(locked) = locked else { return Ok(()) };
        let now = self.target.facts();
        let other: Vec<&str> = locked
            .keys()
            .chain(now.keys().filter(|k| !locked.contains_key(*k)))
            .filter(|k| locked.get(*k) != now.get(*k))
            .map(String::as_str)
            .collect();
        if other.is_empty() {
            return Ok(());
        }
        let m = format!(
            "the reviewed facts differ from tdl.lock: {}. The same program may now give other errors and warnings",
            other.join(", ")
        );
        let fix = "run `tdl lock`, then `tdl check`. The network stays the same: these facts only decide what is accepted";
        Err(Diagnostic::error("E401", m).fix(fix, None))
    }

    /// What the lock file of the project covers, for a person who wants to know whether a build is reproducible.
    pub fn locked(&self) -> Res<&'static str> {
        let Some(l) = self.lock()? else { return Ok("there is no tdl.lock; `tdl lock` pins the declarations") };
        if let Err(d) = self.check_lock() {
            return if d.code == "E401" { Ok("tdl.lock pins other declarations; `tdl lock` pins these") } else { Err(d) };
        }
        Ok(match (l.targets.contains_key(&self.name), l.facts.contains_key(&self.name)) {
            (true, true) => "tdl.lock pins catalog, adapters, contracts and ports",
            (true, false) => "tdl.lock pins only catalog and adapters; `tdl lock` adds contracts and ports",
            (false, _) => "tdl.lock does not name this target; `tdl lock` adds it",
        })
    }

    pub fn write_lock(&self) -> Res<Lock> {
        let mut l = Lock {
            abi: ABI.into(),
            targets: BTreeMap::new(),
            facts: BTreeMap::new(),
            optimizer: optimizer::ruleset(self.manifest.optimization.level),
        };
        for (n, i) in &self.manifest.target {
            let (c, a) = (own(&self.dir, &i.catalog), own(&self.dir, &i.adapters));
            let t = with_custom(&self.dir, load_target(self.schemas.as_deref(), &self.dir, c.as_deref(), a.as_deref())?, false)?;
            l.targets.insert(n.clone(), t.fingerprint());
            l.facts.insert(n.clone(), with_facts(self.schemas.as_deref(), &self.dir, t)?.facts());
        }
        write_atomic(&self.dir.join(FILE), toml::to_string(&l).expect("serializable").as_bytes())?;
        Ok(l)
    }
}
