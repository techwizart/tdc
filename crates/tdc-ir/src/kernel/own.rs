//! What may happen to one custom parameter of a component when the list of controls changes.
//!
//! Finite: a table over a few facts, so the exhaustive test in `tests/bridge.rs` covers every case, and Kani proves the same statements.
//! `bridge/introspect.py` holds the same table for the moment of the write; `tests/fixtures/bridge/ownership.json` keeps both equal.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Made by the program.
    Program,
    /// Made by a person and taken over with an explicit yes.
    Adopted,
    /// Made by a person.
    Person,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    pub exists: bool,
    pub origin: Origin,
    /// The program lists a control with this name.
    pub wanted: bool,
    /// The parameter has the wanted kind and size, so it does not have to be made again.
    pub fits: bool,
    /// Its present value is still possible after the change.
    pub survives: bool,
    /// It does not rest at its default: a person gave it a value, an expression, a bind or an export.
    pub moved: bool,
    /// Something that the program does not own reads it by name.
    pub used: bool,
    /// A channel drives it by an export. Only the exporting operator can give that back.
    pub exported: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    Nothing,
    Make,
    /// Stays the same object with its value; label, range and the like follow the program.
    Keep,
    /// Stays the same object; its value goes to the start value.
    Reset,
    /// Another kind: made again, with its value where that survives.
    Remake,
    Remove,
    /// Belongs to the program from now on, and never loses that it was made by a person.
    Adopt,
    /// Belongs to the person again and gets its earlier label, range and page back.
    Release,
    /// Cannot be done, whatever anybody approves.
    Refuse,
}

/// The fate, and whether it needs an explicit yes.
pub fn fate(f: Facts) -> (Fate, bool) {
    if !f.exists {
        return (if f.wanted { Fate::Make } else { Fate::Nothing }, false);
    }
    let lost = f.moved && !f.survives;
    match f.origin {
        Origin::Person if !f.wanted => (Fate::Nothing, false),
        Origin::Adopted if !f.wanted => (Fate::Release, false),
        Origin::Person | Origin::Adopted if !f.fits => (Fate::Refuse, false),
        Origin::Person => (Fate::Adopt, true),
        Origin::Program if !f.wanted => (Fate::Remove, f.moved || f.used),
        _ if f.exported && (lost || !f.fits) => (Fate::Refuse, false),
        Origin::Program if !f.fits => (Fate::Remake, lost || f.used),
        Origin::Program | Origin::Adopted if lost => (Fate::Reset, true),
        Origin::Program | Origin::Adopted => (Fate::Keep, false),
    }
}

/// What is known about an operator that the host itself put into a component when it was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Given {
    /// The component has been made in this very step, so nobody else has seen its contents.
    pub fresh: bool,
    /// It still is exactly what the host made.
    pub untouched: bool,
    /// Something that the program does not own reads it.
    pub used: bool,
    /// The program wants the component without what the host puts into it.
    pub asked: bool,
    /// The component itself is removed.
    pub leaves: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gift {
    Stays,
    Goes,
    /// It belongs to a person by now. Whatever needs it gone cannot be done.
    Refuse,
}

/// The fate of such an operator, and whether it needs an explicit yes.
pub fn gift(g: Given) -> (Gift, bool) {
    if !g.asked && !g.leaves {
        (Gift::Stays, false)
    } else if g.fresh {
        (Gift::Goes, false)
    } else if g.untouched && !g.used {
        (Gift::Goes, true)
    } else {
        (Gift::Refuse, false)
    }
}
