//! K1. Every size from 0 to 3 nodes and 0 to 3 wires, each with concrete list lengths; 2 slots
//! plus one out-of-range slot value.
use crate::kernel::slice::*;

fn any_node() -> NodeRow {
    let n = NodeRow {
        id: kani::any(),
        family: kani::any(),
        input_family: kani::any(),
        max_inputs: kani::any(),
        outputs: kani::any(),
    };
    kani::assume(n.id < 5);
    kani::assume(n.family < 3 || n.family == UNKNOWN);
    kani::assume(n.input_family < 3 || n.input_family == UNKNOWN);
    kani::assume(n.max_inputs <= 2 || n.max_inputs == UNKNOWN);
    kani::assume(n.outputs <= 2 || n.outputs == UNKNOWN);
    n
}

fn any_wire() -> WireRow {
    let w = WireRow { src: kani::any(), src_out: kani::any(), dst: kani::any(), slot: kani::any() };
    kani::assume(w.src < 5 && w.dst < 5 && w.slot < 3 && w.src_out < 3);
    w
}

/// Accepted if and only if an independently written declarative check holds.
fn accepted_iff_well_formed<const N: usize, const W: usize>() -> Result<(), SliceError> {
    let nodes: [NodeRow; N] = std::array::from_fn(|_| any_node());
    let wires: [WireRow; W] = std::array::from_fn(|_| any_wire());
    let r = validate_slice(&nodes, &wires);

    let mut good = true;
    for i in 0..N {
        for j in 0..N {
            if i < j && nodes[i].id == nodes[j].id {
                good = false;
            }
        }
    }
    for k in 0..W {
        let x = wires[k];
        let mut src_ok = false;
        let mut dst_ok = false;
        for i in 0..N {
            if nodes[i].id == x.src {
                src_ok |= nodes[i].outputs == UNKNOWN || x.src_out < nodes[i].outputs;
            }
            if nodes[i].id == x.dst {
                dst_ok |= nodes[i].max_inputs == UNKNOWN || x.slot < nodes[i].max_inputs;
            }
            for j in 0..N {
                if nodes[i].id == x.src && nodes[j].id == x.dst {
                    let (a, b) = (nodes[i].family, nodes[j].input_family);
                    if a != UNKNOWN && b != UNKNOWN && a != b {
                        good = false;
                    }
                }
            }
        }
        good &= src_ok && dst_ok;
        for p in 0..k {
            if wires[p].dst == x.dst && wires[p].slot >= x.slot {
                good = false;
            }
        }
    }
    assert_eq!(r.is_ok(), good);
    r
}

fn cover_every_outcome(r: Result<(), SliceError>) {
    kani::cover!(r.is_ok(), "accepted");
    kani::cover!(matches!(r, Err(SliceError::DuplicateId(_))), "duplicate id");
    kani::cover!(matches!(r, Err(SliceError::DanglingSource(_))), "dangling source");
    kani::cover!(matches!(r, Err(SliceError::DanglingTarget(_))), "dangling target");
    kani::cover!(matches!(r, Err(SliceError::FamilyMismatch(_))), "family mismatch");
    kani::cover!(matches!(r, Err(SliceError::SlotOutOfRange(_))), "slot range");
    kani::cover!(matches!(r, Err(SliceError::OutputOutOfRange(_))), "output range");
    kani::cover!(matches!(r, Err(SliceError::SlotOrder(_))), "slot order");
}

#[kani::proof]
#[kani::unwind(5)]
fn k1_three_nodes_three_wires() {
    cover_every_outcome(accepted_iff_well_formed::<3, 3>());
}

#[kani::proof]
#[kani::unwind(5)]
fn k1_two_nodes_two_wires() {
    cover_every_outcome(accepted_iff_well_formed::<2, 2>());
}

#[kani::proof]
#[kani::unwind(5)]
fn k1_other_sizes() {
    assert!(accepted_iff_well_formed::<0, 0>().is_ok());
    let _ = accepted_iff_well_formed::<1, 0>();
    let _ = accepted_iff_well_formed::<2, 0>();
    let _ = accepted_iff_well_formed::<3, 0>();
    assert!(accepted_iff_well_formed::<0, 1>().is_err());
    assert!(accepted_iff_well_formed::<0, 2>().is_err());
    assert!(accepted_iff_well_formed::<0, 3>().is_err());
    let one = accepted_iff_well_formed::<1, 1>();
    let _ = accepted_iff_well_formed::<1, 2>();
    let _ = accepted_iff_well_formed::<1, 3>();
    let _ = accepted_iff_well_formed::<2, 1>();
    let _ = accepted_iff_well_formed::<2, 3>();
    let _ = accepted_iff_well_formed::<3, 1>();
    let _ = accepted_iff_well_formed::<3, 2>();
    kani::cover!(one.is_ok(), "a node wired to itself is structurally valid");
}
