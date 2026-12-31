//! How well a network can be read, in numbers.
use crate::{ASPECT, Edge, Kind, Link, overlap};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// Straight pieces that stand for the curve of a wire.
const PIECES: usize = 10;
/// Side of the squares in which wires look for each other.
const SQUARE: i64 = 400;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Measure {
    pub operators: usize,
    pub wires: usize,
    pub references: usize,
    /// Pairs of wires that cross.
    pub crossings: usize,
    /// How often a wire passes over an operator that it does not belong to.
    pub covered: usize,
    /// Wires that lead to the left.
    pub backward: usize,
    /// References whose source stands behind its reader.
    pub backward_references: usize,
    /// Pairs of operators that cover each other.
    pub overlaps: usize,
    /// Mean length of a wire, and of a reference.
    pub wire_length: i64,
    pub reference_length: i64,
    /// Share of the wires that run level, in percent.
    pub level: usize,
    /// Width and height of the whole.
    pub size: [i64; 2],
    /// Share of the area that operators fill, in percent.
    pub filled: usize,
    /// As many tiles of the usual size cover the same area as the operators.
    #[serde(skip)]
    pub tiles: f64,
}

type Point = [f64; 2];

/// The curve of a wire, which leaves to the right and arrives from the left.
fn curve(boxes: &[[i64; 4]], e: &Edge) -> [Point; 4] {
    let (a, b) = (boxes[e.from], boxes[e.to]);
    let from = [(a[0] + a[2]) as f64, (a[1] + e.ends[0]) as f64];
    let to = [b[0] as f64, (b[1] + e.ends[1]) as f64];
    let turn = ((to[0] - from[0]).abs() / 2.0).clamp(30.0, 400.0);
    [from, [from[0] + turn, from[1]], [to[0] - turn, to[1]], to]
}

pub(crate) fn path(boxes: &[[i64; 4]], e: &Edge) -> String {
    let c = curve(boxes, e);
    format!("M{:.0} {:.0}C{:.0} {:.0} {:.0} {:.0} {:.0} {:.0}", c[0][0], c[0][1], c[1][0], c[1][1], c[2][0], c[2][1], c[3][0], c[3][1])
}

fn pieces(c: &[Point; 4]) -> Vec<Point> {
    let at = |t: f64| {
        let u = 1.0 - t;
        let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
        [0, 1].map(|a| (0..4).map(|k| w[k] * c[k][a]).sum())
    };
    (0..=PIECES).map(|k| at(k as f64 / PIECES as f64)).collect()
}

fn crosses(a: &[Point], b: &[Point]) -> bool {
    // A corner that lies on the other wire counts for one side, so that a crossing right there is neither missed nor counted twice.
    let side = |p: Point, q: Point, r: Point| (q[0] - p[0]) * (r[1] - p[1]) >= (q[1] - p[1]) * (r[0] - p[0]);
    let (p, q, r, s) = (a[0], a[1], b[0], b[1]);
    side(p, q, r) != side(p, q, s) && side(r, s, p) != side(r, s, q)
}

/// Whether a straight piece goes through a box, but not only along its border.
fn passes(p: &[Point], b: &[i64; 4]) -> bool {
    let (mut from, mut to) = (0.0f64, 1.0f64);
    for a in 0..2 {
        let (low, high) = (b[a] as f64 + 4.0, (b[a] + b[a + 2]) as f64 - 4.0);
        let d = p[1][a] - p[0][a];
        if d.abs() < 1e-9 {
            if p[0][a] <= low || p[0][a] >= high {
                return false;
            }
            continue;
        }
        let (x, y) = ((low - p[0][a]) / d, (high - p[0][a]) / d);
        (from, to) = (from.max(x.min(y)), to.min(x.max(y)));
    }
    from < to
}

/// Squares that a straight piece or a box touches.
fn squares(low: Point, high: Point) -> impl Iterator<Item = (i64, i64)> {
    let k = |v: f64| (v as i64).div_euclid(SQUARE);
    let (x, y) = (k(low[0])..=k(high[0]), k(low[1])..=k(high[1]));
    x.flat_map(move |x| y.clone().map(move |y| (x, y)))
}

/// Boxes are left, top, width and height.
pub fn measure(boxes: &[[i64; 4]], edges: &[Edge]) -> Measure {
    let wires: Vec<&Edge> = edges.iter().filter(|e| e.kind == Kind::Wire).collect();
    let named: Vec<&Edge> = edges.iter().filter(|e| e.kind == Kind::Reference).collect();
    let lines: Vec<Vec<Point>> = wires.iter().map(|e| pieces(&curve(boxes, e))).collect();
    // Pieces of wires, and boxes.
    type Square = (Vec<(usize, usize)>, Vec<usize>);
    let mut grid: BTreeMap<(i64, i64), Square> = BTreeMap::new();
    for (i, l) in lines.iter().enumerate() {
        for k in 0..PIECES {
            let (p, q) = (l[k], l[k + 1]);
            let ends = [0, 1].map(|a| (p[a].min(q[a]), p[a].max(q[a])));
            squares([ends[0].0, ends[1].0], [ends[0].1, ends[1].1]).for_each(|s| grid.entry(s).or_default().0.push((i, k)));
        }
    }
    for (i, b) in boxes.iter().enumerate() {
        let (low, high) = ([b[0] as f64, b[1] as f64], [(b[0] + b[2]) as f64, (b[1] + b[3]) as f64]);
        squares(low, high).for_each(|s| grid.entry(s).or_default().1.push(i));
    }
    let (mut crossed, mut covered, mut over) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for (parts, here) in grid.values() {
        for (n, (i, k)) in parts.iter().enumerate() {
            let a = &lines[*i][*k..*k + 2];
            for (j, m) in &parts[n + 1..] {
                let (e, f) = (wires[*i], wires[*j]);
                // Wires with a common end only part there.
                if i != j
                    && e.from != f.from
                    && e.to != f.to
                    && !crossed.contains(&(*i.min(j), *i.max(j)))
                    && crosses(a, &lines[*j][*m..*m + 2])
                {
                    crossed.insert((*i.min(j), *i.max(j)));
                }
            }
            for b in here {
                if *b != wires[*i].from && *b != wires[*i].to && !covered.contains(&(*i, *b)) && passes(a, &boxes[*b]) {
                    covered.insert((*i, *b));
                }
            }
        }
        for (n, i) in here.iter().enumerate() {
            over.extend(here[n + 1..].iter().filter(|j| overlap(&boxes[*i], &boxes[**j])).map(|j| (*i, *j)));
        }
    }
    let ends = |e: &Edge| {
        let c = curve(boxes, e);
        [c[3][0] - c[0][0], c[3][1] - c[0][1]]
    };
    let mean = |v: &[&Edge]| v.iter().map(|e| ends(e)).map(|d| d[0].hypot(d[1])).sum::<f64>() / v.len().max(1) as f64;
    let size = [0, 1].map(|a| boxes.iter().map(|b| b[a] + b[a + 2]).max().unwrap_or(0) - boxes.iter().map(|b| b[a]).min().unwrap_or(0));
    let full: i64 = boxes.iter().map(|b| b[2] * b[3]).sum();
    let share = |a: usize, b: usize| (a * 100).checked_div(b).unwrap_or(100);
    Measure {
        operators: boxes.len(),
        wires: wires.len(),
        references: named.len(),
        crossings: crossed.len(),
        covered: covered.len(),
        backward: wires.iter().filter(|e| ends(e)[0] < 0.0).count(),
        backward_references: named.iter().filter(|e| ends(e)[0] < 0.0).count(),
        overlaps: over.len(),
        wire_length: mean(&wires) as i64,
        reference_length: mean(&named) as i64,
        level: share(wires.iter().filter(|e| ends(e)[1].abs() <= 30.0).count(), wires.len()),
        size,
        tiles: full as f64 / (130.0 * 90.0),
        filled: share(full as usize, (size[0] * size[1]).max(1) as usize),
    }
}

impl Measure {
    /// One number to compare layouts of the same network, in units of the editor. Less is better.
    pub fn cost(&self) -> i64 {
        let length = self.wire_length * self.wires as i64 + self.reference_length * self.references as i64 / 4;
        // A wire that runs over a box looks like one that ends there, which is worse than two that cross.
        let faults =
            250 * self.crossings + 1000 * self.covered + 1000 * self.backward + 150 * self.backward_references + 5000 * self.overlaps;
        // The side of the window in which all of it can be seen.
        let window = (self.size[0] as f64).max(self.size[1] as f64 * ASPECT);
        length + faults as i64 + (window * self.tiles.sqrt() * 2.0) as i64
    }
}

pub(crate) fn cost(sizes: &[[i64; 2]], links: &[Link], at: &[[i64; 2]]) -> i64 {
    let boxes: Vec<[i64; 4]> = sizes.iter().zip(at).map(|(s, p)| [p[0], p[1], s[0], s[1]]).collect();
    let kind = |l: &Link| if l.strong { Kind::Wire } else { Kind::Reference };
    let edges: Vec<Edge> = links.iter().map(|l| Edge { from: l.from, to: l.to, kind: kind(l), ends: l.ends }).collect();
    measure(&boxes, &edges).cost()
}
