//! K1: structural validation of a typed graph slice.

/// Family or capacity that the catalog does not state.
pub const UNKNOWN: u8 = u8::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeRow {
    pub id: u32,
    /// Output family code, or `UNKNOWN`.
    pub family: u8,
    /// Family accepted by wired inputs, or `UNKNOWN`.
    pub input_family: u8,
    /// Number of wired inputs accepted, or `UNKNOWN`.
    pub max_inputs: u8,
    /// Number of output connectors, or `UNKNOWN`.
    pub outputs: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WireRow {
    pub src: u32,
    pub src_out: u8,
    pub dst: u32,
    pub slot: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliceError {
    DuplicateId(usize),
    DanglingSource(usize),
    DanglingTarget(usize),
    FamilyMismatch(usize),
    SlotOutOfRange(usize),
    OutputOutOfRange(usize),
    /// Slots of one node must appear in strictly increasing order: no double writer.
    SlotOrder(usize),
}

fn find(nodes: &[NodeRow], id: u32) -> Option<usize> {
    let mut i = 0;
    while i < nodes.len() {
        if nodes[i].id == id {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Accepts only slices whose every wire is resolved and compatible where known.
/// Unknown properties are accepted here and reported separately by the caller.
pub fn validate_slice(nodes: &[NodeRow], wires: &[WireRow]) -> Result<(), SliceError> {
    let mut i = 0;
    while i < nodes.len() {
        if let Some(first) = find(nodes, nodes[i].id) {
            if first != i {
                return Err(SliceError::DuplicateId(i));
            }
        }
        i += 1;
    }
    let mut w = 0;
    while w < wires.len() {
        let wire = wires[w];
        let src = match find(nodes, wire.src) {
            Some(s) => nodes[s],
            None => return Err(SliceError::DanglingSource(w)),
        };
        let dst = match find(nodes, wire.dst) {
            Some(d) => nodes[d],
            None => return Err(SliceError::DanglingTarget(w)),
        };
        if src.family != UNKNOWN && dst.input_family != UNKNOWN && src.family != dst.input_family {
            return Err(SliceError::FamilyMismatch(w));
        }
        if dst.max_inputs != UNKNOWN && wire.slot >= dst.max_inputs {
            return Err(SliceError::SlotOutOfRange(w));
        }
        if src.outputs != UNKNOWN && wire.src_out >= src.outputs {
            return Err(SliceError::OutputOutOfRange(w));
        }
        let mut p = 0;
        while p < w {
            if wires[p].dst == wire.dst && wires[p].slot >= wire.slot {
                return Err(SliceError::SlotOrder(w));
            }
            p += 1;
        }
        w += 1;
    }
    Ok(())
}
