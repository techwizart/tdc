//! What happens around a network while it is simulated. Everything that the prediction depends on is written here.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use tdc_syntax::diag::{Diagnostic, Res, err};

pub const FORMAT: &str = "tdl.cook-scenario/1";
pub const MAX_FRAMES: u64 = 1_000_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Scenario {
    pub format: String,
    pub frames: u64,
    /// Frames per second of the timeline.
    pub fps: f64,
    /// The public outputs of the program are displayed, so they are asked every frame.
    pub outputs: bool,
    /// Further operators that something asks every frame.
    pub roots: Vec<String>,
    /// Operators with an open viewer.
    pub viewers: Vec<String>,
    pub flags: BTreeMap<String, Flags>,
    /// Cooking of the component that holds the network.
    pub cooking: bool,
    /// Operators whose data comes from outside of the network: does something new arrive every frame, or never? What is
    /// not named stays open.
    pub inputs: BTreeMap<String, Arrival>,
    /// Parameters that nobody sets, as `CLASS.PARAMETER`. Replaces the default of the contract.
    pub assume: BTreeMap<String, Value>,
    pub events: Vec<Event>,
}

impl Default for Scenario {
    fn default() -> Scenario {
        Scenario {
            format: FORMAT.into(),
            frames: 60,
            fps: 60.0,
            outputs: true,
            roots: vec![],
            viewers: vec![],
            flags: BTreeMap::new(),
            cooking: true,
            inputs: BTreeMap::new(),
            assume: BTreeMap::new(),
            events: vec![],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arrival {
    Live,
    Still,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Flags {
    pub lock: bool,
    pub bypass: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// First frame is 0.
    pub frame: u64,
    /// 0 is the ordinary pass of the frame. Later passes serve only what they ask for themselves.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pass: u32,
    #[serde(flatten)]
    pub what: What,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// A parameter gets a constant.
    Set {
        id: String,
        param: String,
        value: Value,
    },
    /// Something about the operator changed. What it was is not modeled, for example new data of a device.
    Touch(String),
    /// Something asks once.
    Request(String),
    /// `cook(force=True)`.
    Force(String),
    Viewer {
        id: String,
        on: bool,
    },
    Flags {
        id: String,
        #[serde(flatten)]
        flags: Flags,
    },
    Cooking(bool),
    /// Timeline runs or stands still.
    Play(bool),
    /// So many frames are dropped before this one.
    Skip(u64),
}

impl Scenario {
    pub fn parse(text: &str) -> Res<Scenario> {
        let s: Scenario = serde_json::from_str(text).map_err(|e| Diagnostic::error("E801", format!("scenario: {e}")))?;
        s.check()?;
        Ok(s)
    }

    pub fn check(&self) -> Res<()> {
        if self.format != FORMAT {
            return err("E801", format!("unsupported scenario format `{}`", self.format));
        }
        if self.frames == 0 || self.frames > MAX_FRAMES || !(self.fps.is_finite() && self.fps > 0.0) {
            return err("E801", format!("a scenario needs 1 to {MAX_FRAMES} frames and a positive frame rate"));
        }
        if let Some(e) = self.events.iter().find(|e| e.frame >= self.frames || e.pass > 16) {
            return err("E801", format!("the event in frame {}, pass {} lies outside of the scenario", e.frame, e.pass));
        }
        Ok(())
    }

    /// Operators that it names.
    pub fn names(&self) -> impl Iterator<Item = &String> {
        let events = self.events.iter().filter_map(|e| match &e.what {
            What::Set { id, .. } | What::Viewer { id, .. } | What::Flags { id, .. } => Some(id),
            What::Touch(id) | What::Request(id) | What::Force(id) => Some(id),
            What::Cooking(_) | What::Play(_) | What::Skip(_) => None,
        });
        self.roots.iter().chain(&self.viewers).chain(self.flags.keys()).chain(self.inputs.keys()).chain(events)
    }
}
