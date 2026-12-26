//! The three states that a merge compares, and questions about them that need no decision.
use super::Base;
use super::names::Names;
use std::collections::BTreeMap;
use tdc_backend::snapshot::{Ids, Object, Snapshot};
use tdc_ir::graph::{Fields, Graph, container};
use tdc_schema::schema::Target;

/// The three states that a merge compares, and what it looks up in them.
pub(super) struct Sides<'a> {
    pub(super) base: &'a Base,
    pub(super) author: &'a Graph,
    pub(super) live: &'a Snapshot,
    pub(super) t: &'a Target,
    pub(super) ids: Ids,
    /// The operators of the program in the network, by logical id.
    pub(super) owned: BTreeMap<&'a str, &'a Object>,
    /// Fields of the program that was confirmed.
    pub(super) old: BTreeMap<String, Fields>,
    pub(super) names: Names<'a>,
}

impl Sides<'_> {
    /// Other values that the operator of the new program computes.
    pub(super) fn shares(&self, id: &str) -> Option<&Vec<String>> {
        self.author.optimized.as_ref()?.shared.get(id)
    }

    /// Fields in the network, without what only follows from new names of others. That is no edit.
    pub(super) fn under_old_names(&self, id: &str, o: &Object, confirmed: &Fields) -> Fields {
        let mut have = self.live.fields(o, &self.ids, self.t);
        for (k, v) in &mut have {
            if k == "name" {
                let home = container(id).and_then(|c| self.names.base.get(c)).copied();
                if let Some(name) = Names::within(&self.names.live, id, v, home) {
                    *v = name;
                }
            } else if let Some(was) = confirmed.get(k).filter(|w| self.names.follows(id, w, v)) {
                *v = was.clone();
            }
        }
        have
    }
}
