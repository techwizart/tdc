//! Heights for ordered columns. Cells that should stand in one line become a block, as with Brandes and Köpf, and the blocks then move to where their
//! links pull them, as far as their neighbours let them.
use crate::layered::Columns;

/// Top of every cell.
pub(crate) fn rows(c: &Columns) -> Vec<i64> {
    let mut best: Option<(i64, Vec<i64>)> = None;
    for (right, down) in [(false, false), (false, true), (true, false), (true, true)] {
        let top = relaxed(c, &blocks(c, right, down));
        let bent: i64 = c.steps.iter().map(|s| s.weight * (top[s.ends[0]] + s.line[0] - top[s.ends[1]] - s.line[1]).abs()).sum();
        let low = (0..c.boxes).map(|i| top[i] + c.high[i]).max().unwrap_or(0) - top[..c.boxes].iter().min().unwrap_or(&0);
        let cost = bent + low * 4;
        if best.as_ref().is_none_or(|b| cost < b.0) {
            best = Some((cost, top));
        }
    }
    let mut top = best.map(|b| b.1).unwrap_or_default();
    let first = top[..c.boxes].iter().copied().min().unwrap_or(0);
    top.iter_mut().for_each(|y| *y -= first);
    top
}

/// Block of every cell, and its place in the block.
struct Blocks {
    of: Vec<usize>,
    shift: Vec<i64>,
    members: Vec<Vec<usize>>,
}

/// Lines each cell up with the middle one of its neighbours on one side, if no other line is crossed by that.
fn blocks(c: &Columns, right: bool, down: bool) -> Blocks {
    let n = c.high.len();
    let mut at = vec![0; n];
    c.cells.iter().for_each(|v| v.iter().enumerate().for_each(|(p, i)| at[*i] = p));
    // Neighbours on the side that is read, with the shift that makes the link level.
    let mut near: Vec<Vec<(usize, i64, i64)>> = vec![vec![]; n];
    for s in &c.steps {
        let ([a, b], [ya, yb]) = (s.ends, s.line);
        if right { near[a].push((b, yb - ya, s.weight)) } else { near[b].push((a, ya - yb, s.weight)) }
    }
    // One with several branches stands level with the middle one, not with the first that comes.
    let mut fan: Vec<Vec<(usize, usize)>> = vec![vec![]; n];
    for (i, v) in near.iter().enumerate() {
        v.iter().for_each(|x| fan[x.0].push((at[i], i)));
    }
    fan.iter_mut().for_each(|v| {
        v.sort_unstable();
        v.dedup();
    });
    let central = |j: usize, i: usize| {
        let v = &fan[j];
        v.len() < 3 || v.iter().position(|x| x.1 == i).is_some_and(|p| (2 * p + 1).abs_diff(v.len()) <= 1)
    };
    let mut lead: Vec<usize> = (0..n).collect();
    let mut shift = vec![0i64; n];
    let mut taken = vec![false; n];
    let columns: Vec<usize> = if right { (0..c.cells.len()).rev().collect() } else { (0..c.cells.len()).collect() };
    for k in columns {
        let cells: Vec<usize> = if down { c.cells[k].iter().rev().copied().collect() } else { c.cells[k].clone() };
        // Links that pass by go first: they are long, so a bend in them is seen most.
        let pass = |i: usize| i >= c.boxes && near[i].iter().any(|x| x.0 >= c.boxes);
        let fixed: Vec<(usize, usize)> = cells.iter().filter(|i| pass(**i)).map(|i| (at[near[*i][0].0], at[*i])).collect();
        let crosses = |a: usize, b: usize| fixed.iter().any(|(p, q)| (a < *p) != (b < *q) && a != *p && b != *q);
        let mut limit: Option<usize> = None;
        for i in cells {
            let mut v = near[i].clone();
            if v.is_empty() {
                continue;
            }
            v.sort_by_key(|x| (at[x.0], x.1));
            let half: i64 = v.iter().map(|x| x.2).sum::<i64>();
            let mut sum = 0;
            let middle = v.iter().position(|x| {
                sum += x.2;
                sum * 2 >= half
            });
            let middle = middle.unwrap_or(0);
            // The middle one, or one beside it.
            let mut tries: Vec<usize> = (0..v.len()).collect();
            tries.sort_by_key(|p| (p.abs_diff(middle), if down { usize::MAX - p } else { *p }));
            for p in tries.into_iter().take(3) {
                let (j, by, _) = v[p];
                let free = limit.is_none_or(|l| if down { at[j] < l } else { at[j] > l });
                if free && !taken[j] && central(j, i) && (pass(i) || !crosses(at[j], at[i])) {
                    lead[i] = lead[j];
                    shift[i] = shift[j] + by;
                    taken[j] = true;
                    limit = Some(at[j]);
                    break;
                }
            }
        }
    }
    // A long wire is one curve. Unless it is level, its stand-ins stand where the curve goes and not in line with one end.
    for w in &c.ways {
        if lead[w.ends[0]] != lead[w.ends[1]] {
            (w.first..w.first + w.count).for_each(|i| (lead[i], shift[i]) = (i, 0));
        }
    }
    let mut number = vec![usize::MAX; n];
    let mut members: Vec<Vec<usize>> = vec![];
    let mut of = vec![0; n];
    for i in c.cells.iter().flatten() {
        if number[lead[*i]] == usize::MAX {
            number[lead[*i]] = members.len();
            members.push(vec![]);
        }
        of[*i] = number[lead[*i]];
        members[of[*i]].push(*i);
    }
    Blocks { of, shift, members }
}

/// Places for blocks: first as high as they go, then each where its links want it.
fn relaxed(c: &Columns, b: &Blocks) -> Vec<i64> {
    let m = b.members.len();
    // Which cell stands above and below each one.
    let (mut up, mut below) = (vec![None; c.high.len()], vec![None; c.high.len()]);
    for v in &c.cells {
        for w in v.windows(2) {
            up[w[1]] = Some(w[0]);
            below[w[0]] = Some(w[1]);
        }
    }
    // Distance that block `q` keeps from the block above it: top(q) - top(p).
    let apart = |i: usize, j: usize| b.shift[i] + c.high[i] + c.gap(i, j) - b.shift[j];
    let mut waits = vec![0usize; m];
    let mut next: Vec<Vec<(usize, i64)>> = vec![vec![]; m];
    for (i, j) in below.iter().enumerate().filter_map(|(i, j)| Some((i, (*j)?))) {
        if b.of[i] != b.of[j] {
            next[b.of[i]].push((b.of[j], apart(i, j)));
            waits[b.of[j]] += 1;
        }
    }
    let mut y = vec![0i64; m];
    let mut line: Vec<usize> = (0..m).filter(|q| waits[*q] == 0).collect();
    let mut k = 0;
    while k < line.len() {
        let q = line[k];
        for (r, d) in &next[q] {
            y[*r] = y[*r].max(y[q] + d);
            waits[*r] -= 1;
            if waits[*r] == 0 {
                line.push(*r);
            }
        }
        k += 1;
    }
    let mut pulls: Vec<Vec<(usize, i64, i64)>> = vec![vec![]; m];
    let direct = c.steps.iter().filter(|s| s.ends.iter().all(|i| *i < c.boxes)).map(|s| (s.ends, s.line, s.weight));
    for ([a, e], [ya, ye], weight) in direct.chain(c.ways.iter().map(|w| (w.ends, w.line, w.weight))) {
        let (p, q) = (b.of[a], b.of[e]);
        if p != q {
            // Where q would have to stand for a level link, seen from p.
            let d = b.shift[a] + ya - b.shift[e] - ye;
            pulls[q].push((p, d, weight));
            pulls[p].push((q, -d, weight));
        }
    }
    // A stand-in on its own goes to the height that the curve has there.
    let mut on: Vec<Option<(usize, f64)>> = vec![None; m];
    for (k, w) in c.ways.iter().enumerate() {
        for j in (0..w.count).filter(|j| b.members[b.of[w.first + j]].len() == 1) {
            let t = (j + 1) as f64 / (w.count + 1) as f64;
            on[b.of[w.first + j]] = Some((k, t * t * (3.0 - 2.0 * t)));
        }
    }
    let mut order: Vec<usize> = line;
    for _ in 0..24 {
        let mut moved = false;
        for q in &order {
            let q = *q;
            if pulls[q].is_empty() && on[q].is_none() {
                continue;
            }
            let mut wish: Vec<(i64, i64)> = pulls[q].iter().map(|(p, d, w)| (y[*p] + d, *w)).collect();
            wish.sort_unstable();
            let half: i64 = wish.iter().map(|x| x.1).sum();
            let mut sum = 0;
            let mut target = wish.first().map_or(0, |w| w.0);
            for (k, (v, w)) in wish.iter().enumerate() {
                sum += w;
                if sum * 2 >= half {
                    // Between two equal pulls it stands in the middle.
                    target = if sum * 2 == half { (v + wish[k + 1].0) / 2 } else { *v };
                    break;
                }
            }
            if let Some((k, share)) = on[q] {
                let w = &c.ways[k];
                let [from, to] = [0, 1].map(|e| y[b.of[w.ends[e]]] + b.shift[w.ends[e]] + w.line[e]);
                target = from + ((to - from) as f64 * share) as i64 - c.high[b.members[q][0]] / 2;
            }
            let (mut low, mut high) = (i64::MIN, i64::MAX);
            for i in &b.members[q] {
                if let Some(u) = up[*i] {
                    low = low.max(y[b.of[u]] + apart(u, *i));
                }
                if let Some(d) = below[*i] {
                    high = high.min(y[b.of[d]] - apart(*i, d));
                }
            }
            let to = target.min(high).max(low);
            moved |= to != y[q];
            y[q] = to;
        }
        if !moved {
            break;
        }
        order.reverse();
    }
    (0..c.high.len()).map(|i| y[b.of[i]] + b.shift[i]).collect()
}
