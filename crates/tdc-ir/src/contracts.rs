//! Generated expressions that lowering may write into a parameter.
use tdc_types::types::PyAst;

fn parent(up: &str) -> String {
    if up == "1" { "parent()".into() } else { format!("parent({up})") }
}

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
        PyAst::Call("menu-index", v) => format!("{}.menuIndex", render(&v[0], path)),
        PyAst::Call(f, v) => format!("{f}({})", v.iter().map(|x| render(x, path)).collect::<Vec<_>>().join(", ")),
        PyAst::Property(s, p) if path(s).starts_with('^') => format!("{}.{p}", parent(&path(s)[1..])),
        PyAst::Property(s, p) => format!("op({}).{p}", q(&path(s))),
        // The operator whose parameter this is.
        PyAst::Param(s, p) if path(s) == "." => format!("me.par.{p}"),
        // `^2` is the component around the component that holds the operator.
        PyAst::Param(s, p) if path(s).starts_with('^') => format!("{}.par.{p}", parent(&path(s)[1..])),
        PyAst::Param(s, p) => format!("op({}).par.{p}", q(&path(s))),
        PyAst::Channel(s, c) if c.chars().all(|c| c.is_ascii_digit()) => format!("op({})[{c}]", q(&path(s))),
        PyAst::Channel(s, c) => format!("op({})[{}]", q(&path(s)), q(c)),
    }
}

/// What a body reads from the operator `key`: names of parameters, and whether it reads channels or properties.
pub fn uses<'b>(body: &'b PyAst, key: &str, params: &mut Vec<&'b str>, data: &mut bool) {
    match body {
        PyAst::Num(_) => {}
        PyAst::Bin(_, a, b) => {
            uses(a, key, params, data);
            uses(b, key, params, data);
        }
        PyAst::Neg(a) => uses(a, key, params, data),
        PyAst::Call(_, v) => v.iter().for_each(|x| uses(x, key, params, data)),
        PyAst::Param(k, p) if k == key => params.push(p),
        PyAst::Property(k, _) | PyAst::Channel(k, _) if k == key => *data = true,
        PyAst::Param(..) | PyAst::Property(..) | PyAst::Channel(..) => {}
    }
}
