//! Components: operators that hold other operators. What a value that comes from a component means, `(component ...)`, and its operator.
use crate::check::Checker;
use crate::elab::{Elab, Label, Scope, V};
use std::rc::Rc;
use tdc_ir::graph::{CONTROLS, EMPTY, INITIAL, INSIDE, UNDER};
use tdc_ir::ir::*;
use tdc_schema::controls::{find as own_param, in_block};
use tdc_schema::resolve::{Contents, Fit};
use tdc_schema::schema::{Param, Params, nearest};
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::syntax::{ComponentForm, Node, Origin, Syn};
use tdc_types::scalar::Lit;
use tdc_types::types::*;

/// A component of the program. Its operator is made at once if the program says something about it, else when something refers to it.
#[derive(Debug)]
pub(crate) struct Home {
    pub(crate) path: String,
    pub(crate) class: Option<String>,
    pub(crate) origin: Rc<Origin>,
}

/// How well an operator fits a place, as a number.
fn rank(f: Fit) -> u8 {
    match f {
        Fit::Yes => 2,
        Fit::Open => 1,
        Fit::No => 0,
    }
}

/// Wires and parameters.
type Settings = (Option<Expr>, Vec<(String, Expr)>);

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
    pub(crate) fn component(&mut self, s: &Syn, hint: Option<&Ty>) -> Res<Expr> {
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
                "inputs" | "after" | "resource" => {
                    let m = match *k {
                        "inputs" => {
                            "an empty `:inputs` says nothing: a component gets its connectors from what the body reads and gives".into()
                        }
                        _ => format!("a component has no `:{k}`: it gets its connectors from what the body reads and gives"),
                    };
                    let help = "name the operators in the body; an object that another one carries is a parameter, not a wire";
                    return Err(at.error("E211", m).fix(help, None));
                }
                "flags" => more.extend(self.flags(class, v)?),
                "under" => more.push(self.under(class, v)?),
                "named" => more.push(self.named(v)?),
                "initial" => {
                    if v.kw() != Some(EMPTY) {
                        let m = "`:initial :empty` removes what TouchDesigner itself puts into a new component; there is no other value";
                        return Err(v.error("E103", m).fix("leave `:initial` out to keep it", None));
                    }
                    more.push((INITIAL.into(), self.expr(v, Kind::Str(EMPTY.into()), Ty::Str)));
                }
                "pars" => {
                    let Node::Record(r) = &v.node else { return Err(v.error("E103", "`:pars` is a record of parameter values")) };
                    fields.extend(r.iter().map(|(k, _, x)| (k.as_str(), x, x)));
                }
                _ => fields.push((*k, *at, *v)),
            }
        }
        let mut params = self.settings(class, own, fields)?;
        params.extend(more);
        Ok((inputs, params))
    }

    /// Parameters of a component from outside: those of its class and its own controls. A control is written like in its definition, `:max-size`, or
    /// with the name that TouchDesigner shows, `:Maxsize`. One with parts takes a vector, a sequence takes one record for each block.
    pub(crate) fn settings(&mut self, class: &str, own: &Own, all: Vec<(&str, &Syn, &Syn)>) -> Res<Vec<(String, Expr)>> {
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
        if let Some(p) = own_param(own, name) {
            if p.ty != Params::SEQUENCE {
                out.push((name.into(), p.clone(), v));
                return Ok(());
            }
            let blocks = v.vector().filter(|b| b.iter().all(|x| matches!(x.node, Node::Record(_))));
            let blocks = blocks
                .ok_or_else(|| v.error("E210", format!("`{name}` is a sequence; write one record for each block: `[{{:value 1.0}}]`")))?;
            for (i, b) in blocks.iter().enumerate() {
                let Node::Record(fields) = &b.node else { unreachable!("checked") };
                for (k, _, x) in fields {
                    let field = crate::controls::host_name(k).unwrap_or_default().to_lowercase();
                    let before = out.len();
                    self.control_values(own, &in_block(name, i, &field), x, out)?;
                    if out.len() == before {
                        return Err(x.error("E302", format!("a block of `{name}` has no control `{k}`")));
                    }
                }
            }
            return Ok(());
        }
        let parts: Vec<(String, Param)> = "rgbaxyzwuvh"
            .chars()
            .filter_map(|c| {
                let n = format!("{name}{c}");
                own_param(own, &n).filter(|p| p.group.is_some()).map(|p| (n, p.clone()))
            })
            .collect();
        if parts.is_empty() {
            return Ok(());
        }
        // In the order in which the control has them.
        let kind = |all: &[&str]| all.len() == parts.len() && all.iter().all(|c| parts.iter().any(|p| p.0.ends_with(c)));
        let order = [
            &["r", "g", "b", "a"][..],
            &["r", "g", "b"],
            &["x", "y", "z", "w"],
            &["x", "y", "z"],
            &["x", "y"],
            &["u", "v", "w"],
            &["u", "v"],
            &["w", "h"],
        ];
        let order = order.into_iter().find(|o| kind(o)).unwrap_or_default();
        let Some(values) = v.vector().filter(|v| v.len() == order.len()) else {
            let m = format!(
                "`{name}` has the parts {}; write `[{}]`, or one of them, such as `:{name}{}`",
                order.join(" "),
                order.join(" "),
                order[0]
            );
            return Err(v.error("E210", m));
        };
        for (c, v) in order.iter().zip(values) {
            let n = format!("{name}{c}");
            let p = parts.iter().find(|p| p.0 == n).expect("it has all of them").1.clone();
            out.push((n, p, v));
        }
        Ok(())
    }

    /// `(with COMPONENT :control value ...)`: gives parameters of a component other values or drivers, for this one instance.
    pub(crate) fn with(&mut self, form: &Syn, item: &Syn, kw: Vec<(&str, &Syn, &Syn)>) -> Res<Expr> {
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
            match (k, &v.node) {
                ("under", _) => more.push(self.under(&class, v)?),
                ("named", _) => more.push(self.named(v)?),
                ("flags", _) => more.extend(self.flags(&class, v)?),
                ("pars", Node::Record(r)) => fields.extend(r.iter().map(|(k, _, x)| (k.as_str(), x, x))),
                ("pars", _) => return Err(v.error("E103", "`:pars` is a record of parameter values")),
                ("id" | "class" | "as" | "inputs" | "initial", _) => {
                    return Err(at.error("E211", format!("`:{k}` belongs to the definition of the component, not to one use of it")));
                }
                _ => fields.push((k, at, v)),
            }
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

impl Elab<'_> {
    pub(crate) fn component(&mut self, c: &Component, e: &Expr, env: &mut Vec<V>) -> Res<V> {
        let at = &e.origin;
        let base = match self.id(c.id.as_ref(), "the id of a component cannot be empty", env)? {
            Some(t) => below(&self.scope.prefix, &t),
            None => self.base(),
        };
        let home = Home { path: format!("{base}/{INSIDE}"), class: c.class.clone(), origin: at.clone() };
        if !base.contains('/') {
            // Directly in the patch it is the component of the whole project.
            if self.calls.is_empty() && !c.controls.is_empty() && !c.named {
                self.equip(&home, c, env)?;
                return self.eval(&c.body, env);
            }
            return self.fail("E103", "a component takes its name from `let`: write `[name (component ...)]`", at);
        }
        // Inside another component, but without a name of its own.
        if c.named && base.ends_with(INSIDE) {
            return self.fail("E103", "a component takes its name from `let` or from `:id`: write `[name (component ...)]`", at);
        }
        let special = c.named || !c.controls.is_empty();
        if self.places.insert(home.path.clone(), special).is_some_and(|before| before || special) {
            return self.fail("E202", format!("two components would have the path `{base}`; give each its own name or `:id`"), at);
        }
        self.equip(&home, c, env)?;
        let scope = Scope { prefix: home.path.clone(), binder: None };
        let v = self.within(scope, |s| s.eval(&c.body, env))?;
        Ok(V::Comp(Rc::new(home), Box::new(v.plain())))
    }

    /// Makes the operator of a component, which holds its parameters and controls, and puts the names for the body into the environment.
    /// A component without options gets its operator when something refers to it.
    fn equip(&mut self, home: &Home, c: &Component, env: &mut Vec<V>) -> Res<()> {
        if c.controls.is_empty() && !c.named {
            return Ok(());
        }
        let controls = c.controls.iter().map(|k| self.control(k, env)).collect::<Res<Vec<_>>>()?;
        if let Some((i, why)) = tdc_schema::controls::problem(&controls) {
            return Err(Diagnostic::error("E211", why).at(&c.controls[i].span));
        }
        // Its parameters may read its controls, so the operator exists before their values.
        let id = self.home(home)?;
        env.extend(c.controls.iter().zip(&controls).filter(|k| !k.0.binder.is_empty()).map(|(k, row)| control_value(k, row, id)));
        if c.bound {
            env.push(V::Ref(id));
        }
        let mut params = vec![];
        if !controls.is_empty() {
            let text = serde_json::Value::from(controls).to_string();
            params.push((CONTROLS.to_string(), PVal::Set(Atom::Lit(Lit::Str(text), None)), home.origin.clone()));
        }
        let class = self.home_class(home)?;
        let name = home.path.trim_end_matches(INSIDE).trim_end_matches('/');
        let (prefix, binder) = name.rsplit_once('/').unwrap_or((name, ""));
        let scope = Scope { prefix: prefix.into(), binder: Some(unescape(binder)) };
        let inputs = c.inputs.as_ref().map_or(Ok(vec![]), |x| self.connectors(x, env))?;
        params.extend(self.within(scope, |s| s.params(&class, &c.params, env))?);
        // What its parameters need stands before it, what is in it comes after it.
        let i = self.bindings.iter().position(|b| b.id == id).expect("just made");
        let mut made = self.bindings.remove(i);
        if let Rhs::Native(n) = &mut made.rhs {
            (n.params, n.inputs) = (params, inputs);
        }
        self.bindings.push(made);
        Ok(())
    }

    /// What the host needs to know about a control.
    fn control(&mut self, k: &Control, env: &mut Vec<V>) -> Res<serde_json::Value> {
        let (mut lits, mut choices) = (vec![], vec![]);
        for (i, x) in k.args.iter().enumerate() {
            match self.arg(i, x, env)? {
                V::List(v) => choices = v.iter().map(|c| self.text(c, x)).collect::<Res<_>>()?,
                v => lits.push(self.lit(&v, x)?),
            }
        }
        let rows = k.rows.iter().map(|r| self.control(r, env)).collect::<Res<_>>()?;
        crate::controls::describe(k, &lits, &choices, rows).map_err(|m| Diagnostic::error("E211", m).at(&k.span))
    }

    /// Gives the operator of a component other parameters. What they need is made before it.
    pub(crate) fn configure(&mut self, item: &Expr, params: &[(String, Expr)], env: &mut Vec<V>) -> Res<V> {
        let made = self.raw_arg(0, item, env)?;
        let V::Comp(home, _) = &made else { return self.fail("E210", "this value does not come from a component", &item.origin) };
        let (id, class) = (self.home(home)?, self.home_class(home)?);
        let from = self.bindings.len();
        let values = self.params(&class, params, env)?;
        let needs = self.bindings.split_off(from);
        let at = self.bindings.iter().position(|b| b.id == id).expect("just made");
        if let Rhs::Native(n) = &mut self.bindings[at].rhs {
            n.params.retain(|p| values.iter().all(|v| v.0 != p.0));
            n.params.extend(values);
        }
        self.bindings.splice(at..at, needs);
        Ok(made)
    }

    /// The list of controls of an operator, if the program gives it some.
    pub(crate) fn controls_of(&self, id: VId) -> Option<PVal> {
        let Rhs::Native(n) = &self.bindings.iter().find(|b| b.id == id)?.rhs else { return None };
        n.params.iter().find(|p| p.0 == CONTROLS).map(|p| p.1.clone())
    }

    fn connectors(&mut self, x: &Expr, env: &mut Vec<V>) -> Res<Vec<Option<PortRef>>> {
        let all = self.wires(x, env)?;
        if (1..all.len()).any(|i| all[..i].contains(&all[i])) {
            let m = "`:inputs` of a component names an operator twice; one connector serves every reader in it";
            return self.fail("E202", m, &x.origin);
        }
        Ok(all)
    }

    /// Refuses a reference that means the operator in a component although the component fits as well. The checker asks wherever the type shows
    /// the component. The result of a function, or of an `if` with an operator in the other branch, has a type that hides it.
    pub(crate) fn told_apart(&self, class: &str, param: &str, v: &V, x: &Expr) -> Res<()> {
        let (home, i) = match v {
            V::List(all) => return all.iter().try_for_each(|v| self.told_apart(class, param, v, x)),
            V::Comp(home, inner) => match inner.peel() {
                V::Ref(i) => (home, i),
                _ => return Ok(()),
            },
            _ => return Ok(()),
        };
        let Some(Ty::Op(inner) | Ty::Fam(inner)) = self.bindings.iter().find(|b| b.id == *i).map(|b| &b.ty) else { return Ok(()) };
        let fit = |c: &str| match param {
            UNDER => rank(self.target.stands_under(class, Some(c))),
            _ => rank(self.target.fit(class, param, c)),
        };
        let component = self.home_class(home)?;
        if fit(&component) == 0 || fit(&component) < fit(inner) {
            return Ok(());
        }
        let m = format!(
            "`{param}` may mean the component, a {component}, or the {inner} that it gives; both fit here, and the type of this value hides the component"
        );
        let fix = "for the operator, let the component give a record, such as `{:out x}`, and refer to `(get box :out)`; for the component, refer to it where it is made, or make it with `define-syntax` instead of a function";
        self.fail("E210", m, &x.origin).map_err(|d: Box<Diagnostic>| d.fix(fix, None))
    }

    fn home_class(&self, home: &Home) -> Res<String> {
        let rule = || self.target.adapters.lowering.get("component").map(|r| r.class.clone());
        home.class.clone().or_else(rule).map_or_else(|| self.fail("E460", "no rule for `component`", &home.origin), Ok)
    }

    /// The operator of a component.
    pub(crate) fn home(&mut self, home: &Home) -> Res<VId> {
        if let Some(id) = self.homes.get(&home.path) {
            return Ok(*id);
        }
        let class = self.home_class(home)?;
        let n = Native { class: class.clone(), inputs: vec![], params: vec![], after: vec![], resource: None, content: None };
        let id = self.emit(Rhs::Native(n), Ty::Op(class), vec![], Label::Exact(home.path.clone()), &home.origin)?;
        self.homes.insert(home.path.clone(), id);
        Ok(id)
    }
}

/// What the name of a control stands for in the body: a read of the parameter, a record with one read per part, or a list with one per block.
fn control_value(k: &Control, row: &serde_json::Value, component: VId) -> V {
    let read = |p: String| V::Driver(PVal::TdExpr { reads: vec![("c".into(), component)], body: PyAst::Param("c".into(), p) });
    let blocks = row["default"].as_u64().unwrap_or(0) as usize;
    crate::controls::stands_for(k, blocks, &read, &|r| V::Rec(r.into_iter().collect()), &V::List)
}
