//! The compiler against everything else that speaks about the language: the guides, the help of the editor, its highlighting and the import.
use crate::common::*;
use std::collections::BTreeSet;
use tdl::lsp::tree::{Item, Shape, read as items};
use tdl::lsp::words::{COMPONENT, WORDS, control_options, describe, keywords, word};

/// What `tdl check` says about a program in a project with these files: whether it is right, and the answer.
fn check(program: &str, files: &[(&str, &str)]) -> (bool, String) {
    let d = tempfile::tempdir().unwrap();
    let settings = "[project]\nid = \"guide\"\nmain = \"main.tdl\"\n[target.stage]\nroot = \"/project1/guide\"\n";
    for (n, t) in files.iter().chain(&[("tdl.toml", settings), ("main.tdl", program)]) {
        let p = d.path().join(n);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
    }
    let schemas = root().join("schemas");
    let (code, said) = run_tdl(d.path(), &["--schemas", schemas.to_str().unwrap(), "check"]);
    (code == 0, said)
}

/// Blocks that show only a part of a program: how they begin, and a program around them. `@` is the block.
const PARTS: &[(&str, &str)] = &[
    ("(let [film (td/constantTOP", "(defpatch main [] @)"),
    ("(let [clock (td/lfoCHOP", "(defpatch main [] @)"),
    ("(let [skin (td/phongMAT", "(defpatch main [] @)"),
    // Without a frame: `around` takes these apart.
    ("(td/textDAT :id \"note\"", ""),
    ("(let [places", "(defpatch main [] @)"),
    ("(use tdl.panel :as mouse)", ""),
    ("ring (component", "(defpatch main [] (let [@] (outputs :ring ring)))"),
    ("(component [:page \"Sound\"", "(defpatch main [] (let [box @] (outputs :box box)))"),
    ("(defn voice", "@"),
    ("(defpatch main []", "@"),
    ("(define-syntax shade", "@\n(defpatch main [] (let [a (td/noiseTOP :id \"a\")] (outputs :b (shade a :id \"b\" :uAmount 0.5))))"),
    (":rotate (opaque", ""),
    ("(def lamps", ""),
    ("(component :id \"anim\"", "(defpatch main [] (let [anim @] (outputs :anim (get anim :out))))"),
    (
        "(define-syntax band",
        "@\n(defpatch main [] (let [sound (td/audiooscillatorCHOP :id \"sound\") low (band sound \"lowpass\" 150.0) high (band sound \"highpass\" 4000.0)] (outputs :l low :h high)))",
    ),
];

/// The program that a block of a guide stands for.
fn around(block: &str) -> String {
    if block.starts_with("(module") {
        return block.into();
    }
    let i = PARTS.iter().position(|p| block.starts_with(p.0));
    let (_, frame) = PARTS[i.unwrap_or_else(|| panic!("a new example in a guide needs a line in PARTS:\n{block}"))];
    let body = match block {
        // Definitions and forms of a `let`, one below the other.
        b if b.starts_with("(td/textDAT") => {
            let ops: Vec<String> = items(b).iter().enumerate().map(|(i, x)| format!(":o{i} {}", x.text(b))).collect();
            format!("(defpatch main [] (let [beat (td/lfoCHOP :id \"beat\")] (outputs {})))", ops.join(" "))
        }
        b if b.starts_with("(use tdl.panel") => {
            let (first, rest) = b.split_once('\n').unwrap();
            let rest = rest.replace("...)", "(get hand :now))");
            format!(
                "{first}\n(defpatch main [] (let [easel (component :class containerCOMP :w 1280 :h 720 [edit (toggle false)]\n{rest})] (outputs :easel easel)))"
            )
        }
        b if b.starts_with(":rotate") => {
            let at = b.find(":gain").unwrap();
            let one = "(let [lfo (td/lfoCHOP :id \"lfo\" :channelname \"tx\") level (channel lfo 0) box (component [speed (slider 1.0 0.0 2.0)] {:out (td/constantCHOP :id \"c\")})]";
            let (rotate, gain) = b.split_at(at);
            format!(
                "(defpatch main [] {one} (outputs :r (td/transformTOP :id \"r\" :inputs [(td/noiseTOP :id \"n\")] {rotate}) :g (td/mathCHOP :id \"g\" :inputs [lfo] {gain}))))"
            )
        }
        b if b.starts_with("(def lamps") => {
            let forms = items(b);
            let [def, all, one] = &forms[..] else { panic!("{b}") };
            format!("{} (defpatch main [] (outputs :all (separate-ports {}) :one {}))", def.text(b), all.text(b), one.text(b))
        }
        b => frame.replace('@', &b.replace("\n  ...)", "\n (outputs :leg leg))").replace("\n  expr)", "\n (td/constantCHOP :id \"c\"))")),
    };
    format!("(module guide)\n{body}\n")
}

fn blocks(file: &str) -> Vec<String> {
    let text = read(file);
    let mut out = vec![];
    for b in text.split("```lisp\n").skip(1) {
        let b = b.split("```").next().unwrap();
        let margin = b.len() - b.trim_start_matches(' ').len();
        out.push(b.lines().map(|l| l.get(margin..).unwrap_or("")).collect::<Vec<_>>().join("\n").trim().to_string());
    }
    out
}

#[test]
fn every_example_of_the_guides_compiles() {
    let files = [
        ("shaders/shade.frag", "out vec4 fragColor; void main() { fragColor = vec4(1.0); }"),
        ("shaders/dim.frag", "out vec4 fragColor; void main() { fragColor = vec4(1.0); }"),
        ("py/watch.py", "def onOffToOn(channel, sampleIndex, val, prev):\n    return\n"),
        ("anim/channels.tsv", "name\tid\nfade\t0"),
        ("anim/keys.tsv", "id\tx\n0\t1"),
        ("data/lamps.json", r#"[{"name": "left", "level": 0.5}, {"name": "right", "level": 1.0}]"#),
        ("data/desk.json", r#"{"const0value": 0.5}"#),
    ];
    let mut n = 0;
    for file in ["README.md", "docs/USAGE.md", "agents/AGENTS.md", "agents/skills/tdl/SKILL.md"] {
        for b in blocks(file) {
            let program = around(&b);
            let (good, said) = check(&program, &files);
            assert!(good && said.contains("\"can_be_sent\": true"), "{file}\n{program}\n{said}");
            n += 1;
        }
    }
    assert!(n >= PARTS.len(), "{n}");
}

/// The texts of all programs in a directory.
fn read_dir(dir: &std::path::Path) -> Vec<String> {
    let files = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path());
    files.filter(|p| p.extension().is_some_and(|e| e == "tdl")).map(|p| std::fs::read_to_string(p).unwrap()).collect()
}

/// Every project among the examples has a README with a line in the overview.
fn example_readmes() -> Vec<String> {
    let overview = read("examples/README.md");
    let mut found = vec!["examples/README.md".to_string()];
    for d in std::fs::read_dir(root().join("examples")).unwrap().map(|e| e.unwrap()) {
        let name = d.file_name().into_string().unwrap();
        if d.path().join("tdl.toml").is_file() {
            assert!(overview.contains(&format!("]({name}/)")), "examples/README.md does not list {name}");
            found.push(format!("examples/{name}/README.md"));
        }
    }
    found.sort();
    found
}

/// Every file among the examples, at both levels. One that shows only a part of a program needs a frame here.
#[test]
fn every_file_among_the_examples_compiles() {
    let schemas = root().join("schemas");
    let examples = root().join("examples");
    let at = |parts: &[&str]| parts.iter().collect::<std::path::PathBuf>();
    let (mut open, mut seen, mut blocked) = (vec![examples.clone()], BTreeSet::new(), vec![]);
    while let Some(dir) = open.pop() {
        for p in std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()) {
            let (path, name) = (p.strip_prefix(&examples).unwrap().to_path_buf(), p.file_name().unwrap().to_str().unwrap().to_string());
            if p.is_dir() {
                // `.tdl` holds the local state of a project.
                open.extend((name != ".tdl").then_some(p));
                continue;
            }
            // `tox::the_example_compiles_without_touchdesigner` learns the file that this one needs.
            if !name.ends_with(".tdl") || path == at(&["tox", "src", "main.tdl"]) {
                continue;
            }
            seen.insert(path.clone());
            let text = std::fs::read_to_string(&p).unwrap();
            if name.ends_with(".fragment.tdl") {
                let frame = match name.as_str() {
                    "echo.fragment.tdl" => "@",
                    "twice.fragment.tdl" => "@ (defpatch main [[a (Signal F32)]] (outputs :b (twice a)))",
                    "callback.fragment.tdl" => "(defpatch main [[raw CHOP]] @)",
                    "property.fragment.tdl" => "(defpatch main [[image TOP]] (outputs :image @))",
                    "expression.fragment.tdl" => {
                        "(defpatch main [] (let [control (component [gain (slider 1.0 0.0 2.0)] {:k (td/constantCHOP :id \"k\")})] (outputs :a (td/mathCHOP :id \"a\" :inputs [(get control :k)] :gain @))))"
                    }
                    "pixel.fragment.tdl" => {
                        let (shader, use_it) = text.split_once("\n(outputs").unwrap();
                        let program = format!("(module e)\n{shader}\n(defpatch main [[image TOP] [gain (Signal F32)]] (outputs{use_it})");
                        let (good, said) = check(&program, &[("shaders/grade.frag", &read("examples/fragments/grade.frag"))]);
                        assert!(good && said.contains("\"can_be_sent\": true"), "{name}\n{said}");
                        continue;
                    }
                    _ => panic!("{name} needs a frame"),
                };
                let patch = if name.starts_with("echo") { text.replace("defpatch echo", "defpatch main") } else { text };
                let files =
                    [("scripts/vendor.py", "def onCook(scriptOp):\n    return\n"), ("expr/scale.pyexpr", "op('control').par.Gain * 2")];
                let (good, said) = check(&format!("(module e)\n{}", frame.replace('@', &patch)), &files);
                assert!(good && said.contains("\"can_be_sent\": true"), "{name}\n{said}");
                continue;
            }
            // A module of a project compiles with the file that uses it.
            if !text.contains("(defpatch ") {
                let used = format!("(use {} ", p.file_stem().unwrap().to_str().unwrap());
                assert!(read_dir(p.parent().unwrap()).iter().any(|t| t.contains(&used)), "nobody uses {}", path.display());
                continue;
            }
            let home = p.ancestors().skip(1).find(|d| d.join("tdl.toml").is_file()).unwrap();
            let patch = text.split("(defpatch ").nth(1).unwrap().split_whitespace().next().unwrap();
            let args = ["--schemas", schemas.to_str().unwrap(), "--opt-level", "O0", "--patch", patch, "check", p.to_str().unwrap()];
            let (code, said) = run_tdl(home, &args);
            assert_eq!(code, 0, "{}\n{said}", path.display());
            if serde_json::from_str::<serde_json::Value>(&said).unwrap()["can_be_sent"] != true {
                blocked.push(path.clone());
            }
            compiled(home, Some(&p), Some(patch), None, tdl::optimizer::OptLevel::O1);
        }
    }
    // It says so itself.
    assert_eq!(blocked, [at(&["offline", "wall.tdl"])]);
    // The search went into the projects, also to a file that is not the main one.
    assert!(seen.contains(&at(&["instances", "src", "pixels.tdl"])), "{seen:?}");
}

/// Every special form once, with every keyword that its help shows.
const FORMS: &str = r#"(module forms)
(use tdl.forms :as f)
(deftype Level F32)
(def half Level 0.5)
(def lamps (asset-data "lamps.json"))
(defn twice [[x CHOP]] CHOP (td/mathCHOP :id "twice" :inputs [x] :gain 2.0))
(define-syntax both (syntax-rules () ((_ a b) (begin (def a half) (def b half)))))
(both one two)
(defpatch main [[x (Signal F32)]]
  (state s F32 :init 0.0 :clock :frame :key "s")
  (next s (+ (prev s) x))
  (let [lfo (td/lfoCHOP :id "lfo")
        more (-> lfo twice)
        boxes (for [l lamps :key (get l :name)] (td/constantCHOP :const0value (if (< 0.1 (get l :level)) one two)))
        names (map (fn [l] (get l :name)) lamps)
        code (td/textDAT :id "code" :content (asset "note.txt"))
        turns (iterate [y x] :max 3 :while (< y 10.0) (* y 2.0))
        kept (clone "k" (lag x :attack (seconds 0.1) :release (seconds 0.2)))
        loop (rec [[fb TOP] (td/feedbackTOP :id "fb" :inputs [(td/noiseTOP :id "n")] :top (ref end)) [end TOP] (td/nullTOP :id "end" :inputs [fb])] end)
        live (td/constantCHOP :id "live"
               :const0value (td-expr F32 :reads {:l (ref lfo)} :body (* (param :l :amp) (channel :l 0)))
               :const1value (py-expr F32 :source (asset "one.py") :reads [(ref lfo)] :reason "shows the form"))
        box (component (td/nullCHOP :id "in_box" :inputs [more]))]
    (outputs :live live :box box :loop loop :turns turns :kept kept :s (prev s) :code code :first (at boxes 0) :names (td/textDAT :id "names" :content (at names 0)))))
"#;

fn heads<'t>(text: &'t str, all: &[Item], out: &mut Vec<(&'t str, Vec<&'t str>)>) {
    for x in all {
        if let Some(h) = x.head(text) {
            fn keys<'t>(text: &'t str, x: &Item, out: &mut Vec<&'t str>) {
                for i in x.items.iter().filter(|i| i.shape != Shape::List) {
                    out.extend(Some(i.text(text)).filter(|t| t.starts_with(':')));
                    if i.shape == Shape::Vector {
                        keys(text, i, out);
                    }
                }
            }
            let mut k = vec![];
            keys(text, x, &mut k);
            out.push((h, k));
        }
        heads(text, &x.items, out);
    }
}

#[test]
fn every_special_form_works_with_the_keywords_of_its_help() {
    let (good, said) = check(FORMS, &[("lamps.json", r#"[{"name": "a", "level": 0.5}]"#), ("note.txt", "x"), ("one.py", "1.0")]);
    assert!(good, "{said}");
    let mut used = vec![];
    heads(FORMS, &items(FORMS), &mut used);
    for w in tdl::expand::SPECIAL {
        let own: Vec<&str> = used.iter().filter(|u| u.0 == *w).flat_map(|u| u.1.iter().copied()).collect();
        assert!(used.iter().any(|u| u.0 == *w), "`{w}` is missing in FORMS");
        // Those of a component have a test of their own.
        let missing: Vec<_> = keywords(word(w).unwrap()).into_iter().filter(|k| *w != "component" && !own.contains(k)).collect();
        assert!(missing.is_empty(), "`{w}` is not shown with {missing:?}");
    }
}

/// The compiler takes exactly the options that the help and the editor offer, for every kind of control and for the component.
#[test]
fn options_are_offered_exactly_where_the_compiler_takes_them() {
    let value = |k: &str| match k {
        ":label" | ":help" => "\"text\"",
        ":labels" => "[\"A\" \"B\"]",
        ":line" | ":locked" => "true",
        ":clamp" => "false",
        ":enable" => "glow",
        ":min" => "-1.0",
        ":max" => "99.0",
        k => panic!("{k} needs a value here"),
    };
    let kinds: Vec<&str> = WORDS.iter().map(|w| w.name).filter(|w| !control_options(w).is_empty()).collect();
    assert!(kinds.len() > 15);
    let all: BTreeSet<&str> = kinds.iter().flat_map(|k| control_options(k)).map(|o| o.0).collect();
    for kind in kinds {
        let start = match kind {
            "slider" => "1.0 0.0 2.0",
            "toggle" => "true",
            "choice" | "combo" => "\"a\" [\"a\" \"b\"]",
            "pick" => "CHOP",
            "sequence" => "1 [v (slider 1.0 0.0 2.0)]",
            "button" | "hold" | "python" => "",
            "text" | "file" | "save-file" | "folder" => "\"x\"",
            "color" | "xyz" | "uvw" => "1.0 1.0 1.0",
            "rgba" | "xyzw" => "1.0 1.0 1.0 1.0",
            _ => "1.0 1.0",
        };
        let offered: Vec<&str> = control_options(kind).iter().map(|o| o.0).collect();
        for k in all.iter().copied() {
            let body =
                format!("(component [glow (toggle true) x ({kind} {start} {k} {})] (outputs :c (td/constantCHOP :id \"c\")))", value(k));
            let taken = compile(&format!("(module t) (defpatch main [] {body})"));
            assert_eq!(taken.is_ok(), offered.contains(&k), "({kind} ... {k}): {:?}", taken.err());
        }
    }
    let given = [
        (":class", "geometryCOMP"),
        (":id", "\"y\""),
        (":named", "\"y\""),
        (":as", "self"),
        (":pars", "{:tx 1.0}"),
        (":flags", "{:viewer true}"),
        (":inputs", "[s]"),
        (":under", "(ref o)"),
        (":initial", ":empty"),
        (":after", "[s]"),
        (":resource", "\"r\""),
        (":content", "\"text\""),
    ];
    for (k, v) in given {
        let class = if k == ":class" { "" } else { ":class geometryCOMP" };
        let body = format!(
            "(let [s (td/constantCHOP :id \"s\") o (td/nullCOMP :id \"o\") x (component {class} {k} {v} (td/nullCHOP :id \"n\" :inputs [s]))] (outputs :x x))"
        );
        let taken = compile(&format!("(module t) (defpatch main [] {body})"));
        assert_eq!(taken.is_ok(), COMPONENT.iter().any(|o| o.0 == k), "(component {k} {v}): {:?}", taken.err());
    }
    assert!(COMPONENT.iter().all(|o| given.iter().any(|g| g.0 == o.0)));
}

/// Words in a list of a pattern of Vim, `(a|b|c)`.
fn listed(line: &str) -> Vec<String> {
    let from = line.find("<=(").map_or(0, |i| i + 3);
    line[from..].split(')').next().unwrap().split('|').map(|w| w.replace('\\', "")).collect()
}

#[test]
fn guides_and_highlighting_know_every_word_and_no_other() {
    let ours: BTreeSet<&str> = WORDS.iter().map(|w| w.name).collect();
    // A form that is gone stays gone everywhere.
    assert!(!ours.contains("extern") && describe("extern").is_none());
    let guide = read("docs/USAGE.md");
    let code: Vec<&str> =
        guide.split('`').skip(1).step_by(2).flat_map(|c| c.split(|c: char| c.is_whitespace() || "()[]{}".contains(c))).collect();
    let missing: Vec<_> = ours.iter().filter(|w| !code.contains(w)).collect();
    assert!(missing.is_empty(), "docs/USAGE.md does not mention {missing:?}");
    let vim = read("editors/nvim/syntax/tdl.vim");
    let groups = ["tdlSpecial", "tdlBuiltin", "tdlControl", "tdlDefine"].map(|g| format!("syntax match {g} \"\\v\\(@1<=("));
    let lit: BTreeSet<String> = vim.lines().filter(|l| groups.iter().any(|g| l.starts_with(g))).flat_map(listed).collect();
    // Signs have a pattern of their own.
    let words: BTreeSet<String> =
        ours.iter().filter(|w| w.contains(|c: char| c.is_ascii_alphabetic()) || **w == "->").map(|w| w.to_string()).collect();
    let more: Vec<_> = lit.difference(&words).filter(|w| *w != "syntax-rules").collect();
    let less: Vec<_> = words.difference(&lit).collect();
    assert!(more.is_empty() && less.is_empty(), "syntax/tdl.vim has {more:?} too many and lacks {less:?}");
    let plugin = read("editors/nvim/ftplugin/tdl.lua");
    let indent = plugin.split("o.lispwords = \"").nth(1).unwrap().split('"').next().unwrap();
    assert!(indent.split(',').all(|w| ours.contains(w) || w == "syntax-rules"), "{indent}");
}

/// `tdl COMMAND --option` in the guides exists.
#[test]
fn every_command_in_the_guides_exists() {
    let help = |c: &[&str]| {
        let (code, text) = run_tdl(root().as_path(), &[c, &["--help"]].concat());
        (code == 0).then_some(text)
    };
    let files = [
        "README.md",
        "docs/USAGE.md",
        "docs/BRIDGE.md",
        "docs/COOK.md",
        "docs/OPTIMIZER.md",
        "agents/AGENTS.md",
        "agents/skills/tdl/SKILL.md",
    ];
    let texts: Vec<_> = files.map(String::from).into_iter().chain(example_readmes()).map(|f| (f.clone(), read(&f))).collect();
    let mut n = BTreeSet::new();
    for (file, text) in &texts {
        let lines = text.lines().map(str::trim).filter(|l| l.starts_with("tdl "));
        for c in text.split('`').filter(|c| c.starts_with("tdl ") && !c.contains('\n')).chain(lines) {
            let c = c.split(" #").next().unwrap();
            let words: Vec<&str> = c.split_whitespace().skip(1).collect();
            let name = |w: &&&str| w.chars().all(|c| c.is_ascii_lowercase() || c == '-') && !w.starts_with('-');
            let cmd: Vec<&str> = words.iter().take_while(name).take(2).copied().collect();
            n.insert((
                file,
                cmd,
                words.iter().filter(|w| w.starts_with("--")).map(|w| w.split('=').next().unwrap().to_string()).collect::<Vec<_>>(),
            ));
        }
    }
    let mut known: std::collections::BTreeMap<Vec<&str>, Option<String>> = Default::default();
    for (file, cmd, options) in &n {
        let Some(first) = cmd.first() else { continue };
        let mut text = known.entry(vec![first]).or_insert_with(|| help(&[first])).clone().unwrap_or_else(|| panic!("{file}: tdl {first}"));
        // The second word is a command or an argument.
        if text.contains("<COMMAND>") && cmd.len() > 1 {
            text = known.entry(cmd.clone()).or_insert_with(|| help(cmd)).clone().unwrap_or_else(|| panic!("{file}: tdl {cmd:?}"));
        }
        for o in options {
            assert!(text.contains(o.trim_end_matches([']', ',', '.'])), "{file}: tdl {cmd:?} {o}");
        }
    }
    assert!(n.len() > 80, "{}", n.len());
}

#[test]
fn the_command_line_explains_words_and_keywords() {
    let said = |w: &str| run_tdl(root().as_path(), &["explain", "--", w]);
    for (w, part) in [
        ("component", ":initial"),
        (":under", "bottom"),
        ("slider", ":enable"),
        ("->", "first argument"),
        ("E410", "meaning"),
        ("E721", "tdl plan"),
    ] {
        let (code, text) = said(w);
        assert!(code == 0 && text.contains(part), "{w}: {text}");
    }
    assert!(WORDS.iter().all(|w| describe(w.name).is_some()));
    use tdl::diag::{CODES, REPAIRS};
    assert!(REPAIRS.iter().all(|r| CODES.iter().any(|c| c.0 == r.0)));
}
