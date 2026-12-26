//! What a host says that it wrote. The journal keeps every receipt as it came; this reads the part that says which objects are new.
use crate::plan::{Operation, Plan};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Default)]
pub(super) struct Written {
    results: Vec<Done>,
    /// Name and handle of every operator that the host made, also when it stopped later.
    made: Vec<(String, String)>,
    /// Revision of the network when the host was done with the request, also when it stopped in the middle.
    pub(super) revision: Option<String>,
}

/// Outcome of one operation of the plan.
#[derive(Debug)]
struct Done {
    index: Option<usize>,
    handle: Option<String>,
}

impl Written {
    /// The answer to a status query has the receipt inside.
    pub(super) fn read(receipt: &Value) -> Written {
        let rows = |k: &str| [receipt, &receipt["receipt"]].into_iter().filter_map(|r| r[k].as_array()).flatten().collect::<Vec<_>>();
        let text = |v: &Value| v.as_str().map(String::from);
        let done = |x: &Value| Done { index: x["index"].as_u64().and_then(|i| i.try_into().ok()), handle: text(&x["handle"]) };
        Written {
            results: rows("results").into_iter().map(done).collect(),
            made: rows("created").into_iter().filter_map(|x| Some((text(&x["name"])?, text(&x["handle"])?))).collect(),
            revision: text(&receipt["revision"]).or_else(|| text(&receipt["receipt"]["revision"])),
        }
    }

    fn numbered(&self, i: usize) -> Option<&str> {
        self.results.iter().find(|r| r.index == Some(i))?.handle.as_deref()
    }

    /// Handle that the host names for an operation of a plan that it finished. Results without numbers stand in the order of the plan.
    pub(super) fn handle(&self, i: usize) -> Option<&str> {
        self.numbered(i).or_else(|| self.results.get(i).filter(|r| r.index.is_none())?.handle.as_deref())
    }

    /// Handles of the operators that the host made for a plan, by logical id. It may have stopped in the middle, so only what it says
    /// itself counts, by number or by name, and never the place in the list.
    pub(super) fn created(&self, p: &Plan) -> BTreeMap<String, String> {
        let named = |n: &str| self.made.iter().find(|m| m.0 == n).map(|m| m.1.as_str());
        let one = |(i, o): (usize, &Operation)| match o {
            Operation::CreateNode { id, name, .. } => Some((id.clone(), self.numbered(i).or_else(|| named(name))?.to_string())),
            _ => None,
        };
        p.operations.iter().enumerate().filter_map(one).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_result_is_found_by_its_number_and_else_by_its_place() {
        let w = Written::read(&json!({"results": [{"index": 1, "handle": "b"}, {"index": 0, "handle": "a"}, {"index": 2, "ok": true}]}));
        assert_eq!([w.handle(0), w.handle(1), w.handle(2), w.handle(3)], [Some("a"), Some("b"), None, None]);
        let w = Written::read(&json!({"status": "applied", "receipt": {"results": [{"handle": "a"}, {"handle": 7}]}}));
        assert_eq!([w.handle(0), w.handle(1), w.numbered(0)], [Some("a"), None, None]);
        assert_eq!(Written::read(&Value::Null).handle(0), None);
    }
}
