//! Short help for the forms and functions of the language. Which words there are, and what they take, the compiler decides; tests compare both.
use super::help::call;
use super::tree::{Item, Shape, read};
use serde_json::{Value, json};

pub struct Word {
    pub name: &'static str,
    /// Ways to write it, without brackets and without the name. A keyword in capitals stands for one that the program chooses.
    pub calls: &'static [&'static str],
    pub about: &'static str,
}

const fn w(name: &'static str, calls: &'static [&'static str], about: &'static str) -> Word {
    Word { name, calls, about }
}

pub const WORDS: &[Word] = &[
    w(
        "let",
        &["[name value ...] body"],
        "Names values for the body. Every name can use the ones before it, and hides a macro of the same name.",
    ),
    w("->", &["x (f a) ..."], "Puts x in as the first argument of the first form, the result into the next one."),
    w("if", &["condition then else"], "Chooses while compiling. The condition is static; use `select` for a signal."),
    w("for", &["[x list :key value] body"], "One value per item of a static list. The key keeps operators apart when the list changes."),
    w("outputs", &[":NAME value ..."], "Last form of a patch: its results by name."),
    w("get", &["record :FIELD"], "One field of a record."),
    w("fn", &["[x ...] body"], "A function without a name, for map, filter, fold and sort-by."),
    w("state", &["name T :init value :clock :frame :key \"text\""], "A value that is kept from frame to frame."),
    w("next", &["state value"], "Value of a state in the next frame."),
    w("prev", &["state"], "Value of a state in the previous frame."),
    w(
        "rec",
        &["[[a T] value ...] body"],
        "Operators that refer to each other. T is a family, or a class written td/CLASS. No value may depend on itself without a delay: an operator made for that takes the start as a wire and the end of the loop as a parameter, `(ref end)`.",
    ),
    w("iterate", &["[x start ...] :max n :while condition body"], "A bounded loop within one frame. Simulated only."),
    w("clone", &["\"key\" value"], "Copies a value with state on purpose."),
    w(
        "component",
        &["value", "[name (slider start min max) ...] value", ":class CLASS :initial :empty :flags {} :PARAMETER 1.0 [controls] value"],
        "Puts all operators of the value into a component of its own, named by its `let` name. Controls in brackets become custom parameters. `:class` chooses another class of component, whose parameters are written like those of an operator. A wire takes what the value gives; `(ref name)` means the component where a component fits. Several results are a record, `{:a a :b b}`, read with `(get name :a)`. A macro does not see the controls, so pass them as arguments.",
    ),
    w(
        "slider",
        &["start min max :clamp false"],
        "Control of a component: a number that a person moves. Whole numbers make steps. With `:clamp false` it may leave its range.",
    ),
    w("toggle", &["true"], "Control of a component: on or off."),
    w("button", &[""], "Control of a component: a pulse. It is on for one frame."),
    w("hold", &[""], "Control of a component: on as long as it is pressed."),
    w("choice", &["\"a\" [\"a\" \"b\"] :labels [\"A\" \"B\"]"], "Control of a component: one of several words."),
    w("combo", &["\"a\" [\"a\" \"b\"] :labels [\"A\" \"B\"]"], "Control of a component: a text with proposals."),
    w("text", &["\"start\""], "Control of a component: a text."),
    w("file", &["\"path\""], "Control of a component: a file to open."),
    w("save-file", &["\"path\""], "Control of a component: a file to write."),
    w("folder", &["\"path\""], "Control of a component: a folder."),
    w("pick", &["CHOP \"path\""], "Control of a component: an operator of a family, for parameters that name an operator."),
    w("python", &["", "\"text\""], "Control of a component: a Python parameter. A text in it is code, so it needs the policy `open`."),
    w(
        "sequence",
        &["blocks [name control ...]"],
        "Control of a component: equal blocks of controls, to which a person can add more. Read them with (get (at name 0) :field).",
    ),
    w("color", &["r g b :min low :max high :clamp false"], "Control of a component: a color. Read it with (get name :r), :g and :b."),
    w("rgba", &["r g b a :min low :max high :clamp false"], "Control of a component: a color with alpha."),
    w("xy", &["x y :min low :max high :clamp false"], "Control of a component: two numbers, read with (get name :x)."),
    w("xyz", &["x y z :min low :max high :clamp false"], "Control of a component: three numbers, read with (get name :x)."),
    w("xyzw", &["x y z w :min low :max high :clamp false"], "Control of a component: four numbers."),
    w("uv", &["u v :min low :max high :clamp false"], "Control of a component: a place on a picture."),
    w("uvw", &["u v w :min low :max high :clamp false"], "Control of a component: a place on a surface."),
    w("wh", &["w h :min low :max high :clamp false"], "Control of a component: width and height."),
    w(
        "module",
        &["name"],
        "First form of a file. The name is the path below a directory in `modules` of tdl.toml: `src/lib/shapes.tdl` begins with `(module lib.shapes)`.",
    ),
    w(
        "use",
        &["module :as name"],
        "Makes the definitions of another file available as name/definition: `(use lib.shapes :as s)`, then `(s/ring 5)`.",
    ),
    w("def", &["name value", "name T value"], "A constant."),
    w("defn", &["name [[x T] ...] T body"], "A function. The result type `component` gives a component with its controls."),
    w("defpatch", &["name [[input T] ...] body"], "A network. It ends with `outputs`."),
    w("deftype", &["name T"], "Another name for a type."),
    w(
        "define-syntax",
        &["name (syntax-rules () ((_ x ...) template) ...)"],
        "A macro. Every use makes operators of its own, named after the `let` name of the use: with `:id \"filter\"` in a `let` of the template, `low` gives `low` and `low_filter`. The last operator of the template gets no `:id`, and a name with `_` at the use gives longer names.",
    ),
    w("begin", &["definition ..."], "Several definitions from one macro."),
    w(
        "td-expr",
        &["T :reads {:x (ref op)} :body expression"],
        "A live expression on a parameter. The body takes numbers, (channel :x 0), (param :x :Name), (property :x :width), names of controls, + - * /, abs, min and max. A parameter with a unit menu needs that menu set as well.",
    ),
    w(
        "py-expr",
        &["T :source (asset \"file.py\") :reads [(ref operator)] :reason \"why\""],
        "A Python expression from a file of the project, with its result type. `opaque` takes the text itself.",
    ),
    w("asset", &["\"file\""], "A file of the project."),
    w(
        "asset-data",
        &["\"file.json\""],
        "What a file of the project holds, as if it were written here: JSON as records and lists, anything else as one text.",
    ),
    w("+", &["a b ..."], "Sum."),
    w("-", &["a", "a b ..."], "Difference, or the negative of one value."),
    w("*", &["a b ..."], "Product."),
    w("/", &["a b"], "Quotient."),
    w("min", &["a b ..."], "Smallest value."),
    w("max", &["a b ..."], "Largest value."),
    w("mod", &["a b"], "Remainder."),
    w("abs", &["a"], "Value without its sign."),
    w("neg", &["a"], "Negative."),
    w("floor", &["a"], "Next whole number below."),
    w("sqrt", &["a"], "Square root."),
    w("clamp", &["a low high"], "Keeps a value between two limits."),
    w("sin-cycle", &["turns"], "Sine; 1.0 is a full turn."),
    w("cos-cycle", &["turns"], "Cosine; 1.0 is a full turn."),
    w("sin-rad", &["radians"], "Sine of an angle in radians."),
    w("cos-rad", &["radians"], "Cosine of an angle in radians."),
    w("sin-deg", &["degrees"], "Sine of an angle in degrees."),
    w("cos-deg", &["degrees"], "Cosine of an angle in degrees."),
    w("<", &["a b"], "Less than."),
    w("<=", &["a b"], "Less than or equal."),
    w(">", &["a b"], "Greater than."),
    w(">=", &["a b"], "Greater than or equal."),
    w("=", &["a b"], "Equal."),
    w("not=", &["a b"], "Different."),
    w("and", &["a b ..."], "All are true."),
    w("or", &["a b ..."], "At least one is true."),
    w("not", &["a"], "The opposite."),
    w("select", &["condition then else"], "Chooses between two signals in every frame."),
    w("lag", &["signal :attack (seconds a) :release (seconds r) :key \"text\""], "Follows a signal slowly. Keeps state."),
    w("resample", &["signal :to :DOMAIN :policy :hold"], "Moves a signal to another clock. Policy: :hold, :mean or :last."),
    w("f32", &["a"], "Converts to F32."),
    w("f64", &["a"], "Converts to F64."),
    w("int", &["a"], "Converts to Int."),
    w("str", &["part ..."], "Joins static values to text."),
    w("range", &["end", "start end"], "List of whole numbers; the end is left out."),
    w("map", &["f list"], "Applies a function to every item."),
    w("filter", &["f list"], "Items for which the function is true."),
    w("fold", &["f start list"], "Combines all items, from left to right."),
    w("zip", &["a b"], "Pairs of two lists, as records with :first and :second."),
    w("sort-by", &["f list"], "Items ordered by a number or text."),
    w("concat", &["list ..."], "Joins lists."),
    w("reverse", &["list"], "Items in opposite order."),
    w("count", &["list"], "Number of items."),
    w("at", &["list index"], "One item. The first has the index 0."),
    w("seconds", &["n"], "A time."),
    w("frames", &["n"], "A time in frames."),
    w("samples", &["n"], "A time in samples."),
    w("hz", &["n"], "A frequency."),
    w("degrees", &["n"], "An angle."),
    w("radians", &["n"], "An angle."),
    w("cycles", &["n"], "An angle in full turns."),
    w("to-seconds", &["time :rate (hz n)"], "Converts a time. Frames and samples need the rate."),
    w("to-radians", &["angle"], "Converts an angle."),
    w("to-degrees", &["angle"], "Converts an angle."),
    w("to-cycles", &["angle"], "Converts an angle."),
    w("magnitude", &["quantity"], "The plain number of a quantity."),
    w("port", &["operator index"], "Another output of an operator."),
    w("ref", &["operator"], "Names an operator for a parameter or an expression, without a wire."),
    w(
        "direct",
        &["operator"],
        "Like `ref` in a parameter of an operator, but the parameter names the operator itself, also in another component: no In or Out operators lead there. For what a component only consults, such as a shared bus.",
    ),
    w(
        "with",
        &["component :CONTROL value ... :flags {} :under (ref other) :named \"name\" :pars {}"],
        "Gives one instance of a component its own values and drivers: `[b (with (voice source) :gain 0.5)]`. A control that is not named stays free for the person.",
    ),
    w("param", &["(ref operator) :NAME"], "A parameter of another operator."),
    w(
        "channel",
        &["operator index", "operator \"name\""],
        "One channel, by number or name. In a `td-expr` the operator is a key of `:reads`: (channel :x 0).",
    ),
    w("reduce", &["stream :policy :mean"], "One value per frame from a stream. Policy: :mean, :last, :max or :rms."),
    w("cross", &["a b :amount k"], "Blends two images."),
    w("black-like", &["image"], "A black image of the same kind, to start a state."),
    w(
        "external",
        &["\"name\" T :reads :none"],
        "An operator that already exists in TouchDesigner. It is only read, never changed or removed. As a wire it has to stand in the same component; one elsewhere is named by its path in a parameter, `(ref (external \"/project1/other\" T))`.",
    ),
    w("none", &[""], "An empty input."),
    w("keep-observed", &[""], "Leaves a parameter as it is in TouchDesigner."),
    w("reset-to-default", &[""], "Sets a parameter back."),
    w("bind", &["(param (ref operator) :NAME)", "control"], "Binds a parameter to another one, or to a control: moving one moves both."),
    w(
        "opaque",
        &[":expression \"text\"", ":expression \"{src}[0] % 2\" :reads {:src (ref operator)}", ":bind \"text\""],
        "An expression or a bind as TouchDesigner writes it. Nothing interprets it, and only the policy `open` takes it. `:reads` declares the operators that it reads; `{src}` in the text becomes a call of that operator, or the value of a channel.",
    ),
    w("export", &["(channel operator \"name\")", "signal"], "Exports a channel to the parameter, without an expression in it."),
    w("pulse", &[""], "Declares a pulse. No plan presses it; `tdl pulse OPERATOR PARAMETER` does, once."),
    w("separate-ports", &["list"], "Gives every item of a list an output of its own."),
    w("op-class", &["operator"], "Class of an operator, as text."),
    w("op-family", &["operator"], "Family of an operator, as text."),
    w("op-id", &["operator"], "Path of an operator in the program."),
    w("class-family", &["\"class\""], "Family of a class."),
    w("class-params", &["\"class\""], "Parameters of a class: name, type, page and menu."),
    w("vec", &["x y ..."], "A vector."),
    w("assert", &["condition \"message\" value"], "Stops the build with the message unless the condition holds."),
];

/// Words that only the body of a `td-expr` knows. What else it takes has the same meaning as outside.
const IN_EXPRESSIONS: &[Word] = &[
    w(
        "property",
        &[":KEY :width"],
        "Only in a `td-expr`: a size, length or rate of an operator in `:reads`. There are :width, :height, :numChans, :numSamples and :rate.",
    ),
    w("menu-index", &["name"], "Only in a `td-expr`: the place of the chosen item of a `choice` or `combo`, from 0."),
];

/// Keywords with their help.
pub type Keywords = &'static [(&'static str, &'static str)];

/// Keywords of operators that are not parameters.
pub const RESERVED: Keywords = &[
    (
        ":id",
        "Identity of the operator, which stays when the program around it changes. Its name in TouchDesigner follows from it. A path begins with a slash: \"/high/filter\". An operator never changes its class: another class needs another `:id`.",
    ),
    (
        ":named",
        "Name of the operator in TouchDesigner, where it is to be another one than its identity gives. Changing it renames the operator.",
    ),
    (":inputs", "Wires, in order: [a b]."),
    (":pars", "Parameters whose names are reserved words: {:id \"1\"}."),
    (":flags", "Switches of the operator: {:render true :display true}. One that is not named stays as it is."),
    (":after", "Operators that have to be done first."),
    (":resource", "A device or file that only one operator may use."),
    (":content", "Text of a DAT, the rows of a table [[\"a\" \"b\"] [\"1\" \"2\"]], or (asset \"file\")."),
    (
        ":under",
        "The 3D object or panel above it: (ref body). A wire leads from its bottom to the top of this one. (keep-observed) leaves it as it is.",
    ),
];

/// Keywords of components that are not parameters.
pub const COMPONENT: Keywords = &[
    (":class", "Class of the component, such as one for 3D objects or for panels. Without it: a plain one."),
    (":id", "Identity of the component, instead of its `let` name. Its name in TouchDesigner follows from it."),
    (":named", "Name of the component in TouchDesigner, where it is to be another one than its identity gives."),
    (":as", "A name for the component itself, for use in its body: `:as self`, then `(param (ref self) :tx)`."),
    (":pars", "Parameters whose names are words of the language: {:id \"1\"}."),
    (":flags", "Switches of the component: {:render true :allow-cooking false}. One that is not named stays as it is."),
    (
        ":inputs",
        "Connectors in this order, for everything named, also if only code in the component reads it: [clock beat]. Rarely needed.",
    ),
    (
        ":under",
        "The 3D object or panel above it: (ref body). A wire leads from its bottom to the top of this one. (keep-observed) leaves it as it is.",
    ),
    (":initial", "`:initial :empty` removes what TouchDesigner itself puts into a new component, such as a first shape."),
];

/// Options that every control takes, beside those that its own help names.
const CONTROL: Keywords = &[
    (":label", "Text beside the control, instead of its name."),
    (":help", "Text that TouchDesigner shows while the mouse rests on it."),
    (":line", "`true` draws a line above it."),
    (":locked", "`true`: only code can change it."),
    (":enable", "Name of a toggle or hold that stands before it: active only while that one is on."),
];

/// What stands between controls, and counts for those that follow.
pub const BETWEEN: Keywords = &[(":page", "Starts a page with this name."), (":header", "Writes this title.")];

/// The options of a control with their help, or nothing if this is no kind of control.
pub fn control_options(kind: &str) -> Vec<(&'static str, &'static str)> {
    let Some(w) = word(kind).filter(|_| tdc_compiler::controls::NAMES.contains(&kind)) else { return vec![] };
    // The compiler looks for the toggle of a sequence nowhere.
    let common = CONTROL.iter().filter(|k| kind != "sequence" || k.0 != ":enable").copied();
    keywords(w).into_iter().map(|k| (k, w.about)).chain(common).collect()
}

/// All words by group with the first sentence of their help. The tables of the compiler say which there are.
pub fn list() -> Value {
    let first = |about: &str| about.split_once(". ").map_or(about.to_string(), |(s, _)| format!("{s}."));
    let group = |names: &[&str]| {
        let help = |n: &str| word(n).or_else(|| IN_EXPRESSIONS.iter().find(|w| w.name == n)).map_or("", |w| w.about);
        names.iter().map(|n| (n.to_string(), json!(first(help(n))))).collect::<serde_json::Map<_, _>>()
    };
    let option = |n: &&str| {
        let k = format!(":{n}");
        let about = COMPONENT.iter().find(|o| o.0 == k).map_or("", |o| o.1);
        (k, json!(first(about)))
    };
    json!({
        "forms": group(crate::expand::SPECIAL),
        "functions": group(crate::builtins::NAMES),
        "component_options": tdc_compiler::native::COMPONENT.iter().map(option).collect::<serde_json::Map<_, _>>(),
        "controls": group(&tdc_compiler::controls::NAMES),
        "in_td_expr": group(&tdc_compiler::expression::WORDS),
    })
}

/// The help for a word of the language or for a keyword such as `:under`, for the command line.
pub fn describe(name: &str) -> Option<Value> {
    let rows = |k: &[(&str, &str)]| k.iter().map(|(k, about)| json!({"write": k, "about": about})).collect::<Vec<_>>();
    if let Some(w) = word(name) {
        let options = if name == "component" { rows(COMPONENT) } else { rows(&control_options(name)) };
        let mut v = json!({"word": name, "write": w.calls.iter().map(|c| call(name, c)).collect::<Vec<_>>(), "about": w.about});
        if !options.is_empty() {
            v["options"] = json!(options);
        }
        return Some(v);
    }
    if let Some(w) = IN_EXPRESSIONS.iter().find(|w| w.name == name) {
        return Some(json!({"word": name, "write": w.calls.iter().map(|c| call(name, c)).collect::<Vec<_>>(), "about": w.about}));
    }
    let places = [("operator", RESERVED), ("component", COMPONENT), ("control", CONTROL), ("between controls", BETWEEN)];
    let found = places.iter().flat_map(|(at, all)| all.iter().filter(|k| k.0 == name).map(move |k| json!({"in": at, "about": k.1})));
    let found: Vec<Value> = found.collect();
    (!found.is_empty()).then(|| json!({"word": name, "options": found}))
}

pub fn word(name: &str) -> Option<&'static Word> {
    WORDS.iter().find(|w| w.name == name)
}

/// Keyword arguments that the help of a word mentions. What stands behind one is its value, also if that is a keyword: `:policy :hold`.
pub fn keywords(w: &Word) -> Vec<&'static str> {
    fn collect(text: &'static str, items: &[Item], out: &mut Vec<&'static str>) {
        let mut rest = items.iter();
        while let Some(x) = rest.next() {
            let t = x.text(text);
            if x.shape == Shape::Vector {
                collect(text, &x.items, out);
            } else if x.shape == Shape::Atom && t.starts_with(':') {
                rest.next();
                if t[1..].starts_with(|c: char| c.is_ascii_lowercase()) && !out.contains(&t) {
                    out.push(t);
                }
            }
        }
    }
    let mut out = vec![];
    w.calls.iter().for_each(|c| collect(c, &read(c), &mut out));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_of_the_language_has_help() {
        let controls = &tdc_compiler::controls::NAMES;
        for n in crate::expand::SPECIAL.iter().chain(crate::builtins::NAMES).chain(controls) {
            assert!(word(n).is_some(), "{n}");
        }
        assert_eq!(WORDS.len(), crate::expand::SPECIAL.len() + crate::builtins::NAMES.len() + controls.len());
    }

    /// The list is made from the tables that the compiler works with, so a word without help shows up here.
    #[test]
    fn the_list_has_every_word_that_the_compiler_takes_with_a_description() {
        let v = list();
        let names = |k: &str| v[k].as_object().unwrap().keys().cloned().collect::<std::collections::BTreeSet<_>>();
        let has = |k: &str, table: &[&str], sign: &str| {
            assert_eq!(names(k), table.iter().map(|n| format!("{sign}{n}")).collect(), "{k}");
        };
        has("forms", crate::expand::SPECIAL, "");
        has("functions", crate::builtins::NAMES, "");
        has("component_options", &tdc_compiler::native::COMPONENT, ":");
        has("controls", &tdc_compiler::controls::NAMES, "");
        has("in_td_expr", &tdc_compiler::expression::WORDS, "");
        assert_eq!(COMPONENT.len(), tdc_compiler::native::COMPONENT.len());
        for (group, words) in v.as_object().unwrap() {
            for (n, about) in words.as_object().unwrap() {
                let about = about.as_str().unwrap();
                assert!(about.len() > 3 && !about.contains('\n'), "{group}: {n} has no help");
                assert!(describe(n).is_some(), "{n}");
            }
        }
        // The properties are named in the help of one word.
        let property = IN_EXPRESSIONS.iter().find(|w| w.name == "property").unwrap();
        assert!(tdc_compiler::expression::PROPERTIES.iter().all(|p| property.about.contains(&format!(":{p}"))));
    }

    /// The table of the compiler knows how many arguments a function has and which keywords.
    #[test]
    fn the_help_shows_calls_that_the_compiler_takes() {
        for (w, (least, most)) in WORDS.iter().filter_map(|w| Some((w, crate::builtins::arity(w.name)?))) {
            for c in w.calls {
                let items = read(c);
                let mut n = 0;
                let mut rest = items.iter();
                while let Some(x) = rest.next() {
                    match x.text(c) {
                        "..." => n = n.max(least),
                        // One without a value behind it is an argument itself: `(param op :NAME)`.
                        t if t.starts_with(':') => n += usize::from(rest.next().is_none()),
                        _ => n += 1,
                    }
                }
                assert!((least..=most).contains(&n), "({} {c}) shows {n} arguments, the function takes {least} to {most}", w.name);
            }
            let mut said: Vec<&str> = keywords(w).iter().map(|k| &k[1..]).collect();
            said.sort_unstable();
            if let Some(keys) = crate::builtins::keywords(w.name) {
                let mut keys = keys.to_vec();
                keys.sort_unstable();
                assert_eq!(said, keys, "{}", w.name);
            }
        }
        let names: Vec<&str> = RESERVED.iter().map(|k| &k.0[1..]).collect();
        let all = tdc_compiler::native::RESERVED;
        assert!(names.len() == all.len() && names.iter().all(|n| all.contains(n)), "{names:?}, the compiler has {all:?}");
    }
}
