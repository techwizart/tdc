//! Types of components: what a value that comes from one means, `(component ...)` with its options and controls, and `with`.
use super::Checker;
use tdc_ir::graph::{EMPTY, INITIAL};
use tdc_schema::controls::{find as own_param, in_block};
use tdc_schema::resolve::{Contents, Fit};
use tdc_schema::schema::{Param, Params, nearest};
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::syntax::{ComponentForm, Node, Syn};
use tdc_types::types::*;

/// How well an operator fits a place, as a number.
pub(crate) fn rank(f: Fit) -> u8 {
    match f {
        Fit::Yes => 2,
        Fit::Open => 1,
        Fit::No => 0,
    }
}

/// Wires and parameters.
type Settings = (Option<Expr>, Vec<(String, Expr)>);
/// Names of options with the place of the name and the value.
type Options<'s> = Vec<(&'s str, &'s Syn, &'s Syn)>;

impl Checker<'_> {
    /// Decides what a value that comes from a component means. A wire takes what the body gives. `(ref box)` may name the component or the
    /// operator that it gives: `fit` says which of the two classes the place takes. If it takes both, the program has to say which.
    pub(crate) fn choose(&mut self, mut e: Expr, s: &Syn, fit: &dyn Fn(&str) -> Fit) -> Res<Expr> {
        let Ty::Comp { class, value, .. } = &e.ty else { return Ok(e) };
        if let Ty::Ref(inner) = &**value {
            let fits = (fit(inner), fit(class));
            return self.decide(e, s, fits);
        }
        e.ty = e.ty.plain();
        Ok(e)
    }

    /// Takes the operator in a component or the component, by how well each of them fits.
    fn decide(&mut self, mut e: Expr, s: &Syn, (operator, component): (Fit, Fit)) -> Res<Expr> {
        let (a, b) = (rank(operator), rank(component));
        if b > a {
            return Ok(self.component_of(e, s));
        }
        if let Ty::Comp { class, value, .. } = &e.ty
            && let Ty::Ref(inner) = &**value
            && a == b
            && a > 0
        {
            let m = format!("`{}` may mean the component, a {class}, or the {inner} that it gives; both fit here", s.print());
            // The name of the program where there is one, so that the advice can be copied.
            let of = s.list().and_then(|l| l.get(1)).unwrap_or(s).sym().map_or("box", |n| n.text.as_str());
            let fix = format!(
                "let the component give a record, such as `{{:out x}}`: then `(ref {of})` is the component and `(ref (get {of} :out))` the operator in it"
            );
            return Err(s.error("E210", m).fix(fix, None));
        }
        e.ty = e.ty.plain();
        Ok(e)
    }

    /// The component itself instead of what it gives.
    pub(crate) fn component_of(&self, e: Expr, s: &Syn) -> Expr {
        let Ty::Comp { class, .. } = &e.ty else { return e };
        let t = Ty::Ref(class.clone());
        self.expr(s, Kind::Builtin("component", vec![e], vec![]), t)
    }

    /// Decides between a component and the operator that it gives by the parameters that are read. `data` is a read of channels or sizes,
    /// which a component does not have. Custom parameters are in no catalog, so every component may have one that the catalog lacks.
    pub(crate) fn reader(&mut self, e: Expr, s: &Syn, params: &[&str], data: bool) -> Res<Expr> {
        let Ty::Comp { class, custom, own, value } = e.ty.clone() else { return Ok(e) };
        let Ty::Ref(inner) = *value else { return self.choose(e, s, &|_| Fit::Yes) };
        let classes = &self.target.catalog.classes;
        let fit = |c: &str, custom: bool| match classes.get(c) {
            Some(k) if params.iter().all(|p| k.params.contains_key(p)) => Fit::Yes,
            Some(k) if k.family == "COMP" && custom => Fit::Open,
            Some(_) => Fit::No,
            None => Fit::Yes,
        };
        let component = match class.as_str() {
            _ if data => Fit::No,
            // Its own controls are known, so a read of one means the component.
            c if !params.is_empty()
                && params.iter().all(|p| own_param(&own, p).is_some() || classes.get(c).is_some_and(|k| k.params.contains_key(p))) =>
            {
                Fit::Yes
            }
            // One of several components, of which nobody knows the class.
            "COMP" if inner != "COMP" => Fit::Open,
            c => fit(c, custom),
        };
        self.decide(e, s, (if data { Fit::Yes } else { fit(&inner, true) }, component))
    }

    /// `(component :class CLASS :id "name" :as name :initial :empty :inputs [...] :flags {...} :tx 0.0 :pars {...} [controls] body)`.
    pub(super) fn component(&mut self, s: &Syn, hint: Option<&Ty>) -> Res<Expr> {
        let f = ComponentForm::read(s)?;
        let named = !f.options.is_empty();
        if named && hint == Some(&Ty::Outputs) {
            let m = "the component of the whole project takes only controls in brackets; its class and parameters belong to the project";
            return Err(f.options[0].1.error("E211", m).fix("give a component inside it a `let` name: `[name (component ...)]`", None));
        }
        let base = self.target.adapters.lowering.get("component").map(|r| r.class.clone());
        let class = f.option("class").map(|v| self.component_class(v)).transpose()?;
        // Without a rule for the class nothing can be made; elaboration says so.
        let of = class.clone().or(base).unwrap_or_default();
        let bound = f.option("as").is_some();
        // The names of its controls end with it.
        let (controls, own, id, inputs, params, body) = self.scoped(vec![], |c| {
            let controls = c.component_names(&f, &of)?;
            let own = crate::controls::own(&controls);
            let id = f.option("id").map(|v| c.want_static(v, &Ty::Str, "the id of a component")).transpose()?;
            let (inputs, params) = c.component_options(&f, &of, &own)?;
            Ok((controls, own, id, inputs, params, c.infer_raw(f.body, hint)?))
        })?;
        let ty = match body.ty.clone() {
            t if hint == Some(&Ty::Outputs) => t,
            t => Ty::Comp { class: of, custom: named || !controls.is_empty(), own, value: Box::new(t.plain()) },
        };
        let c = Component { class, id, bound, inputs, params, controls, named, body };
        Ok(self.expr(s, Kind::Component(Box::new(c)), ty))
    }

    /// Brings the controls of a component and its own name into scope.
    fn component_names(&mut self, f: &ComponentForm, class: &str) -> Res<Vec<Control>> {
        let depth = self.scope.len();
        let controls = crate::controls::bind(self, f.controls.and_then(Syn::vector).unwrap_or(&[]))?;
        if let Some(v) = f.option("as") {
            let n = v.sym().ok_or_else(|| v.error("E103", "`:as` gives the component a name for its own body: `:as self`"))?;
            if self.scope[depth..].iter().any(|x| x.0 == *n) {
                return Err(v.error("E202", format!("`{}` is a control already", n.text)));
            }
            self.scope.push((n.clone(), Ty::Ref(class.into())));
        }
        Ok(controls)
    }

    /// Options of a component other than its names. Its flags and `:initial` are parameters too.
    fn component_options(&mut self, f: &ComponentForm, class: &str, own: &Own) -> Res<Settings> {
        let (mut fields, mut more, mut inputs) = (vec![], vec![], None);
        for (k, at, v) in &f.options {
            match *k {
                "class" | "as" | "id" => {}
                "inputs" if v.vector().is_none_or(|v| !v.is_empty()) => inputs = Some(self.component_inputs(v)?),
                "inputs" => {
                    return Err(no_connectors(
                        at,
                        "an empty `:inputs` says nothing: a component gets its connectors from what the body reads and gives",
                    ));
                }
                "after" | "resource" => {
                    return Err(no_connectors(
                        at,
                        format!("a component has no `:{k}`: it gets its connectors from what the body reads and gives"),
                    ));
                }
                "initial" => {
                    if v.kw() != Some(EMPTY) {
                        let m = "`:initial :empty` removes what TouchDesigner itself puts into a new component; there is no other value";
                        return Err(v.error("E103", m).fix("leave `:initial` out to keep it", None));
                    }
                    more.push((INITIAL.into(), self.expr(v, Kind::Str(EMPTY.into()), Ty::Str)));
                }
                k => self.setting(class, (k, at, v), &mut fields, &mut more)?,
            }
        }
        let mut params = self.settings(class, own, fields)?;
        params.extend(more);
        Ok((inputs, params))
    }

    /// An option that a definition and `with` read alike. Parameters go to `fields`, everything that has a value at once to `more`.
    fn setting<'s>(
        &mut self,
        class: &str,
        (k, at, v): (&'s str, &'s Syn, &'s Syn),
        fields: &mut Options<'s>,
        more: &mut Vec<(String, Expr)>,
    ) -> Res<()> {
        match k {
            "flags" => more.extend(self.flags(class, v)?),
            "under" => more.push(self.under(class, v)?),
            "named" => more.push(self.named(v)?),
            "pars" => {
                let Node::Record(r) = &v.node else { return Err(v.error("E103", "`:pars` is a record of parameter values")) };
                fields.extend(r.iter().map(|(k, _, x)| (k.as_str(), x, x)));
            }
            _ => fields.push((k, at, v)),
        }
        Ok(())
    }

    /// Parameters of a component from outside: those of its class and its own controls. A control is written like in its definition, `:max-size`, or
    /// with the name that TouchDesigner shows, `:Maxsize`. One with parts takes a vector, a sequence takes one record for each block.
    pub(crate) fn settings(&mut self, class: &str, own: &Own, all: Options) -> Res<Vec<(String, Expr)>> {
        let Some(k) = self.target.catalog.classes.get(class) else { return Ok(vec![]) };
        let (mut out, mut rest): (Vec<(String, Expr)>, _) = (vec![], vec![]);
        for (name, at, v) in all {
            let host = crate::controls::host_name(name).unwrap_or_default();
            let mut found = vec![];
            for n in [name, &host] {
                if found.is_empty() {
                    self.control_values(own, n, v, &mut found)?;
                }
            }
            if found.is_empty() && !k.params.contains_key(name) && !own.is_empty() {
                let d = Diagnostic::error("E302", format!("the component has no control `{name}`, and {class} no such parameter"));
                return Err(at.locate(match nearest(&host, own.keys().map(String::as_str)) {
                    Some(n) => d.fix(format!("did you mean `:{n}`?"), Some(format!(":{n}"))),
                    None => d,
                }));
            }
            if found.is_empty() {
                rest.push((name, at, v));
            }
            for (n, p, v) in found {
                if out.iter().any(|x| x.0 == n) {
                    return Err(at.error("E202", format!("parameter `{n}` has two writers")));
                }
                let e = self.parameter(class, &n, &p, v)?;
                out.push((n, e));
            }
        }
        let mut params = self.fields(class, k, rest)?;
        params.extend(out);
        Ok(params)
    }

    /// The parameters of a control with their values, or nothing if `name` is none.
    fn control_values<'s>(&self, own: &Own, name: &str, v: &'s Syn, out: &mut Vec<(String, Param, &'s Syn)>) -> Res<()> {
        match own_param(own, name) {
            Some(p) if p.ty == Params::SEQUENCE => return self.block_values(own, name, v, out),
            Some(p) => {
                out.push((name.into(), p.clone(), v));
                return Ok(());
            }
            None => {}
        }
        let parts = parts(own, name);
        if parts.is_empty() {
            return Ok(());
        }
        let Some(values) = v.vector().filter(|v| v.len() == parts.len()) else {
            let letters: Vec<&str> = parts.iter().map(|p| &p.0[name.len()..]).collect();
            let all = letters.join(" ");
            let m = format!("`{name}` has the parts {all}; write `[{all}]`, or one of them, such as `:{name}{}`", letters[0]);
            return Err(v.error("E210", m));
        };
        out.extend(parts.into_iter().zip(values).map(|((n, p), v)| (n, p, v)));
        Ok(())
    }

    /// The same for a sequence, which takes one record for each block.
    fn block_values<'s>(&self, own: &Own, name: &str, v: &'s Syn, out: &mut Vec<(String, Param, &'s Syn)>) -> Res<()> {
        let record = |b: &'s Syn| if let Node::Record(fields) = &b.node { Some(fields) } else { None };
        let blocks: Option<Vec<_>> = v.vector().and_then(|all| all.iter().map(record).collect());
        let blocks = blocks
            .ok_or_else(|| v.error("E210", format!("`{name}` is a sequence; write one record for each block: `[{{:value 1.0}}]`")))?;
        for (i, fields) in blocks.into_iter().enumerate() {
            for (k, _, x) in fields {
                let field = crate::controls::host_name(k).unwrap_or_default().to_lowercase();
                let before = out.len();
                self.control_values(own, &in_block(name, i, &field), x, out)?;
                if out.len() == before {
                    return Err(x.error("E302", format!("a block of `{name}` has no control `{k}`")));
                }
            }
        }
        Ok(())
    }

    /// `(with COMPONENT :control value ...)`: gives parameters of a component other values or drivers, for this one instance.
    pub(crate) fn with(&mut self, form: &Syn, item: &Syn, kw: Options) -> Res<Expr> {
        let e = self.infer_raw(item, None)?;
        let Ty::Comp { class, own, .. } = e.ty.clone() else {
            let d = Diagnostic::error("E210", "`with` configures a component of the program").types("a component", &e.ty);
            let d = match &e.ty {
                Ty::Op(k) => d.fix(format!("write the parameters into the constructor, `(td/{k} ... :name value)`"), None),
                _ => d.fix("a function that makes a component says so by its result type `component`", None),
            };
            return Err(item.locate(d));
        };
        if matches!(e.kind, Kind::Local(_) | Kind::Global(_) | Kind::Get(..) | Kind::Builtin("at" | "ref", ..)) {
            let m = "this component exists already, and `with` would change it for everybody who uses it";
            let fix = "configure it where it is made: `[name (with (component ...) :control value)]`";
            return Err(item.error("E211", m).fix(fix, None));
        }
        let (mut fields, mut more) = (vec![], vec![]);
        for (k, at, v) in kw {
            if matches!(k, "id" | "class" | "as" | "inputs" | "initial") {
                return Err(at.error("E211", format!("`:{k}` belongs to the definition of the component, not to one use of it")));
            }
            self.setting(&class, (k, at, v), &mut fields, &mut more)?;
        }
        let mut params = self.settings(&class, &own, fields)?;
        params.extend(more);
        let t = e.ty.clone();
        Ok(self.expr(form, Kind::Builtin("with", vec![e], params), t))
    }

    fn component_inputs(&mut self, v: &Syn) -> Res<Expr> {
        let e = self.inputs(v)?;
        if let Kind::List(all) = &e.kind
            && let Some(i) = all.iter().position(|x| x.ty == Ty::Empty)
        {
            let m = "a connector of a component always gets something, so `(none)` has no place here";
            return Err(v.vector().and_then(|v| v.get(i)).unwrap_or(v).error("E211", m));
        }
        Ok(e)
    }

    /// The class that `:class` names, if a program can fill components of it.
    fn component_class(&mut self, v: &Syn) -> Res<String> {
        let Some(n) = v.sym() else { return Err(v.error("E103", "`:class` takes the name of a component class, without quotes")) };
        let class = n.text.strip_prefix("td/").unwrap_or(&n.text);
        let cat = &self.target.catalog;
        let comps = || cat.classes.iter().filter(|c| c.1.family == "COMP").map(|c| c.0.as_str());
        let near = |d: Box<Diagnostic>| match nearest(class, comps()) {
            Some(n) => d.fix(format!("did you mean `{n}`?"), Some(n.clone())),
            None => d,
        };
        match cat.classes.get(class) {
            None => {
                let d = Diagnostic::error("E301", format!("component class `{class}` is not in the catalog for {}", cat.target()));
                return Err(v.locate(near(d)));
            }
            Some(k) if k.family != "COMP" => {
                let d = Diagnostic::error("E210", format!("{class} is no component and holds no operators")).types("COMP", &k.family);
                return Err(v.locate(near(d)));
            }
            Some(_) => {}
        }
        match self.target.contents(class) {
            Some(k) if self.target.tox(class).is_some() => {
                let d = Diagnostic::error("E210", format!("a program cannot fill {class}: {}", k.source));
                Err(v.locate(d).fix(format!("make it an operator, `(td/{class} ...)`; its parameters and wires are yours"), None))
            }
            Some(k) if k.contents == Contents::Own => {
                let d = Diagnostic::error("E210", format!("a program cannot fill {class}: TouchDesigner decides what is in it"));
                Err(v.locate(d).contract(&k.source).fix(format!("make it an operator, `(td/{class} ...)`"), None))
            }
            Some(_) => Ok(class.into()),
            None => {
                let m = format!("whether {class} keeps the operators that a program puts into it is not known");
                self.warnings.push(*v.locate(Diagnostic::warning("W312", m)));
                Ok(class.into())
            }
        }
    }
}

fn no_connectors(at: &Syn, m: impl Into<String>) -> Box<Diagnostic> {
    at.error("E211", m).fix("name the operators in the body; an object that another one carries is a parameter, not a wire", None)
}

/// The parameters of a control that has several, such as a color, in the order in which it has them.
fn parts(own: &Own, name: &str) -> Vec<(String, Param)> {
    let part = |c: char| {
        let n = format!("{name}{c}");
        own_param(own, &n).filter(|p| p.group.is_some()).map(|p| (n, p.clone()))
    };
    let count = "rgbaxyzwuvh".chars().filter_map(part).count();
    let all = |o: &str| o.chars().map(part).collect::<Option<Vec<_>>>().filter(|v| v.len() == count);
    ["rgba", "rgb", "xyzw", "xyz", "xy", "uvw", "uv", "wh"].into_iter().find_map(all).unwrap_or_default()
}
