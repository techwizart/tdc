//! Columns for connected boxes, and the order in each column.
use crate::{COLUMN, Link, ROW, measure, rows};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

/// A wire counts as much as this many references.
const STRONG: i64 = 8;
/// Rounds over all columns to find a better order.
const SWEEPS: usize = 12;
/// Links that a stand-in in every column between their ends may lead through the picture.
const STANDINS: usize = 40_000;
/// Boxes that always have room in one column.
const FEW: i64 = 8;
/// Boxes from which on fewer layouts are tried, and links at one box that make it a busy one.
const LARGE: usize = 1500;
const BUSY: usize = 5;
/// So many boxes with the same neighbours stay in one column, however high it gets.
const ALIKE: usize = 10;
/// Height that a long link keeps free in the columns on its way.
const LANE: i64 = 24;

/// A step between neighbouring columns: numbers of two cells, distance of the ends from their tops, and weight.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Step {
    pub ends: [usize; 2],
    /// Connectors, and the heights that should be the same.
    pub at: [i64; 2],
    pub line: [i64; 2],
    pub weight: i64,
}

/// A link that passes by other columns.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Way {
    pub ends: [usize; 2],
    pub line: [i64; 2],
    pub first: usize,
    pub count: usize,
    pub weight: i64,
}

/// Cells in columns from left to right. The first are the boxes, the others stand for links that pass by.
#[derive(Clone, Debug, Default)]
pub(crate) struct Columns {
    pub cells: Vec<Vec<usize>>,
    pub high: Vec<i64>,
    pub steps: Vec<Step>,
    /// Links over several columns: their steps, and the first of their stand-ins, which have following numbers.
    pub ways: Vec<Way>,
    /// How many of the cells are boxes.
    pub boxes: usize,
    pub row: i64,
}

impl Columns {
    /// Space between two cells, one above the other.
    pub fn gap(&self, a: usize, b: usize) -> i64 {
        if a < self.boxes && b < self.boxes { self.row } else { ROW / 2 }
    }
}

/// The best of some layouts, which differ in the greatest height of a column.
pub(crate) fn best(sizes: &[[i64; 2]], links: &[Link], row: i64) -> Vec<[i64; 2]> {
    let order = open(sizes.len(), links);
    let level = levels(sizes.len(), links, &order);
    let mut high: BTreeMap<usize, i64> = BTreeMap::new();
    level.iter().zip(sizes).for_each(|(l, s)| *high.entry(*l).or_default() += s[1] + row);
    let (tallest, widest) = (high.values().copied().max().unwrap_or(0), sizes.iter().map(|s| s[1] + row).max().unwrap_or(0));
    let area: i64 = sizes.iter().map(|s| (s[0] + COLUMN) * (s[1] + row)).sum();
    let ideal = (area as f64 / crate::ASPECT).sqrt();
    // Some boxes above each other are no tower.
    let few = FEW * sizes.iter().map(|s| s[1] + row).sum::<i64>() / sizes.len().max(1) as i64;
    let widest = widest.max(few);
    let mut tries: Vec<i64> = vec![i64::MAX];
    tries.extend([0.7, 1.0, 1.4, 2.0, 2.8].map(|f| ((ideal * f) as i64).max(widest)).into_iter().filter(|h| *h < tallest));
    tries.dedup();
    // A large network is not tried in every way.
    if sizes.len() > LARGE {
        tries.truncate(3);
    }
    let mut degree = vec![[0usize; 2]; sizes.len()];
    links.iter().for_each(|l| {
        degree[l.from][0] += 1;
        degree[l.to][1] += 1;
    });
    let busy = |l: &Link| degree[l.from][0].max(degree[l.to][1]) > BUSY;
    let mut best: Option<(i64, Vec<[i64; 2]>)> = None;
    for limit in tries {
        let level = if limit == i64::MAX { level.clone() } else { limited(sizes, links, &order, &level, limit, row) };
        // Either every long wire has a free lane, or those of a box with many others run over what is in between.
        for lanes in [true, false] {
            let free = |l: &Link| lanes || !busy(l);
            if !lanes && !links.iter().any(|l| level[l.from].abs_diff(level[l.to]) > 1 && busy(l)) {
                continue;
            }
            let p = place(columns(sizes, links, &order, &level, row, &free), sizes);
            let cost = measure::cost(sizes, links, &p);
            if best.as_ref().is_none_or(|b| cost < b.0) {
                best = Some((cost, p));
            }
        }
    }
    best.map(|b| b.1).unwrap_or_default()
}

/// A number for each box, so that few and light links lead to a smaller one: Eades, Lin and Smyth. What only feeds comes first and what only
/// takes comes last. In a loop the box goes first that gives most and takes least.
fn open(n: usize, links: &[Link]) -> Vec<usize> {
    let weight = |l: &Link| if l.strong { STRONG } else { 1 };
    let (mut give, mut take) = (vec![0i64; n], vec![0i64; n]);
    let mut near: Vec<Vec<(usize, i64, bool)>> = vec![vec![]; n];
    for l in links {
        give[l.from] += weight(l);
        take[l.to] += weight(l);
        near[l.from].push((l.to, weight(l), true));
        near[l.to].push((l.from, weight(l), false));
    }
    let mut order = vec![usize::MAX; n];
    let (mut first, mut last) = (0, n);
    // Class 2 only gives, class 1 only takes, class 0 is in a loop. Entries that are out of date are passed over.
    let rank = |i: usize, give: &[i64], take: &[i64]| match (give[i], take[i]) {
        (_, 0) => (2, 0),
        (0, _) => (1, 0),
        (g, t) => (0, g - t),
    };
    let mut heap: BinaryHeap<((i32, i64), Reverse<usize>)> = (0..n).map(|i| (rank(i, &give, &take), Reverse(i))).collect();
    while let Some((r, Reverse(i))) = heap.pop() {
        if order[i] != usize::MAX || r != rank(i, &give, &take) {
            continue;
        }
        if r.0 == 1 {
            last -= 1;
            order[i] = last;
        } else {
            order[i] = first;
            first += 1;
        }
        for (j, w, out) in &near[i] {
            if order[*j] == usize::MAX {
                if *out {
                    take[*j] -= w
                } else {
                    give[*j] -= w
                }
                heap.push((rank(*j, &give, &take), Reverse(*j)));
            }
        }
    }
    order
}

/// For each box the boxes at the other ends of its links, with the weight.
type Near = Vec<Vec<(usize, i64)>>;
/// For each cell its neighbours on one side, with the height of the connector there as a share of the cell, and the weight.
type Sides = Vec<Vec<(usize, f64, i64)>>;

/// Links that lead forwards, by the box at one of their ends. A link that opens a loop decides nothing here.
fn forward(n: usize, links: &[Link], order: &[usize]) -> [Near; 2] {
    let (mut before, mut after) = (vec![vec![]; n], vec![vec![]; n]);
    for l in links.iter().filter(|l| order[l.from] < order[l.to]) {
        let w = if l.strong { STRONG } else { 1 };
        before[l.to].push((l.from, w));
        after[l.from].push((l.to, w));
    }
    [before, after]
}

/// Column of each box: as far left as its inputs allow, then to the right as long as that makes the links shorter.
fn levels(n: usize, links: &[Link], order: &[usize]) -> Vec<usize> {
    let [before, after] = forward(n, links, order);
    let mut line: Vec<usize> = (0..n).collect();
    line.sort_by_key(|i| order[*i]);
    let mut level = vec![0usize; n];
    for &i in &line {
        level[i] = before[i].iter().map(|(j, _)| level[*j] + 1).max().unwrap_or(0);
    }
    let sum = |v: &[(usize, i64)]| v.iter().map(|x| x.1).sum::<i64>();
    for _ in 0..4 {
        for &i in line.iter().rev() {
            if let Some(next) = after[i].iter().map(|(j, _)| level[*j]).min()
                && sum(&after[i]) >= sum(&before[i])
            {
                level[i] = level[i].max(next - 1);
            }
        }
        for &i in &line {
            if sum(&before[i]) > sum(&after[i]) {
                level[i] = before[i].iter().map(|(j, _)| level[*j] + 1).max().unwrap_or(0);
            }
        }
    }
    level
}

/// For each box the first one with the same neighbours on both sides, and how many of them there are.
fn alike(before: &Near, after: &Near) -> Vec<(usize, usize)> {
    let key = |i: usize| [&before[i], &after[i]].map(|v| v.iter().map(|x| x.0).collect::<BTreeSet<_>>());
    let mut same: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    (0..before.len()).for_each(|i| same.entry(key(i)).or_default().push(i));
    let mut out = vec![(0, 1); before.len()];
    for ([a, b], v) in same {
        // What has no neighbours at all is not parallel to anything.
        let count = if a.is_empty() && b.is_empty() { 1 } else { v.len() };
        v.iter().for_each(|i| out[*i] = (if count == 1 { *i } else { v[0] }, count));
    }
    out
}

/// What feeds a box is next, once all its readers have a place. The first one is taken first.
fn release(i: usize, before: &Near, open: &mut [usize], stack: &mut Vec<usize>) {
    let mut ready: Vec<usize> = vec![];
    for (j, _) in &before[i] {
        open[*j] -= 1;
        if open[*j] == 0 {
            ready.push(*j);
        }
    }
    ready.sort_by_key(|j| Reverse(*j));
    stack.extend(ready);
}

/// Columns that are not higher than `limit`, filled from the right. A box comes with everything that leads only to it, so a branch that finds no
/// room in the last columns stands as a whole further left. Coffman and Graham do the same, one box at a time.
fn limited(sizes: &[[i64; 2]], links: &[Link], order: &[usize], level: &[usize], limit: i64, row: i64) -> Vec<usize> {
    let n = sizes.len();
    let [before, after] = forward(n, links, order);
    let last = level.iter().copied().max().unwrap_or(0);
    let mut open: Vec<usize> = after.iter().map(Vec::len).collect();
    let (mut from_right, mut load) = (vec![0usize; n], vec![0i64; last + 1]);
    let mut starts: Vec<usize> = (0..n).filter(|i| open[*i] == 0).collect();
    starts.sort_by_key(|i| (Reverse(level[*i]), *i));
    // Parallel branches read as one thing, so the first of them looks for room for all, and the others follow it.
    let alike = alike(&before, &after);
    let mut column: BTreeMap<usize, usize> = BTreeMap::new();
    for s in starts {
        let mut stack = vec![s];
        while let Some(i) = stack.pop() {
            let next = after[i].iter().map(|(j, _)| from_right[*j] + 1).max();
            let mut at = next.unwrap_or(last - level[i]);
            let team = alike[i].1.min(ALIKE + 1);
            let high = (sizes[i][1] + row) * if team <= ALIKE { team as i64 } else { 1 };
            if team <= ALIKE
                && let Some(k) = column.get(&alike[i].0)
            {
                from_right[i] = *k;
                release(i, &before, &mut open, &mut stack);
                continue;
            }
            while load.get(at).is_some_and(|l| *l > 0 && l + high > limit) {
                at += 1;
            }
            if at >= load.len() {
                load.resize(at + 1, 0);
            }
            load[at] += high;
            from_right[i] = at;
            column.insert(alike[i].0, at);
            release(i, &before, &mut open, &mut stack);
        }
    }
    let most = from_right.iter().copied().max().unwrap_or(0);
    from_right.into_iter().map(|r| most - r).collect()
}

/// Places for boxes in given columns.
fn place(mut c: Columns, sizes: &[[i64; 2]]) -> Vec<[i64; 2]> {
    sort(&mut c);
    let top = rows::rows(&c);
    let mut out = vec![[0, 0]; sizes.len()];
    let mut x = 0;
    let mut spread = vec![0i64; c.cells.len()];
    let mut column = vec![0; c.high.len()];
    c.cells.iter().enumerate().for_each(|(k, v)| v.iter().for_each(|i| column[*i] = k));
    for s in &c.steps {
        let [a, b] = s.ends;
        let far = (top[a] + s.at[0] - top[b] - s.at[1]).abs();
        spread[column[a]] = spread[column[a]].max(far);
    }
    for (k, cells) in c.cells.iter().enumerate() {
        let wide = cells.iter().filter(|i| **i < c.boxes).map(|i| sizes[*i][0]).max().unwrap_or(0);
        cells.iter().filter(|i| **i < c.boxes).for_each(|i| out[*i] = [x, top[*i]]);
        // Steep wires need room to turn.
        x += wide + COLUMN + (spread[k] / 16).min(COLUMN);
    }
    out
}

/// Boxes and stand-ins by column, in the order in which a walk against the wires finds them.
fn columns(sizes: &[[i64; 2]], links: &[Link], order: &[usize], level: &[usize], row: i64, free: &dyn Fn(&Link) -> bool) -> Columns {
    let n = sizes.len();
    let most = level.iter().copied().max().unwrap_or(0);
    let mut c =
        Columns { cells: vec![vec![]; most + 1], high: sizes.iter().map(|s| s[1]).collect(), steps: vec![], ways: vec![], boxes: n, row };
    let mut column: Vec<usize> = level.to_vec();
    let mut rest = STANDINS;
    for l in links.iter().filter(|l| level[l.from] != level[l.to]) {
        let ahead = order[l.from] < order[l.to];
        let turn = |v: [i64; 2]| if level[l.from] < level[l.to] { v } else { [v[1], v[0]] };
        let ([ya, yb], [la, lb]) = (turn(l.ends), turn(l.line));
        let (a, b) = if level[l.from] < level[l.to] { (l.from, l.to) } else { (l.to, l.from) };
        let between = level[b] - level[a] - 1;
        let weight = if l.strong && ahead { STRONG } else { 1 };
        if between > rest || !l.strong && between > 3 {
            continue;
        }
        if between > 0 && !free(l) {
            c.ways.push(Way { ends: [a, b], line: [la, lb], first: 0, count: 0, weight });
            continue;
        }
        rest -= between;
        if between > 0 {
            c.ways.push(Way { ends: [a, b], line: [la, lb], first: c.high.len(), count: between, weight });
        }
        let (mut from, mut at, mut line) = (a, ya, la);
        for k in 0..between {
            let i = c.high.len();
            c.high.push(if l.strong { LANE } else { 0 });
            column.push(level[a] + 1 + k);
            let middle = c.high[i] / 2;
            c.steps.push(Step { ends: [from, i], at: [at, middle], line: [line, middle], weight });
            (from, at, line) = (i, middle, middle);
        }
        c.steps.push(Step { ends: [from, b], at: [at, yb], line: [line, lb], weight });
    }
    // Neighbours in the picture were neighbours on the walk.
    let mut near: Vec<Vec<usize>> = vec![vec![]; c.high.len()];
    let mut feeds = vec![false; c.high.len()];
    for s in &c.steps {
        near[s.ends[1]].push(s.ends[0]);
        near[s.ends[0]].push(s.ends[1]);
        feeds[s.ends[0]] = true;
    }
    let mut seen = vec![false; c.high.len()];
    let mut starts: Vec<usize> = (0..n).filter(|i| !feeds[*i]).collect();
    starts.sort_by_key(|i| (Reverse(level[*i]), *i));
    for s in starts.into_iter().chain(0..n) {
        let mut stack = vec![s];
        while let Some(i) = stack.pop() {
            if std::mem::replace(&mut seen[i], true) {
                continue;
            }
            c.cells[column[i]].push(i);
            stack.extend(near[i].iter().rev().filter(|j| !seen[**j]));
        }
    }
    c
}

/// Orders every column so that few steps cross: each cell goes to the mean place of its neighbours, back and forth, and then neighbours change places
/// as long as that helps.
fn sort(c: &mut Columns) {
    let mut at = vec![[0usize; 2]; c.high.len()];
    let index = |cells: &[Vec<usize>], at: &mut Vec<[usize; 2]>| {
        cells.iter().enumerate().for_each(|(k, v)| v.iter().enumerate().for_each(|(p, i)| at[*i] = [k, p]));
    };
    index(&c.cells, &mut at);
    let mut sides: [Sides; 2] = [vec![vec![]; c.high.len()], vec![vec![]; c.high.len()]];
    // Several wires at one box keep the order of its connectors.
    let share = |i: usize, y: i64| (y as f64 / c.high[i].max(1) as f64).clamp(0.0, 1.0) * 0.8;
    for s in &c.steps {
        let [a, b] = s.ends;
        sides[0][b].push((a, share(a, s.at[0]), s.weight));
        sides[1][a].push((b, share(b, s.at[1]), s.weight));
    }
    let mut by: Vec<Vec<Step>> = vec![vec![]; c.cells.len()];
    c.steps.iter().for_each(|s| by[at[s.ends[0]][0]].push(*s));
    let high = c.high.clone();
    let count = |at: &[[usize; 2]], steps: &[Step]| crossings(at, steps, &high);
    let total = |at: &[[usize; 2]]| by.iter().map(|s| count(at, s)).sum::<i64>();
    let mut best = (total(&at), c.cells.clone());
    for round in 0..SWEEPS {
        if best.0 == 0 {
            break;
        }
        let side = round % 2;
        let columns: Vec<usize> =
            if side == 0 { (1..c.cells.len()).collect() } else { (0..c.cells.len().saturating_sub(1)).rev().collect() };
        for k in columns {
            let mean = |i: usize| {
                let v = &sides[side][i];
                let w: i64 = v.iter().map(|x| x.2).sum();
                if w == 0 { at[i][1] as f64 } else { v.iter().map(|x| (at[x.0][1] as f64 + x.1) * x.2 as f64).sum::<f64>() / w as f64 }
            };
            let mut keyed: Vec<(f64, usize)> = c.cells[k].iter().map(|i| (mean(*i), *i)).collect();
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
            c.cells[k] = keyed.into_iter().map(|x| x.1).collect();
            c.cells[k].iter().enumerate().for_each(|(p, i)| at[*i] = [k, p]);
        }
        swap(c, &mut at, &sides);
        let now = total(&at);
        if now < best.0 {
            best = (now, c.cells.clone());
        }
    }
    c.cells = best.1;
}

/// Neighbours in a column change places where fewer steps cross then.
fn swap(c: &mut Columns, at: &mut [[usize; 2]], sides: &[Sides; 2]) {
    let crossed = |at: &[[usize; 2]], a: usize, b: usize| {
        // Crossings with `a` above `b`, minus those the other way round.
        let mut sum = 0;
        for side in sides {
            if side[a].len() * side[b].len() > 4096 {
                continue;
            }
            for x in &side[a] {
                for y in &side[b] {
                    let (p, q) = (at[x.0][1] as f64 + x.1, at[y.0][1] as f64 + y.1);
                    sum += x.2 * y.2 * (i64::from(p > q) - i64::from(p < q));
                }
            }
        }
        sum
    };
    for _ in 0..3 {
        let mut moved = false;
        for k in 0..c.cells.len() {
            for p in 1..c.cells[k].len() {
                let (a, b) = (c.cells[k][p - 1], c.cells[k][p]);
                if crossed(at, a, b) > 0 {
                    c.cells[k].swap(p - 1, p);
                    (at[a][1], at[b][1]) = (p, p - 1);
                    moved = true;
                }
            }
        }
        if !moved {
            break;
        }
    }
}

/// Weight of the crossings between two columns, counted with a tree of sums.
fn crossings(at: &[[usize; 2]], steps: &[Step], high: &[i64]) -> i64 {
    let key = |i: usize, y: i64| (at[i][1], (y * 1000) / high[i].max(1));
    let mut v: Vec<_> = steps.iter().map(|s| (key(s.ends[0], s.at[0]), key(s.ends[1], s.at[1]), s.weight)).collect();
    v.sort_unstable();
    let mut ends: Vec<_> = v.iter().map(|x| x.1).collect();
    ends.sort_unstable();
    ends.dedup();
    let mut tree = vec![0i64; ends.len() + 1];
    let (mut sum, mut all, mut k) = (0, 0, 0);
    while k < v.len() {
        // Steps from the same place do not cross.
        let same = v[k..].iter().take_while(|x| x.0 == v[k].0).count();
        for x in &v[k..k + same] {
            let mut i = ends.partition_point(|e| *e <= x.1);
            let mut below = 0;
            while i > 0 {
                below += tree[i];
                i &= i - 1;
            }
            sum += (all - below) * x.2;
        }
        for x in &v[k..k + same] {
            let mut i = ends.partition_point(|e| *e < x.1) + 1;
            while i < tree.len() {
                tree[i] += x.2;
                i += i & i.wrapping_neg();
            }
            all += x.2;
        }
        k += same;
    }
    sum
}
