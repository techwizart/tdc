//! Generated expressions that lowering may write into a parameter.
use tdc_types::types::PyAst;

/// Renders the restricted tree. Operator paths and names are always quoted literals.
pub fn render(e: &PyAst, path: &dyn Fn(&str) -> String) -> String {
    let q = |s: &str| {
        let mut o = String::from("'");
        for c in s.chars() {
            match c {
                '\'' | '\\' => {
                    o.push('\\');
                    o.push(c);
                }
                c if (c as u32) < 0x20 || c as u32 == 0x7f => o.push_str(&format!("\\x{:02x}", c as u32)),
                c => o.push(c),
            }
        }
        o + "'"
    };
    match e {
        PyAst::Num(n) => format!("{n:?}"),
        PyAst::Bin(o, a, b) => format!("({} {o} {})", render(a, path), render(b, path)),
        PyAst::Neg(a) => format!("(-{})", render(a, path)),
        PyAst::Call(f, v) => format!("{f}({})", v.iter().map(|x| render(x, path)).collect::<Vec<_>>().join(", ")),
        PyAst::Property(s, p) => format!("op({}).{p}", q(&path(s))),
        // `^2` is the component around the component that holds the operator.
        PyAst::Param(s, p) if path(s).starts_with('^') => match &path(s)[1..] {
            "1" => format!("parent().par.{p}"),
            n => format!("parent({n}).par.{p}"),
        },
        PyAst::Param(s, p) => format!("op({}).par.{p}", q(&path(s))),
        PyAst::Channel(s, c) if c.chars().all(|c| c.is_ascii_digit()) => format!("op({})[{c}]", q(&path(s))),
        PyAst::Channel(s, c) => format!("op({})[{}]", q(&path(s)), q(c)),
    }
}
