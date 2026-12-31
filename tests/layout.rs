//! Where operators are put and what the notes around them say, in programs of one and of several files.
use crate::common::*;
use std::collections::{BTreeMap, BTreeSet};
use tdl::compiler::{Job, Native};
use tdl::graph::container;
use tdl::layout::{Docked, Layout};
use tdl::lower::Level;
use tdl::optimizer::OptLevel;

fn layout(n: &Native) -> Layout {
    tdl::layout::layout(n, &Docked::new())
}

fn native(text: &str, files: &[(&str, &str)]) -> Native {
    lowered(text, files, Level::Native)
}

fn lowered(text: &str, files: &[(&str, &str)], level: Level) -> Native {
    let sources: BTreeMap<String, String> = files.iter().map(|(n, t)| (n.to_string(), t.to_string())).collect();
    let assets = BTreeMap::new();
    let job = Job { file: "main.tdl", text, sources: &sources, patch: "main", target: target(), budget: Default::default(), strict: false };
    ok(job.native(&tdl::lower::Policy { level, rules: vec![], assets: &assets }, "/project1/t"))
}

/// The layout, after the rules that hold for each one.
fn sorted(n: &Native) -> Layout {
    let l = layout(n);
    assert_eq!(l, layout(n), "the same every time");
    let homes: BTreeMap<&str, &str> = n.graph.nodes.iter().map(|x| (x.id.as_str(), x.name.as_str())).collect();
    let boxes = |home: &str| l.notes.iter().filter(|n| n.home == home).map(|n| n.area).collect::<Vec<_>>();
    // Left, bottom, width and height.
    let apart = |a: [i64; 4], b: [i64; 4]| a[0] + a[2] <= b[0] || b[0] + b[2] <= a[0] || a[1] + a[3] <= b[1] || b[1] + b[3] <= a[1];
    let mut tiles: BTreeMap<&str, Vec<[i64; 4]>> = BTreeMap::new();
    for x in n.graph.nodes.iter().filter(|x| !tdl::graph::is_root(&x.id)) {
        let home = container(&x.id).map_or("", |h| homes[h]);
        let [left, bottom] = l.positions[&x.id];
        let [wide, high] = if x.family == "COMP" { [160, 130] } else { [130, 90] };
        let tile = [left, bottom, wide, high];
        let holds = |b: &[i64; 4]| b[0] <= left && left + wide <= b[0] + b[2] && b[1] <= bottom && bottom + high <= b[1] + b[3];
        // A component alone needs no note that says its name again.
        let around = boxes(home).iter().filter(|b| holds(b)).count();
        assert!(around == 1 || around == 0 && x.family == "COMP", "{} stands in {around} boxes", x.id);
        let others = tiles.entry(home).or_default();
        assert!(others.iter().all(|o| apart(*o, tile)), "{} covers another one", x.id);
        others.push(tile);
    }
    for home in l.notes.iter().map(|n| n.home.as_str()).collect::<BTreeSet<_>>() {
        let all = boxes(home);
        assert!(all.iter().enumerate().all(|(i, a)| all[..i].iter().all(|b| apart(*a, *b))), "notes of {home:?} overlap");
    }
    assert_eq!(l.notes.iter().map(|n| &n.key).collect::<BTreeSet<_>>().len(), l.notes.len(), "each note has a key of its own");
    l
}

/// Key and title of each note in a network.
fn notes<'a>(l: &'a Layout, home: &str) -> Vec<(&'a str, &'a str)> {
    l.notes.iter().filter(|n| n.home == home).map(|n| (n.key.as_str(), n.title.as_str())).collect()
}

const MAIN: &str = r#"(module main)
(use sound :as sound)
(use image :as image)
(defpatch main []
  (let [; The music. Any signal can take its place.
        music (td/noiseCHOP :id "music")
        show (component
               (let [heard (sound/hear music)
                     drawn (image/draw heard)
                     small (component (let [half (td/fitTOP :id "half" :inputs [drawn])] half))]
                 small))
        ; The end. Goes to the wall.
        wall (td/nullTOP :id "wall" :inputs [show])]
    (outputs :wall wall)))
"#;
const SOUND: &str = r#"(module sound)
; Hearing. Quiet and loud are the same to it.
(defn hear [[s CHOP]] CHOP
  (component
    (let [calm (td/lagCHOP :id "calm" :inputs [s])
          mean (td/analyzeCHOP :id "mean" :inputs [calm])
          ; Never above one.
          safe (td/limitCHOP :id "safe" :inputs [mean])]
      safe)))
"#;
const IMAGE: &str = r#"(module image)

; Drawing.
(defn draw [[s CHOP]] TOP
  (component
    (let [level (td/nullCHOP :id "level" :inputs [s])
          line (td/choptoTOP :id "line" :chop (ref level))]
      line)))
"#;

/// Before, everything in `show` was "The music", because only the main file was read.
#[test]
fn each_network_is_named_by_the_file_and_the_form_that_it_is_written_in() {
    let n = native(MAIN, &[("sound", SOUND), ("image", IMAGE)]);
    let l = sorted(&n);
    assert_eq!(notes(&l, ""), [("part:music", "The music"), ("part:wall", "The end")]);
    assert_eq!(notes(&l, "show"), [("show/part:heard", "show")]);
    assert_eq!(notes(&l, "show/heard"), [("show/heard/part:calm", "Hearing"), ("show/heard/part:safe", "Never above one")]);
    assert_eq!(notes(&l, "show/drawn"), [("show/drawn/part:level", "Drawing")]);
    // Written in the main file, and still not what the comments there are about.
    assert_eq!(notes(&l, "show/small"), [("show/small/part:half", "small")]);
    assert_eq!(l.notes.iter().filter(|n| n.title == "The music").count(), 1);
    // The place of a component is its own form, and no longer that of the first operator in it.
    let at = |id: &str| n.origins.find(id, None).into_iter().find(|o| o.field.is_none()).unwrap().spans[0].clone();
    assert!(MAIN[at("main/show/@").start..].starts_with("(component\n") && at("main/show/@/heard/@").file.starts_with("sound"));
}

const PARTS: &str = r#"(module parts)
; A chain. One link after the other.
(define-syntax chain (syntax-rules () ((_ v) (let [LINKS end (tail n7)] end))))
; A row.
(defn row [[v CHOP]] CHOP (let [LINKS] n7))
(defn tail [[v CHOP]] CHOP (let [LINKS] n7))
(defn bare [[v CHOP]] CHOP (let [LINKS] n7))
"#;

#[test]
fn instances_of_functions_and_macros_are_told_apart() {
    let links: Vec<String> = (0..8)
        .map(|i| format!("n{i} (td/nullCHOP :id \"n{i}\" :inputs [{}])", if i == 0 { "v".into() } else { format!("n{}", i - 1) }))
        .collect();
    let parts = PARTS.replace("LINKS", &links.join(" "));
    let text = r#"(module main)
(use parts :as p)
(defpatch main []
  (let [; Work. Many hands.
        a (td/constantCHOP :id "a")
        x (p/chain a)
        y (p/chain x)
        r (p/row y)
        s (p/row r)
        b (p/bare s)
        ; Alone. This one is special.
        last (p/row b)]
    (outputs :v last)))"#;
    let l = sorted(&native(text, &[("parts", &parts)]));
    let titles = [
        ("part:a", "Work"),
        ("x", "x: A chain"),
        ("y", "y: A chain"),
        ("r", "r: A row"),
        ("s", "s: A row"),
        ("b", "b: bare"),
        ("last", "Alone"),
    ];
    assert_eq!(notes(&l, ""), titles);
    // The function that the macro calls is written elsewhere and stands with the instance all the same. The data goes to the right.
    let left = |id: &str| l.positions[id][0];
    let row = ["main/a", "main/x/n0", "main/x/n7", "main/x/end/n0", "main/y/n0", "main/r/n0", "main/s/n0", "main/b/n0", "main/last/n0"];
    assert!(row.windows(2).all(|w| left(w[0]) < left(w[1])), "{:?}", row.map(left));
    let color = |k: &str| l.notes.iter().find(|n| n.key == k).unwrap().color;
    assert!(color("x") == color("y") && color("r") == color("s") && color("x") != color("r"));
}

fn chain(before: &str, between: &str) -> String {
    format!(
        "(module main)\n(defpatch main []\n  (let [{before}a (td/constantCHOP :id \"a\")\n b (td/nullCHOP :id \"b\" :inputs [a])\n{between} c (td/nullCHOP :id \"c\" :inputs [b])\n box (component (let [d (td/nullCHOP :id \"d\" :inputs [c])] d))]\n (outputs :v box)))"
    )
}

#[test]
fn comments_group_without_empty_lines_and_names_speak_without_comments() {
    let titles = |t: &str| {
        let l = sorted(&native(t, &[]));
        assert_eq!(notes(&l, "box"), [("box/part:d", "box")]);
        notes(&l, "").iter().map(|(k, t)| format!("{k} {t}")).collect::<Vec<_>>()
    };
    let said = ["part:a First", "part:c Second"];
    assert_eq!(titles(&chain("; First.\n ", " ; Second.\n")), said);
    assert_eq!(titles(&chain("; First.\n ", "\n ; Second.\n")), said);
    // A comment behind an operator is about that one alone.
    assert_eq!(titles(&chain("; First.\n ", "; behind\n").replace("[a])\n; behind", "[a]) ; behind")), ["part:a First"]);
    // An empty line divides, and nothing else does.
    assert_eq!(titles(&chain("", "\n")), ["part:a a, b", "part:c c, box"]);
    assert_eq!(titles(&chain("", "")), ["part:a a, b, c, box"]);
    // The comment of the patch is about all of it, so it is said only where one block stands for all.
    let whole = |t: String| titles(&t.replace("(defpatch", "; The whole.\n(defpatch"));
    assert_eq!(whole(chain("", "")), ["part:a The whole"]);
    assert_eq!(whole(chain("", "\n")), ["part:a a, b", "part:c c, box"]);
}

#[test]
fn a_note_keeps_its_key_when_others_come_and_go() {
    let key = |t: &str, title: &str| sorted(&native(t, &[])).notes.iter().find(|n| n.title == title).unwrap().key.clone();
    let text = chain("; First.\n ", "; Second.\n");
    let more = text.replace("(let [", "(let [; New.\n z (td/constantCHOP :id \"z\")\n ").replace(":v box", ":v box :z z");
    for title in ["First", "Second"] {
        assert_eq!(key(&text, title), key(&more, title));
    }
}

/// A reference into another network, by `ref` or `direct`, joins the two components that stand in one network.
#[test]
fn a_reference_across_networks_does_not_disturb_the_layout() {
    let text = |how: &str| {
        format!(
            "(module main)\n(defpatch main []\n (let [score (component {{:bus (td/constantCHOP :id \"bus\")}})\n stage (component (let [deep (component (let [pick (td/selectCHOP :id \"pick\" :chops ({how} (get score :bus))) end (td/nullCHOP :id \"end\" :inputs [pick])] end))] deep))]\n (outputs :v stage)))"
        )
    };
    let [wired, direct] = ["ref", "direct"].map(|how| sorted(&native(&text(how), &[])));
    for l in [&wired, &direct] {
        let at = |id: &str| l.positions[id];
        assert!(at("main/score/@")[0] < at("main/stage/@")[0] && at("main/score/@")[1] == at("main/stage/@")[1], "{:?}", l.positions);
        assert!(at("main/stage/@/deep/@/pick")[0] < at("main/stage/@/deep/@/end")[0]);
    }
    assert!(direct.positions.len() < wired.positions.len());
}

/// A note around one component that only repeats its name is noise. What somebody wrote about it is not.
#[test]
fn a_note_that_only_repeats_the_name_of_a_component_is_left_out() {
    let text = |said: &str| {
        format!(
            "(module main)\n(defpatch main []\n (let [a (td/constantCHOP :id \"a\")\n\n {said}\n box (component (let [; Inside. Said here.\n d (td/nullCHOP :id \"d\" :inputs [a])\n\n deep (component (let [e (td/nullCHOP :id \"e\" :inputs [d])] e))] deep))]\n (outputs :v box)))"
        )
    };
    let all = |said: &str| {
        let l = sorted(&native(&text(said), &[]));
        l.notes.iter().map(|n| format!("{}|{}|{}", n.home, n.title, n.text)).collect::<Vec<_>>()
    };
    let inside = ["box|Inside|Said here.", "box/deep|deep|"];
    assert_eq!(all(""), [&["|a|"][..], &inside].concat());
    // The same word, but a person wrote it.
    assert_eq!(all("; Box."), [&["|a|", "|Box|"][..], &inside].concat());
    assert_eq!(all("; Box. It holds the rest."), [&["|a|", "|Box|It holds the rest."][..], &inside].concat());
}

/// The note around a place in the root network.
fn holding(l: &Layout, [x, y]: [i64; 2]) -> &tdl::layout::Note {
    let inside = |a: [i64; 4]| a[0] <= x && x < a[0] + a[2] && a[1] <= y && y < a[1] + a[3];
    l.notes.iter().find(|n| n.home.is_empty() && inside(n.area)).unwrap()
}

const LOOK: &str = r#"(module look)
; Shining. From the other file.
(defn shine [[t TOP]] TOP
  (let [glow (td/textDAT :id "glow")
        lit (td/glslTOP :id "lit" :inputs [t] :pixeldat (ref glow))]
    lit))
"#;

/// The code of a shader stands below it and in its note, wherever it is written. A comment about texts alone keeps them.
#[test]
fn texts_stand_below_the_one_operator_that_reads_them() {
    let text = |said: &str| {
        format!(
            r#"(module main)
(use look :as look)
(defpatch main []
  (let [; First. Where it begins.
        code (td/textDAT :id "code")
        shape (td/textDAT :id "shape")
        {said}both (td/textDAT :id "both")
        src (td/noiseTOP :id "src")
        ; Middle. A few steps.
        m (td/nullTOP :id "m" :inputs [src])
        k (td/nullTOP :id "k" :inputs [m])
        lit (look/shine k)
        ; Last. The shader.
        end (td/glslTOP :id "end" :inputs [lit] :pixeldat (ref code) :vertexdat (ref shape))
        a (td/glslTOP :id "a" :inputs [end] :pixeldat (ref both))
        b (td/glslTOP :id "b" :inputs [a] :pixeldat (ref both))]
    (outputs :v b)))"#
        )
    };
    let l = sorted(&lowered(&text(""), &[("look", LOOK)], Level::Open));
    let named = |name: &str| l.positions.iter().find(|p| p.0.ends_with(name)).unwrap_or_else(|| panic!("{name}: {:?}", l.positions));
    let at = |name: &str| *named(name).1;
    let note = |name: &str| holding(&l, at(name)).title.as_str();
    // Bottom to bottom: the height of a tile and a little space, the second one below the first.
    assert_eq!((at("/end")[0], at("/end")[1] - 110), (at("/code")[0], at("/code")[1]));
    assert_eq!((at("/end")[0], at("/end")[1] - 220), (at("/shape")[0], at("/shape")[1]));
    assert_eq!((at("/lit")[0], at("/lit")[1] - 110), (at("/glow")[0], at("/glow")[1]));
    assert_eq!([note("/code"), note("/shape"), note("/end")], ["Last"; 3]);
    assert_eq!(note("/glow"), note("/lit"));
    // Two read this one, so it belongs to neither and stays where it was written.
    assert_eq!(note("/both"), "First");
    // A comment about texts and nothing else keeps all of them.
    let said = text("; Start.\n").replace("; First. Where it begins.", "; Code. Both programs.");
    let l = sorted(&lowered(&said, &[("look", LOOK)], Level::Open));
    for name in ["main/code", "main/shape"] {
        assert_eq!(holding(&l, l.positions[name]).text, "Both programs.");
    }
}

/// One comment about the start and the end of a chain. It held both in one note, and the start stood behind what it feeds.
#[test]
fn a_comment_does_not_make_a_wire_run_backwards() {
    let text = r#"(module main)
(defpatch main []
  (let [music (td/constantCHOP :id "music")
        ; Cues. For rehearsal.
        cue (td/constantCHOP :id "cue")
        show (component (let [n0 (td/mathCHOP :id "n0" :inputs [music cue]) LINKS] n7))
        wall (td/selectCHOP :id "wall" :chops (ref show))
        ; Instruments. They measure.
        proof (td/nullCHOP :id "proof" :inputs [show])
        meter (td/nullCHOP :id "meter" :inputs [show])]
    (outputs :v wall :p proof :m meter)))"#;
    // Large enough for a note of its own.
    let links: String = (1..8).map(|i| format!("n{i} (td/nullCHOP :id \"n{i}\" :inputs [n{}]) ", i - 1)).collect();
    let l = sorted(&native(&text.replace("LINKS", &links), &[]));
    let at = |id: &str| l.positions[id];
    for (from, to) in [("music", "show/@"), ("cue", "show/@"), ("show/@", "wall"), ("show/@", "proof"), ("show/@", "meter")] {
        assert!(at(&format!("main/{from}"))[0] < at(&format!("main/{to}"))[0], "{from} to {to}: {:?}", l.positions);
    }
    // The first part keeps what was said, and nothing says it twice.
    assert_eq!(l.notes.iter().filter(|n| n.text == "For rehearsal.").count(), 1);
    assert_eq!(holding(&l, at("main/cue")).title, "Cues");
}

/// Real programs with components, clones, panels, instances and loops. `sorted` holds the rules.
#[test]
fn examples_are_sorted_without_overlaps() {
    for name in ["audio-reactive", "audio-visual", "instances", "mixer", "paint", "particles", "rings", "sync"] {
        for level in [OptLevel::O0, OptLevel::O1] {
            sorted(&compiled(&root().join("examples").join(name), None, None, None, level));
        }
    }
}
