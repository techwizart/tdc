//! Short help for the forms and functions of the language.

pub struct Word {
    pub name: &'static str,
    /// Ways to write it, without brackets and without the name.
    pub calls: &'static [&'static str],
    pub about: &'static str,
}

const fn w(name: &'static str, calls: &'static [&'static str], about: &'static str) -> Word {
    Word { name, calls, about }
}

pub const WORDS: &[Word] = &[
    w("let", &["[name value ...] body"], "Names values for the body. Every name can use the ones before it."),
    w("->", &["x (f a) ..."], "Puts x in as the first argument of the first form, the result into the next one."),
    w("if", &["condition then else"], "Chooses while compiling. The condition is static; use `select` for a signal."),
    w("for", &["[x list :key key] body"], "One value per item of a static list. The key keeps operators apart when the list changes."),
    w("outputs", &[":name value ..."], "Last form of a patch: its results by name."),
    w("get", &["record :field"], "One field of a record."),
    w("fn", &["[x ...] body"], "A function without a name, for map, filter, fold and sort-by."),
    w("state", &["name T :init value :clock :frame :key \"key\""], "A value that is kept from frame to frame."),
    w("next", &["state value"], "Value of a state in the next frame."),
    w("prev", &["state"], "Value of a state in the previous frame."),
    w(
        "rec",
        &["[[a T] value ...] body"],
        "Operators that refer to each other. T is a family, or a class written td/CLASS. No value may depend on itself without a delay.",
    ),
    w("iterate", &["[x start ...] :max n :while condition body"], "A bounded loop within one frame. Simulated only."),
    w("clone", &["\"key\" value"], "Copies a value with state on purpose."),
    w(
        "component",
        &["value", "[name (slider start min max) ...] value", ":class CLASS :initial :empty :flags {} :parameter 1.0 [controls] value"],
        "Puts all operators of the value into a component of its own, named by its `let` name. Controls in brackets become custom parameters. `:class` chooses another class of component, whose parameters are written like those of an operator. A wire takes what the value gives; `(ref name)` means the component where a component fits.",
    ),
    w("slider", &["start min max :clamp true"], "Control of a component: a number that a person moves. Whole numbers make steps."),
    w("toggle", &["true"], "Control of a component: on or off."),
    w("button", &[""], "Control of a component: a pulse. It is on for one frame."),
    w("hold", &[""], "Control of a component: on as long as it is pressed."),
    w("choice", &["\"a\" [\"a\" \"b\"]"], "Control of a component: one of several words."),
    w("combo", &["\"a\" [\"a\" \"b\"]"], "Control of a component: a text with proposals."),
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
    w("color", &["r g b"], "Control of a component: a color. Read it with (get name :r), :g and :b."),
    w("rgba", &["r g b a"], "Control of a component: a color with alpha."),
    w("xy", &["x y"], "Control of a component: two numbers, read with (get name :x)."),
    w("xyz", &["x y z :min low :max high"], "Control of a component: three numbers, read with (get name :x)."),
    w("xyzw", &["x y z w"], "Control of a component: four numbers."),
    w("uv", &["u v"], "Control of a component: a place on a picture."),
    w("uvw", &["u v w"], "Control of a component: a place on a surface."),
    w("wh", &["w h"], "Control of a component: width and height."),
    w("module", &["name"], "First form of a file."),
    w("use", &["module :as short"], "Makes the definitions of another file available as short/name."),
    w("def", &["name T value"], "A constant."),
    w("defn", &["name [[x T] ...] T body"], "A function."),
    w("defpatch", &["name [[input T] ...] body"], "A network. It ends with `outputs`."),
    w("deftype", &["name T"], "Another name for a type."),
    w("define-syntax", &["name (syntax-rules () ((_ x ...) template) ...)"], "A macro."),
    w("begin", &["definition ..."], "Several definitions from one macro."),
    w(
        "td-expr",
        &["T :reads {:x (ref op)} :body expression"],
        "A live expression on a parameter. The body takes numbers, (channel :x 0), + - * /, abs, min and max.",
    ),
    w("py-expr", &["(asset \"file\") :reads [...] :reason \"why\""], "A Python expression from a file."),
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
    w("lag", &["signal :attack (seconds a) :release (seconds r) :key \"key\""], "Follows a signal slowly. Keeps state."),
    w("resample", &["signal :to :domain :policy :hold"], "Moves a signal to another clock. Policy: :hold, :mean or :last."),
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
        "with",
        &["component :control value ... :flags {} :under (ref other)"],
        "Gives one instance of a component its own values and drivers: `[b (with (voice source) :gain 0.5)]`.",
    ),
    w("param", &["(ref operator) :Name"], "A parameter of another operator."),
    w("channel", &["operator index", ":name index"], "One channel, by number or name."),
    w("reduce", &["stream :policy :mean"], "One value per frame from a stream. Policy: :mean, :last, :max or :rms."),
    w("cross", &["a b :amount k"], "Blends two images."),
    w("black-like", &["image"], "A black image of the same kind, to start a state."),
    w("external", &["\"name\" T :reads :none"], "An operator that already exists in TouchDesigner. It is only read."),
    w("none", &[""], "An empty input."),
    w("keep-observed", &[""], "Leaves a parameter as it is in TouchDesigner."),
    w("reset-to-default", &[""], "Sets a parameter back."),
    w("bind", &["(param (ref operator) :Name)"], "Binds a parameter to another one."),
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

/// Keywords with their help.
pub type Keywords = &'static [(&'static str, &'static str)];

/// Keywords of operators that are not parameters.
pub const RESERVED: Keywords = &[
    (
        ":id",
        "Identity of the operator, which stays when the program around it changes. Its name in TouchDesigner follows from it. A path begins with a slash: \"/high/filter\".",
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

pub fn word(name: &str) -> Option<&'static Word> {
    WORDS.iter().find(|w| w.name == name)
}

/// Keyword arguments that the help of a word mentions.
pub fn keywords(w: &Word) -> Vec<&'static str> {
    let mut v: Vec<&str> =
        w.calls.iter().flat_map(|c| c.split([' ', '[', ']', '(', ')', '{', '}'])).filter(|x| x.len() > 1 && x.starts_with(':')).collect();
    v.dedup();
    v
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
}
