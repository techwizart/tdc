//! Networks as a bridge reads them, whoever made them: how to arrange one, how good it is, and how it looks.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tdc_layout::{Edge, Graph, Group, Header, Kind, Measure, Node, PAD, arrange, measure, svg};

/// One component with its operators. Boxes are left, bottom, width and height, and `y` grows upwards, as in TouchDesigner.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Network {
    pub path: String,
    pub operators: Vec<Operator>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Operator {
    pub name: String,
    #[serde(rename = "type")]
    pub class: String,
    #[serde(rename = "box")]
    pub area: [i64; 4],
    /// Neighbour, its output, and the input here.
    pub wires: Vec<(String, usize, usize)>,
    pub slots: usize,
    pub outs: usize,
    /// Components from whose bottom a wire leads to the top of this one.
    pub above: Vec<String>,
    pub dock: Option<String>,
    /// Neighbours that a parameter names.
    pub refs: Vec<String>,
    /// Title of an annotation.
    pub note: Option<String>,
    /// It holds operators that may be arranged, or why they may not.
    pub inside: bool,
    pub closed: Option<String>,
    /// Its expressions or code read places, so moving operators may change what it does.
    pub reads_places: bool,
}

/// New boxes by name, for everything that moves.
pub type Boxes = BTreeMap<String, [i64; 4]>;

/// Space between an operator and an annotation that is about it alone.
const CLOSE: i64 = 10;
/// Cost in percent of the present one below which a new layout is worth it.
const BETTER: i64 = 95;
/// Farthest an operator stands from the one that it is docked to.
const NEAR: i64 = 500;

/// Left, top, width and height, with `y` downwards.
fn turned(b: [i64; 4]) -> [i64; 4] {
    [b[0], -b[1] - b[3], b[2], b[3]]
}

fn holds(a: &[i64; 4], b: &[i64; 4]) -> bool {
    let middle = [b[0] + b[2] / 2, b[1] + b[3] / 2];
    (0..2).all(|k| a[k] <= middle[k] && middle[k] <= a[k] + a[k + 2])
}

impl Network {
    fn index(&self) -> BTreeMap<&str, usize> {
        self.operators.iter().enumerate().map(|(i, o)| (o.name.as_str(), i)).collect()
    }

    fn edges(&self) -> Vec<Edge> {
        let index = self.index();
        let mut out = vec![];
        for (to, o) in self.operators.iter().enumerate() {
            // Connectors are spread over the side of a tile.
            let place = |k: usize, of: usize, high: i64| high * (2 * k.min(of.max(1) - 1) as i64 + 1) / (2 * of.max(1) as i64);
            for (from, output, input) in &o.wires {
                let Some(from) = index.get(from.as_str()).copied() else { continue };
                let give = &self.operators[from];
                let ends = [place(*output, give.outs, give.area[3]), place(*input, o.slots, o.area[3])];
                out.push(Edge { from, to, kind: Kind::Wire, ends });
            }
            let middle = |from: usize| [self.operators[from].area[3] / 2, o.area[3] / 2];
            for (names, kind) in [(&o.above, Kind::Under), (&o.refs, Kind::Reference)] {
                for from in names.iter().filter_map(|n| index.get(n.as_str()).copied()) {
                    if !o.wires.iter().any(|w| w.0 == self.operators[from].name) {
                        out.push(Edge { from, to, kind, ends: middle(from) });
                    }
                }
            }
        }
        out
    }

    /// The graph, and which operator is which group in it.
    fn graph(&self) -> (Graph, Vec<usize>) {
        let area: Vec<[i64; 4]> = self.operators.iter().map(|o| turned(o.area)).collect();
        let size = |i: &usize| area[*i][2] * area[*i][3];
        let mut notes: Vec<usize> = (0..area.len()).filter(|i| self.operators[*i].note.is_some()).collect();
        // The largest first, so that the group around another one comes before it.
        notes.sort_by_key(|i| (-size(i), *i));
        let within = |i: usize, among: &[usize]| among.iter().rposition(|n| *n != i && size(n) > size(&i) && holds(&area[*n], &area[i]));
        let mut home: Vec<Option<usize>> = (0..area.len()).map(|i| within(i, &notes)).collect();
        // One that holds nothing is a text, and no group.
        let full: Vec<usize> = notes.iter().enumerate().filter(|(k, _)| home.contains(&Some(*k))).map(|x| *x.1).collect();
        home = (0..area.len()).map(|i| within(i, &full)).collect();
        let index = self.index();
        let mut nodes: Vec<Node> = vec![];
        for (i, o) in self.operators.iter().enumerate() {
            let mut n = Node { size: [area[i][2], area[i][3]], group: home[i], beside: None };
            let apart = |j: usize| [area[i][0] - area[j][0], area[i][1] - area[j][1]];
            if let Some(j) = o.dock.as_deref().and_then(|d| index.get(d)).copied() {
                let by = apart(j);
                n.beside = Some((j, if by.iter().all(|d| d.abs() < NEAR) { by } else { [0, area[j][3] + CLOSE] }));
            } else if o.note.is_some() && !full.contains(&i) {
                // A text belongs to the operator that it nearly touches, and stands above it.
                let gap = |j: usize| {
                    (0..2)
                        .map(|k| (area[j][k] - area[i][k] - area[i][k + 2]).max(area[i][k] - area[j][k] - area[j][k + 2]).max(0))
                        .max()
                        .unwrap_or(0)
                };
                let near = (0..area.len())
                    .filter(|j| *j != i && home[*j] == home[i] && self.operators[*j].note.is_none())
                    .min_by_key(|j| (gap(*j), *j));
                n.beside = near.filter(|j| gap(*j) <= 2 * CLOSE + 20).map(|j| (j, [0, -area[i][3] - CLOSE]));
            }
            if full.contains(&i) {
                n.size = [0, 0];
            }
            nodes.push(n);
        }
        let groups = full.iter().enumerate().map(|(k, i)| {
            // The text of a note keeps the room that it had.
            let first = (0..area.len()).filter(|j| home[*j] == Some(k)).map(|j| area[j][1]).min().unwrap_or(area[*i][1]);
            Group { parent: home[*i], header: Header { title: (first - area[*i][1] - PAD).clamp(40, 600), text: 0, width: 0 } }
        });
        let groups = groups.collect();
        (Graph { nodes, edges: self.edges(), groups }, full)
    }

    /// New boxes, if the network can be read clearly better with them. People know what belongs together, so their order stays where it is as good.
    pub fn improved(&self) -> Option<Boxes> {
        let boxes = self.arranged();
        (self.with(&boxes).measure().cost() * 100 < self.measure().cost() * BETTER).then_some(boxes)
    }

    /// Boxes for everything in the network, where it would stand after sorting.
    pub fn arranged(&self) -> Boxes {
        let (mut g, full) = self.graph();
        // The annotations that are groups take no part as boxes.
        let real: Vec<usize> = (0..g.nodes.len()).filter(|i| !full.contains(i)).collect();
        let number: BTreeMap<usize, usize> = real.iter().enumerate().map(|(k, i)| (*i, k)).collect();
        g.nodes = real
            .iter()
            .map(|i| Node { beside: g.nodes[*i].beside.and_then(|(j, d)| Some((*number.get(&j)?, d))), ..g.nodes[*i].clone() })
            .collect();
        g.edges.retain_mut(|e| match (number.get(&e.from), number.get(&e.to)) {
            (Some(a), Some(b)) => {
                (e.from, e.to) = (*a, *b);
                true
            }
            _ => false,
        });
        let p = arrange(&g);
        let corner = |b: &mut dyn Iterator<Item = [i64; 4]>| b.fold([i64::MAX; 2], |m, b| [m[0].min(b[0]), m[1].min(b[1])]);
        let old = corner(&mut self.operators.iter().map(|o| turned(o.area)));
        let boxes: Vec<(usize, [i64; 4])> = real
            .iter()
            .enumerate()
            .map(|(k, i)| (*i, [p.nodes[k][0], p.nodes[k][1], g.nodes[k].size[0], g.nodes[k].size[1]]))
            .chain(full.iter().copied().zip(p.groups))
            .collect();
        let new = corner(&mut boxes.iter().map(|b| b.1));
        // The left upper corner stays where it was.
        let by = [0, 1].map(|a| if boxes.is_empty() { 0 } else { old[a] - new[a] });
        boxes.into_iter().map(|(i, b)| (self.operators[i].name.clone(), turned([b[0] + by[0], b[1] + by[1], b[2], b[3]]))).collect()
    }

    /// The same network with other boxes.
    pub fn with(&self, boxes: &Boxes) -> Network {
        let mut out = self.clone();
        out.operators.iter_mut().for_each(|o| o.area = boxes.get(&o.name).copied().unwrap_or(o.area));
        out
    }

    pub fn measure(&self) -> Measure {
        // A title may be crossed. A box of no size covers nothing.
        let boxes: Vec<[i64; 4]> = self
            .operators
            .iter()
            .map(|o| if o.note.is_some() { [turned(o.area)[0], turned(o.area)[1], 0, 0] } else { turned(o.area) })
            .collect();
        measure(&boxes, &self.edges())
    }

    pub fn picture(&self) -> String {
        let (_, full) = self.graph();
        let color = |c: &str| {
            let family = ["TOP", "CHOP", "SOP", "POP", "MAT", "DAT", "COMP"].into_iter().find(|f| c.ends_with(f));
            match family {
                Some("TOP") => "#8a7fc4",
                Some("CHOP") => "#7fae5c",
                Some("SOP") => "#6aa6d6",
                Some("POP") => "#5cc0c0",
                Some("MAT") => "#cfc05a",
                Some("DAT") => "#c58ac0",
                _ => "#9a9a9a",
            }
        };
        let look = |i: usize| {
            let o = &self.operators[i];
            let note = o.note.as_deref().unwrap_or(&o.name);
            (turned(o.area), note.to_string(), if o.note.is_some() { "#4a5a70" } else { color(&o.class) }.to_string())
        };
        let boxes: Vec<_> = (0..self.operators.len())
            .map(|i| if full.contains(&i) { ([look(i).0[0], look(i).0[1], 0, 0], String::new(), look(i).2) } else { look(i) })
            .collect();
        let groups: Vec<_> = full.iter().map(|i| look(*i)).collect();
        svg(&boxes, &groups, &self.edges())
    }
}
