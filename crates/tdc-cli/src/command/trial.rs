//! `tdl observe --with`: a look while controls hold other values for a moment. The bridge owns the trial and ends it by itself if nobody does.
use super::context::Ctx;
use serde_json::{Value, json};
use std::time::Duration;
use tdl::client::Client;
use tdl::diag::{Diagnostic, Res, err};
use tdl::project::request_id;
use tdl::sync::Base;

/// Longest time between setting and looking, and the time that the look itself gets before the bridge ends the trial.
const SETTLE: f64 = 30.0;
const MARGIN_MS: u64 = 60_000;
/// Longest time from setting the values to the last look. With the margin it is the longest that a bridge lets a trial live.
const WHOLE: f64 = 60.0;
const LOST: &str = "what built up meanwhile, such as feedback, counters and timers, does not return";

pub(super) struct Trial {
    /// Operator, control and text, as they were written.
    values: Vec<(String, String, String)>,
    settle: f64,
    /// How long the look itself waits between its requests.
    lasts: f64,
}

/// What a look during a trial led to.
pub(super) struct Looked<T> {
    pub(super) seen: Res<T>,
    /// What was set, restored and kept.
    pub(super) report: Value,
    /// Why the command fails, whatever was seen.
    pub(super) problem: Option<Box<Diagnostic>>,
    /// Whether the values were there all the time. Otherwise a picture may show the earlier ones.
    pub(super) whole: bool,
}

impl Trial {
    /// Reads `OPERATOR#Name=VALUE`, the form in which approvals name a control. Nothing without `--with`.
    pub(super) fn read(with: &[String], settle: Option<f64>, lasts: f64) -> Res<Option<Trial>> {
        let settle = settle.unwrap_or(0.5);
        if !(0.0..=SETTLE).contains(&settle) {
            return err("E801", format!("--settle takes 0 to {SETTLE} seconds"));
        }
        if !with.is_empty() && settle + lasts > WHOLE {
            let m = format!("the values of --with stay for at most {WHOLE} seconds, and --settle and the looks take {}", settle + lasts);
            return err("E801", m);
        }
        let one = |w: &String| {
            let parts = w.split_once('=').and_then(|(at, value)| Some((at.split_once('#')?, value)));
            let ((id, name), value) = parts.filter(|((id, name), _)| !id.is_empty() && !name.is_empty()).ok_or_else(|| {
                Diagnostic::error(
                    "E801",
                    format!("{w:?} is not OPERATOR#Name=VALUE, such as main/stage#Shot=face; `tdl observe stage` lists the controls"),
                )
            })?;
            Ok((id.to_string(), name.to_string(), value.to_string()))
        };
        let values = with.iter().map(one).collect::<Res<Vec<_>>>()?;
        Ok((!values.is_empty()).then_some(Trial { values, settle, lasts }))
    }

    /// Sets the values, waits, looks, and ends the trial whatever happened. `look` gets the id, by which an answer says that the values are still there.
    pub(super) fn look<T>(
        &self,
        x: &Ctx,
        base: Option<&Base>,
        client: &mut Client,
        look: impl FnOnce(&mut Client, &str) -> Res<T>,
    ) -> Res<Looked<T>> {
        let i = x.p.info();
        if !i.mutations {
            return err(
                "E703",
                "`--with` changes the live network for a moment, and writes are disabled for this target; set `mutations = true`",
            );
        }
        // A component has its id with `/@`, which everybody may leave out.
        let object = |id: &String| base.and_then(|b| b.objects.get(id).or_else(|| b.objects.get(&format!("{id}/@"))));
        let name = |id: &String| object(id).map_or_else(|| id.clone(), |o| o.name.clone());
        let values: Vec<Value> =
            self.values.iter().map(|(id, param, value)| json!({"name": name(id), "param": param, "value": value})).collect();
        let (project, id, lease) = (&x.p.manifest.project.id, request_id(), ((self.settle + self.lasts) * 1000.0) as u64 + MARGIN_MS);
        let started = match client.trial(project, &i.root, &id, &json!(values), lease) {
            Ok(v) => v,
            Err(d) => {
                // The answer may be lost although the trial began.
                let _ = client.end_trial(project, &i.root, &id);
                return Err(d);
            }
        };
        std::thread::sleep(Duration::from_secs_f64(self.settle));
        let seen = look(client, &id);
        let ended = client.end_trial(project, &i.root, &id);
        let mut report = json!({"set": started["set"], "settle": self.settle, "note": LOST});
        let (mut problem, mut whole) = (None, false);
        match ended {
            Ok(v) => {
                whole = v["ended_by"] == "client";
                for k in ["ended_by", "restored", "changed_by_hand", "not_restored"] {
                    report[k] = v[k].clone();
                }
                problem = unfinished(&v).or(problem);
            }
            Err(d) => {
                let m = format!("whether the earlier values are back is not known: {}", d.message);
                let fix = format!(
                    "the bridge gives them back by itself, {} seconds after the start at the latest; `tdl observe` shows them",
                    lease / 1000
                );
                problem = Some(Diagnostic::error("E721", m).fix(fix, None));
            }
        }
        Ok(Looked { seen, report, problem, whole })
    }
}

/// Why a trial that ended is no success.
fn unfinished(v: &Value) -> Option<Box<Diagnostic>> {
    let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), String::from);
    let left = v["not_restored"].as_array().filter(|l| !l.is_empty());
    if let Some(left) = left {
        let one = |r: &Value| format!("{}#{} ({})", text(&r["name"]), text(&r["param"]), text(&r["why"]));
        let before = |r: &Value| format!("{}#{} was {}", text(&r["name"]), text(&r["param"]), r["before"]);
        let m = format!("not set back: {}", left.iter().map(one).collect::<Vec<_>>().join(", "));
        return Some(
            Diagnostic::error("E721", m).fix(format!("set it by hand: {}", left.iter().map(before).collect::<Vec<_>>().join(", ")), None),
        );
    }
    let why = match v["ended_by"].as_str() {
        Some("client") => return None,
        Some("request") => "another request for this network came in between",
        Some("save") => "the project was saved",
        Some("stop") => "the bridge stopped",
        Some("deadline") => "the time was over",
        _ => "the bridge does not know the trial any more",
    };
    let m = format!("the earlier values came back before the look was over, because {why}; what was seen may show them");
    Some(Diagnostic::error("E701", m).fix("run the command again", None))
}
