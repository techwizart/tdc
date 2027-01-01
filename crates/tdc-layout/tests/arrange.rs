//! What holds for every layout, tried on graphs by hand and on random ones.
use tdc_layout::{Edge, Graph, Group, Header, Kind, Measure, Node, PAD, Placed, arrange, boxes, insert, measure, overlap, svg};

const TILE: [i64; 2] = [130, 90];

fn node(group: Option<usize>) -> Node {
    Node { size: TILE, group, beside: None }
}

fn edge(from: usize, to: usize, kind: Kind) -> Edge {
    Edge { from, to, kind, ends: [45, 45] }
}

fn wires(n: usize, list: &[(usize, usize)]) -> Graph {
    Graph { nodes: vec![node(None); n], edges: list.iter().map(|(a, b)| edge(*a, *b, Kind::Wire)).collect(), groups: vec![] }
}

/// The layout, after the rules for all of them.
fn placed(g: &Graph) -> (Placed, Measure) {
    let p = arrange(g);
    assert_eq!(p, arrange(g), "the same every time");
    let all = boxes(g, &p);
    for (i, a) in all.iter().enumerate() {
        assert!(all[..i].iter().all(|b| !overlap(a, b)), "box {i} covers another one");
        let mut home = g.nodes[i].group;
        while let Some(k) = home {
            let b = p.groups[k];
            assert!(
                b[0] + PAD <= a[0] && a[0] + a[2] + PAD <= b[0] + b[2] && b[1] + PAD <= a[1] && a[1] + a[3] + PAD <= b[1] + b[3],
                "box {i} in group {k}"
            );
            home = g.groups[k].parent;
        }
        // Nothing that belongs elsewhere stands in a group.
        let inside = |k: usize| std::iter::successors(g.nodes[i].group, |k| g.groups[*k].parent).any(|j| j == k);
        assert!((0..g.groups.len()).all(|k| inside(k) || !overlap(a, &p.groups[k])), "box {i} stands in a strange group");
    }
    let m = measure(&all, &g.edges);
    assert_eq!(m.overlaps, 0);
    (p, m)
}

#[test]
fn chains_are_straight_and_run_to_the_right() {
    let (p, m) = placed(&wires(5, &[(3, 1), (1, 4), (4, 0), (0, 2)]));
    assert!([3, 1, 4, 0, 2].windows(2).all(|w| p.nodes[w[0]][0] < p.nodes[w[1]][0]));
    assert_eq!((m.level, m.crossings, m.backward), (100, 0, 0));
    // Two branches that part and meet again stand above each other, and both are level inside.
    let (p, m) = placed(&wires(6, &[(0, 1), (1, 2), (0, 3), (3, 4), (2, 5), (4, 5)]));
    assert!(p.nodes[1][1] == p.nodes[2][1] && p.nodes[3][1] == p.nodes[4][1] && p.nodes[1][0] == p.nodes[3][0]);
    assert_eq!((m.crossings, m.covered), (0, 0));
}

/// The case that made towers: many branches that end in one operator.
#[test]
fn many_parallel_branches_make_no_tower() {
    for (many, long) in [(12, 1), (45, 2), (200, 1), (100, 3)] {
        let list: Vec<(usize, usize)> =
            (0..many).flat_map(|b| (0..long).map(move |k| (1 + b * long + k, if k + 1 == long { 0 } else { 2 + b * long + k }))).collect();
        let (_, m) = placed(&wires(1 + many * long, &list));
        let [wide, high] = m.size;
        assert!(high < 5 * wide && wide < 8 * high, "{many} branches of {long}: {wide} by {high}");
        assert_eq!(m.backward, 0);
    }
    // Up to eight are a column, one beside the other in the direction of the data.
    let (p, _) = placed(&wires(9, &(1..9).map(|i| (i, 0)).collect::<Vec<_>>()));
    assert!((2..9).all(|i| p.nodes[i][0] == p.nodes[1][0]));
}

/// Nine that feed two switches were one more than a column takes, and the ninth stood alone in front of the others.
#[test]
fn parallel_operators_stay_in_one_column() {
    let two = |n: usize| (0..n).flat_map(move |i| [(i, n), (i, n + 1)]);
    for n in [2, 9, 10] {
        let (p, m) = placed(&wires(n + 2, &two(n).collect::<Vec<_>>()));
        assert!((1..n).all(|i| p.nodes[i][0] == p.nodes[0][0] && p.nodes[i][1] > p.nodes[i - 1][1]), "{n}: {:?}", p.nodes);
        assert!(p.nodes[n][0] == p.nodes[n + 1][0] && p.nodes[n][0] > p.nodes[0][0]);
        assert_eq!((m.backward, m.covered), (0, 0));
    }
    // What feeds all of them stands level with the middle one, and not with the first.
    let (p, m) = placed(&wires(12, &two(9).chain((0..9).map(|i| (11, i))).collect::<Vec<_>>()));
    assert!((1..9).all(|i| p.nodes[i][0] == p.nodes[0][0]) && p.nodes[11][0] < p.nodes[0][0]);
    assert_eq!((p.nodes[11][1], m.backward), (p.nodes[4][1], 0));
}

/// A clock or a panel of controls that many operators name has no wire that says where it belongs.
#[test]
fn a_control_source_stands_in_front_of_its_readers() {
    let mut g = wires(18, &(0..8).flat_map(|i| [(2 * i, 2 * i + 1), (2 * i + 1, 17)]).collect::<Vec<_>>());
    g.edges.extend((0..8).map(|i| edge(16, 2 * i + 1, Kind::Reference)));
    let (p, m) = placed(&g);
    assert!((0..8).all(|i| p.nodes[16][0] < p.nodes[2 * i + 1][0]), "{:?}", p.nodes);
    assert!(p.nodes[1][1] < p.nodes[16][1] && p.nodes[16][1] < p.nodes[15][1]);
    assert_eq!((m.backward, m.backward_references, m.crossings), (0, 0, 0));
}

#[test]
fn a_loop_has_one_wire_back_and_a_reference_goes_first() {
    let (_, m) = placed(&wires(4, &[(0, 1), (1, 2), (2, 3), (3, 1)]));
    assert_eq!(m.backward, 1);
    // A feedback: wires from the start to the end, and a parameter that names the end.
    let mut g = wires(4, &[(0, 1), (1, 2), (2, 3)]);
    g.edges.push(edge(3, 1, Kind::Reference));
    let (p, m) = placed(&g);
    assert_eq!((m.backward, m.level), (0, 100));
    assert!(p.nodes[1][0] < p.nodes[3][0]);
    // One that only a parameter names stands before what names it.
    let mut g = wires(3, &[(0, 1)]);
    g.edges.push(edge(2, 1, Kind::Reference));
    let (p, _) = placed(&g);
    assert!(p.nodes[2][0] < p.nodes[1][0] && p.nodes[2][1] != p.nodes[0][1]);
}

#[test]
fn what_nothing_connects_fills_a_good_shape() {
    let (_, m) = placed(&wires(60, &[]));
    let [wide, high] = m.size;
    assert!(wide > high && wide < 4 * high && m.filled > 35, "{m:?}");
}

#[test]
fn components_hang_under_each_other_and_docked_boxes_go_along() {
    let mut g = wires(6, &[(5, 0)]);
    g.edges.extend([edge(0, 1, Kind::Under), edge(0, 2, Kind::Under), edge(2, 3, Kind::Under)]);
    g.nodes[4].beside = Some((1, [160, 20]));
    let (p, _) = placed(&g);
    let top = |i: usize| p.nodes[i][1];
    assert!(top(0) < top(1) && top(1) == top(2) && top(2) < top(3) && p.nodes[1][0] < p.nodes[2][0]);
    assert_eq!([p.nodes[4][0] - p.nodes[1][0], top(4) - top(1)], [160, 20]);
}

#[test]
fn groups_stand_apart_and_know_what_enters_them() {
    // Five branches in a group, between a source and an end outside.
    let mut g = wires(7, &(1..6).flat_map(|i| [(0, i), (i, 6)]).collect::<Vec<_>>());
    g.groups = vec![Group { parent: None, header: Header { title: 60, text: 80_000, width: 420 } }];
    (1..6).for_each(|i| g.nodes[i].group = Some(0));
    let (p, m) = placed(&g);
    assert!((2..6).all(|i| p.nodes[i][0] == p.nodes[1][0]) && p.nodes[0][0] < p.groups[0][0] && p.nodes[6][0] > p.groups[0][0]);
    assert_eq!((m.crossings, m.covered), (0, 0));
    // The text of a note has room above the boxes, and a narrow note is wide enough for its title.
    assert!(p.groups[0][2] >= 420 && p.nodes[1][1].min(p.nodes[5][1]) - p.groups[0][1] >= 60 + 80_000 / p.groups[0][2]);
}

#[test]
fn new_boxes_find_a_free_place_and_the_others_stay() {
    let g = wires(6, &[(0, 1), (0, 2), (0, 3), (4, 0)]);
    let old = [Some([0, 0]), Some([200, 0]), None, None, None, None];
    let at = insert(&g, &old);
    assert_eq!((at[0], at[1]), ([0, 0], [200, 0]));
    assert!(at[2][0] == 200 && at[3][0] == 200 && at[4] == [-200, 0] && at[5][1] > 90, "{at:?}");
    let all: Vec<[i64; 4]> = at.iter().map(|p| [p[0], p[1], 130, 90]).collect();
    assert!((0..6).all(|i| (0..i).all(|j| !overlap(&all[i], &all[j]))));
}

#[test]
fn the_measure_counts_what_a_person_sees() {
    let at = |v: &[[i64; 2]]| v.iter().map(|p| [p[0], p[1], 130, 90]).collect::<Vec<_>>();
    let pair = [edge(0, 3, Kind::Wire), edge(1, 2, Kind::Wire)];
    let m = measure(&at(&[[0, 0], [0, 200], [400, 0], [400, 200]]), &pair);
    assert_eq!((m.crossings, m.covered, m.backward, m.level, m.size), (1, 0, 0, 0, [530, 290]));
    assert_eq!(measure(&at(&[[0, 0], [0, 200], [400, 200], [400, 0]]), &pair).crossings, 0);
    // Over a stranger, backwards, and on top of each other.
    assert_eq!(measure(&at(&[[0, 0], [200, 0], [400, 0]]), &[edge(0, 2, Kind::Wire)]).covered, 1);
    let m = measure(&at(&[[400, 0], [0, 0], [10, 10]]), &[edge(0, 1, Kind::Wire)]);
    assert_eq!((m.backward, m.overlaps), (1, 1));
    // References are drawn and do not count as wires.
    let m = measure(&at(&[[0, 0], [200, 0], [400, 0]]), &[edge(0, 2, Kind::Reference)]);
    assert_eq!((m.wires, m.references, m.covered), (0, 1, 0));
}

#[test]
fn names_cannot_break_a_picture() {
    let one = |t: &str| ([0, 0, 130, 90], t.to_string(), "#888".to_string());
    let s = svg(&[one("a<b>&\u{1}")], &[one("</text><script>")], &[]);
    assert!(s.contains("a&lt;b&gt;&amp;<") && s.contains("&lt;/text&gt;&lt;script&gt;") && !s.contains("<script"));
}

/// xorshift, so that a failure can be repeated.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

fn random(seed: u64, most: usize) -> Graph {
    let mut d = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) + 1);
    let n = 1 + d.roll(most);
    let mut groups: Vec<Group> = vec![];
    for k in 0..d.roll(5) {
        let parent = if k > 0 && d.roll(3) == 0 { Some(d.roll(k)) } else { None };
        groups.push(Group {
            parent,
            header: Header { title: 40 + d.roll(80) as i64, text: d.roll(50_000) as i64, width: d.roll(500) as i64 },
        });
    }
    let mut nodes = vec![];
    for i in 0..n {
        let group = (!groups.is_empty() && d.roll(3) > 0).then(|| d.roll(groups.len()));
        let beside = (i > 0 && d.roll(12) == 0).then(|| (d.roll(i), [d.roll(400) as i64 - 200, d.roll(300) as i64 - 150]));
        nodes.push(Node { size: [40 + d.roll(200) as i64, 30 + d.roll(200) as i64], group, beside });
    }
    let edges = (0..d.roll(2 * n)).map(|_| {
        let (from, to) = (d.roll(n), d.roll(n));
        let kind = [Kind::Wire, Kind::Wire, Kind::Wire, Kind::Reference, Kind::Under][d.roll(5)];
        Edge { from, to, kind, ends: [d.roll(nodes[from].size[1] as usize) as i64, d.roll(nodes[to].size[1] as usize) as i64] }
    });
    let edges = edges.filter(|e| e.from != e.to).collect();
    Graph { nodes, edges, groups }
}

#[test]
fn random_graphs_keep_every_rule() {
    for seed in 0..400 {
        placed(&random(seed, 60));
    }
    // Without loops and groups no wire runs backwards.
    for seed in 400..600 {
        let mut g = random(seed, 60);
        g.groups.clear();
        g.nodes.iter_mut().for_each(|n| (n.group, n.beside) = (None, None));
        g.edges.retain(|e| e.kind == Kind::Wire && e.from < e.to);
        assert_eq!(placed(&g).1.backward, 0, "seed {seed}");
    }
}

#[test]
fn thousands_of_boxes_are_arranged() {
    let mut d = Dice(7);
    let list: Vec<(usize, usize)> =
        (1..4000).flat_map(|i| (0..1 + d.roll(2)).map(|_| (i - 1 - d.roll(40.min(i)), i)).collect::<Vec<_>>()).collect();
    let g = wires(4000, &list);
    let p = arrange(&g);
    let all = boxes(&g, &p);
    let m = measure(&all, &g.edges);
    assert_eq!((m.overlaps, m.backward), (0, 0));
    println!("{m:?}");
}
