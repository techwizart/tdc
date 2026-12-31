//! `tdl observe --frames` and `--rate`: several looks with time in between. The waiting happens here, never in TouchDesigner.
use super::host::picture;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tdl::diag::{Diagnostic, Res, err};

const MOST: u32 = 32;
const LONGEST: f64 = 60.0;
const NO_CLOCK: &str = "this bridge does not tell when it looked; `--frames` and `--rate` need version 3.4.0: copy the bridge that comes with this tdl and run install.install()";

#[derive(Clone, Copy)]
pub(super) enum Series {
    /// So many pictures, and the seconds from one to the next.
    Frames(u32, f64),
    /// Seconds for which cooks are counted.
    Rate(f64),
}

impl Series {
    pub(super) fn read(frames: Option<u32>, every: Option<f64>, rate: Option<f64>) -> Res<Option<Series>> {
        if let Some(s) = rate {
            // The clock of the host may move in steps of 16 milliseconds.
            return if (1.0..=LONGEST).contains(&s) {
                Ok(Some(Series::Rate(s)))
            } else {
                err("E801", format!("--rate takes 1 to {LONGEST} seconds"))
            };
        }
        let Some(n) = frames else { return Ok(None) };
        let every = every.unwrap_or(1.0);
        if !(1..=MOST).contains(&n) || !(0.0..=LONGEST).contains(&every) {
            return err("E801", format!("--frames takes 1 to {MOST} pictures, --every 0 to {LONGEST} seconds"));
        }
        Ok(Some(Series::Frames(n, every)))
    }

    /// Seconds that it waits between its requests.
    pub(super) fn lasts(self) -> f64 {
        match self {
            Series::Frames(n, every) => f64::from(n - 1) * every,
            Series::Rate(s) => s,
        }
    }

    /// Every file that it writes: `look-001.jpg` and so on for `look.jpg`.
    pub(super) fn files(self, to: &Path) -> Vec<PathBuf> {
        let Series::Frames(n, _) = self else { return vec![] };
        let one = |i: u32| {
            let mut name = to.file_stem().unwrap_or_default().to_os_string();
            name.push(format!("-{i:03}"));
            if let Some(e) = to.extension() {
                name.push(".");
                name.push(e);
            }
            to.with_file_name(name)
        };
        (1..=n).map(one).collect()
    }
}

/// Whether an answer is good for a series: it tells its clock, and the values of the trial were there.
fn checked(v: Value, trial: Option<&str>) -> Res<Value> {
    if v["operators"][0]["clock"].is_null() {
        return err("E702", NO_CLOCK);
    }
    if trial.is_some_and(|t| v["trial_id"] != t) {
        return err("E701", "the values of --with were gone before the last look");
    }
    Ok(v)
}

/// Pictures one after the other, each written at once. After an error the finished ones stay and are named beside it.
pub(super) fn frames(
    files: &[PathBuf],
    every: f64,
    name: &str,
    trial: Option<&str>,
    mut look: impl FnMut() -> Res<Value>,
) -> (Value, Vec<Diagnostic>) {
    let (mut last, mut made, mut wrong, mut began, mut asked) = (json!({}), vec![], vec![], Value::Null, None::<Instant>);
    for file in files {
        if let Some(t) = asked {
            std::thread::sleep(Duration::from_secs_f64(every).saturating_sub(t.elapsed()));
        }
        asked = Some(Instant::now());
        let one = look().and_then(|v| checked(v, trial)).and_then(|mut v| match picture(&mut v["operators"][0], file, name)? {
            None => Ok(v),
            Some(d) => Err(d),
        });
        match one {
            Ok(mut v) => {
                let (at, mut row) = (v["operators"][0]["clock"]["before"].clone(), v["operators"][0]["preview"].take());
                began = if began.is_null() { at["seconds"].clone() } else { began };
                row["frame"] = at["frame"].clone();
                row["seconds"] = json!(round(number(&at["seconds"]) - number(&began)));
                made.push(row);
                if let Some(o) = v["operators"][0].as_object_mut() {
                    o.remove("preview");
                }
                last = v;
            }
            Err(mut d) => {
                d.message = format!("{}; {} of {} pictures are finished", d.message, made.len(), files.len());
                wrong.push(*d);
                break;
            }
        }
    }
    last["pictures"] = json!(made);
    (last, wrong)
}

/// How often the operators cooked by themselves, by two looks that cook nothing.
pub(super) fn rate(seconds: f64, trial: Option<&str>, mut look: impl FnMut() -> Res<Value>) -> Res<Value> {
    let first = checked(look()?, trial)?;
    std::thread::sleep(Duration::from_secs_f64(seconds));
    let mut v = checked(look()?, trial)?;
    for (i, one) in v["operators"].as_array_mut().into_iter().flatten().enumerate() {
        let old = &first["operators"][i];
        let (a, b) = (&old["clock"]["after"], &one["clock"]["before"]);
        let passed = |k: &str| number(&b[k]) - number(&a[k]);
        let (cooks, frames, time) = (passed("cooks"), passed("frame"), passed("seconds"));
        if old["handle"] != one["handle"] || cooks < 0.0 || time <= 0.0 {
            return err(
                "E701",
                format!("{} was replaced while it was measured; run the command again", one["name"].as_str().unwrap_or("an operator")),
            );
        }
        let mut u = json!({"per_second": round(cooks / time), "cooks": cooks as i64, "seconds": round(time), "frames": frames as i64, "frames_per_second": round(frames / time)});
        if frames <= 0.0 {
            u["note"] = json!("TouchDesigner itself did not go on by a single frame, so this says nothing about the operator");
        } else if cooks == 0.0 {
            u["note"] = json!(
                "it did not cook. Probably nothing asks for it, for example because no window or viewer shows it, or nothing that it depends on changes. This is no sign of bad performance. A component counts only itself, not what is in it"
            );
        }
        one["updates"] = u;
    }
    Ok(v)
}

fn number(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn round(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}
