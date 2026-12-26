//! Components in the elaborated program: their paths, their operators and the values of their controls.
use super::{Elab, Label, Scope, V};
use crate::check::component::rank;
use std::rc::Rc;
use tdc_ir::graph::{CONTROLS, INSIDE, UNDER};
use tdc_ir::ir::*;
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::syntax::Origin;
use tdc_types::scalar::Lit;
use tdc_types::types::*;

/// A component of the program. Its operator is made at once if the program says something about it, else when something refers to it.
#[derive(Debug)]
pub(crate) struct Home {
    pub(crate) path: String,
    pub(crate) class: Option<String>,
    pub(crate) origin: Rc<Origin>,
}

impl Elab<'_> {
    pub(super) fn component(&mut self, c: &Component, e: &Expr, env: &mut Vec<V>) -> Res<V> {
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
