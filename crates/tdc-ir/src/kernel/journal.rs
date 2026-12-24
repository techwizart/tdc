//! K5: request journal state machine. Pure; durability lives in `crate::journal`.
use vstd::prelude::*;

verus! {

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    /// Intent recorded, nothing sent.
    Prepared,
    /// Bytes may have reached the host.
    Sent,
    /// Host acknowledged every operation.
    Acknowledged,
    /// Transport failed after sending, or the reply was unusable.
    Unknown,
    /// Host reported an incomplete batch or read-back disagreed.
    Partial,
    /// Read-back matched; the base has advanced.
    Confirmed,
    /// Host proved that nothing was applied.
    NotApplied,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    Send,
    AckAll,
    AckPartial,
    /// The host refused before the first write.
    Refused,
    TransportLost,
    StatusApplied,
    StatusNotApplied,
    StatusUnavailable,
    /// Fresh snapshot compared with the planned result. `observable` is false when the
    /// plan has effects a snapshot cannot show (for example a pulse).
    ReadBack { matches: bool, observable: bool },
    /// Process restart: the durable record is reloaded.
    Restart,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Entry {
    pub phase: Phase,
    /// Number of times the write was handed to the transport.
    pub sends: u8,
    pub base_advanced: bool,
}

pub open spec fn wf(e: Entry) -> bool {
    &&& e.sends <= 1
    &&& (e.phase == Phase::Prepared ==> e.sends == 0)
    &&& (e.base_advanced <==> e.phase == Phase::Confirmed)
}

pub fn start() -> (e: Entry)
    ensures wf(e), e.phase == Phase::Prepared
{
    Entry { phase: Phase::Prepared, sends: 0, base_advanced: false }
}

/// Transition; `None` means the event is illegal in this phase and must be refused.
pub fn step(e: Entry, ev: Event) -> (r: Option<Entry>)
    requires
        wf(e),
    ensures
        match r {
            Some(n) => {
                &&& wf(n)
                // only an untouched entry can be sent
                &&& (n.sends != e.sends ==> ev == Event::Send && e.phase == Phase::Prepared)
                // the base advances only on matching read-back with write evidence
                &&& (n.base_advanced && !e.base_advanced ==> {
                    &&& ev is ReadBack && ev->matches
                    &&& (e.phase == Phase::Acknowledged || (e.phase == Phase::Unknown && ev->observable))
                })
                &&& (e.base_advanced ==> n.base_advanced)
            },
            None => true,
        },
{
    let phase = match (e.phase, ev) {
        (Phase::Prepared, Event::Send) => {
            return Some(Entry { phase: Phase::Sent, sends: 1, base_advanced: false });
        },
        (Phase::Prepared, Event::Restart) => Phase::Prepared,
        (Phase::Sent, Event::AckAll) => Phase::Acknowledged,
        (Phase::Sent, Event::AckPartial) => Phase::Partial,
        (Phase::Sent, Event::Refused) => Phase::NotApplied,
        (Phase::Sent, Event::TransportLost) => Phase::Unknown,
        // A crash between send and acknowledgement leaves the outcome unknown.
        (Phase::Sent, Event::Restart) => Phase::Unknown,
        (Phase::Unknown, Event::StatusApplied) => Phase::Acknowledged,
        (Phase::Unknown, Event::StatusNotApplied) => Phase::NotApplied,
        (Phase::Unknown, Event::StatusUnavailable) => Phase::Unknown,
        (Phase::Acknowledged, Event::ReadBack { matches, observable: _ }) => {
            if matches { Phase::Confirmed } else { Phase::Partial }
        },
        (Phase::Unknown, Event::ReadBack { matches, observable }) => {
            if matches && observable { Phase::Confirmed } else { Phase::Unknown }
        },
        (p, Event::Restart) => p,
        _ => return None,
    };
    Some(Entry {
        phase,
        sends: e.sends,
        base_advanced: match phase { Phase::Confirmed => true, _ => false },
    })
}

} // verus!
