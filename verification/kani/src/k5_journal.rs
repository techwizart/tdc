//! K5. Every sequence of 6 events from a fresh entry; the monitor below is independent of `Phase`
//! bookkeeping except to know when an event was accepted.
use crate::kernel::journal::*;

fn any_event() -> Event {
    match kani::any::<u8>() % 10 {
        0 => Event::Send,
        1 => Event::AckAll,
        2 => Event::AckPartial,
        3 => Event::Refused,
        4 => Event::TransportLost,
        5 => Event::StatusApplied,
        6 => Event::StatusNotApplied,
        7 => Event::StatusUnavailable,
        8 => Event::ReadBack { matches: kani::any(), observable: kani::any() },
        _ => Event::Restart,
    }
}

#[kani::proof]
#[kani::unwind(8)]
fn k5_base_needs_evidence_and_no_blind_resend() {
    let mut e = start();
    let mut writes = 0u8;
    let mut lost = false;
    let mut partial = false;
    let mut matched = false;
    for _ in 0..6 {
        let ev = any_event();
        if let Some(n) = step(e, ev) {
            if ev == Event::Send {
                writes += 1;
                assert!(!lost && !partial);
            }
            lost |= ev == Event::TransportLost || (writes == 1 && ev == Event::Restart && e.phase == Phase::Sent);
            // Judged from the evidence, not from the phase the kernel chose.
            partial |= ev == Event::AckPartial
                || (e.phase == Phase::Acknowledged && matches!(ev, Event::ReadBack { matches: false, .. }));
            if let Event::ReadBack { matches: true, .. } = ev {
                matched = true;
            }
            e = n;
        }
        assert!(writes <= 1);
        assert!(!e.base_advanced || (matched && writes == 1));
        assert!(!(partial && e.base_advanced));
    }
    kani::cover!(e.phase == Phase::Confirmed && !lost, "normal confirmation");
    kani::cover!(e.phase == Phase::Confirmed && lost, "recovered by evidence");
    kani::cover!(e.phase == Phase::Partial, "partial");
    kani::cover!(e.phase == Phase::Unknown && writes == 1, "still unknown");
    kani::cover!(e.phase == Phase::NotApplied && lost, "proved not applied");
}
