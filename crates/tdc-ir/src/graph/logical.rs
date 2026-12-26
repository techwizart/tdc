//! The comparable value of a driver: what the program, the confirmed base and plans say about one parameter. Operators stand here by id.
//! `HostDriver` in `tdc-backend/snapshot.rs` is the form of the host, with names; a bind looks different in both.
use super::Driver;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Fields keep it as JSON, because they are hashed and stored as they are. Everything that asks what such a value means reads it here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum LogicalDriver {
    Constant {
        value: Value,
    },
    Reference {
        target: String,
    },
    References {
        targets: Vec<String>,
    },
    Expression {
        expr: String,
    },
    Bind {
        target: String,
        param: String,
    },
    Export {
        source: String,
        channel: u64,
    },
    /// What the host has there, in its own form, because nobody here understands it.
    Opaque {
        raw: Value,
    },
    /// The parameter is known to hold its default.
    Default,
}

impl LogicalDriver {
    /// `None` for a form that this version does not know. It stays as it is.
    pub fn read(v: &Value) -> Option<LogicalDriver> {
        LogicalDriver::deserialize(v).ok()
    }

    pub fn json(&self) -> Value {
        serde_json::to_value(self).expect("serializable")
    }

    /// Mode and payload, as an operation of a plan has them.
    pub fn split(self) -> (&'static str, Value) {
        match self {
            LogicalDriver::Constant { value } => ("constant", value),
            LogicalDriver::Reference { target } => ("reference", json!(target)),
            LogicalDriver::References { targets } => ("references", json!(targets)),
            LogicalDriver::Expression { expr } => ("expression", json!(expr)),
            LogicalDriver::Bind { target, param } => ("bind", json!({"target": target, "param": param})),
            LogicalDriver::Export { source, channel } => ("export", json!({"source": source, "channel": channel})),
            LogicalDriver::Opaque { raw } => ("opaque", raw),
            LogicalDriver::Default => ("default", Value::Null),
        }
    }

    /// Inverse of `split`.
    pub fn join(mode: &str, payload: &Value) -> Option<LogicalDriver> {
        let text = |v: &Value| v.as_str().map(String::from);
        Some(match mode {
            "constant" => LogicalDriver::Constant { value: payload.clone() },
            "reference" => LogicalDriver::Reference { target: text(payload)? },
            "references" => LogicalDriver::References { targets: payload.as_array()?.iter().map(text).collect::<Option<_>>()? },
            "expression" => LogicalDriver::Expression { expr: text(payload)? },
            "bind" => LogicalDriver::Bind { target: text(&payload["target"])?, param: text(&payload["param"])? },
            "export" => LogicalDriver::Export { source: text(&payload["source"])?, channel: payload["channel"].as_u64()? },
            "opaque" => LogicalDriver::Opaque { raw: payload.clone() },
            "default" => LogicalDriver::Default,
            _ => return None,
        })
    }
}

/// Values that no driver represents, and those that nobody can read, stay with the host.
impl From<LogicalDriver> for Driver {
    fn from(v: LogicalDriver) -> Driver {
        match v {
            LogicalDriver::Constant { value } => Driver::Constant { value },
            LogicalDriver::Reference { target } => Driver::Reference { target },
            LogicalDriver::References { targets } => Driver::References { targets },
            LogicalDriver::Expression { expr } => {
                Driver::Expression { expr, reads: vec![], values: Default::default(), source: "observed".into() }
            }
            LogicalDriver::Bind { target, param } => Driver::Bind { target, param },
            LogicalDriver::Export { source, channel } => {
                u32::try_from(channel).map_or(Driver::KeepObserved, |channel| Driver::Export { source, channel })
            }
            LogicalDriver::Opaque { .. } | LogicalDriver::Default => Driver::KeepObserved,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The forms that plans, bases and the bridge exchange. They may not change.
    #[test]
    fn every_form_splits_and_joins_without_loss() {
        for (v, mode, payload) in [
            (json!({"mode": "constant", "value": 0.25}), "constant", json!(0.25)),
            (json!({"mode": "constant", "value": null}), "constant", json!(null)),
            (json!({"mode": "reference", "target": "main/a"}), "reference", json!("main/a")),
            (json!({"mode": "references", "targets": ["main/a", "external:b"]}), "references", json!(["main/a", "external:b"])),
            (json!({"mode": "expression", "expr": "me.time.frame"}), "expression", json!("me.time.frame")),
            (json!({"mode": "bind", "target": "main/a", "param": "gain"}), "bind", json!({"target": "main/a", "param": "gain"})),
            (json!({"mode": "export", "source": "main/a", "channel": 2}), "export", json!({"source": "main/a", "channel": 2})),
            (json!({"mode": "opaque", "raw": {"mode": "later", "x": [1]}}), "opaque", json!({"mode": "later", "x": [1]})),
            (json!({"mode": "default"}), "default", json!(null)),
        ] {
            let l = LogicalDriver::read(&v).unwrap_or_else(|| panic!("{v}"));
            assert_eq!(l.json(), v);
            assert_eq!(l.clone().split(), (mode, payload.clone()));
            assert_eq!(LogicalDriver::join(mode, &payload), Some(l));
        }
    }

    #[test]
    fn what_nobody_knows_is_no_value() {
        // The second is a bind in the form of the host.
        for v in [json!({"mode": "later"}), json!({"mode": "bind", "expr": "op('a').par.x"}), json!("name"), json!(null)] {
            assert_eq!(LogicalDriver::read(&v), None, "{v}");
            assert_eq!(Driver::from_logical(&v), Driver::KeepObserved, "{v}");
        }
        assert_eq!(LogicalDriver::join("bind", &json!("op('a').par.x")), None);
    }
}
