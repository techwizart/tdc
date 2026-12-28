"""Writes schemas/adapters/stage-a.json: gen_adapters.py FILE. Every rule states its evidence. `MEASURED` was observed in TouchDesigner."""
import json, sys
SPEC = "Typed_Lisp_TD_Spec_0.2 section 1.1 profile rule"
HYP = "model hypothesis from the offline help; live conformance pending"
MEASURED = "order from the offline help; rounding measured on build 2025.33230 with scripts/optimizer-conformance.py"
MENU = "menu names from the offline help; " + HYP
# How many wires an operator takes and gives is no assumption: that stands in the catalog, as TouchDesigner told it.
def c(cap, ev, fam, effects=(), **kw):
    return dict(capability=cap, evidence=ev, input_family=fam, effects=list(effects), **kw)
S, M = "structural_rules", "modeled_semantics"
k = {
 "constantCHOP": c(M, SPEC, "CHOP", model=dict(kind="constant", value="const0value")),
 "mathCHOP": c(M, MEASURED, "CHOP", model=dict(kind="combine",
    pre=dict(param="preop", values=dict(off="same", negate="negate", pos="absolute")),
    fold=dict(param="chopop", values=dict(add="+", sub="-", mul="*", div="/", min="min", max="max")),
    gain="gain", offset="postoff", fold_rounds=True), state_safe_params=["gain", "postoff"]),
 "nullCHOP": c(M, SPEC, "CHOP", model=dict(kind="identity")),
 "limitCHOP": c(M, HYP, "CHOP", model=dict(kind="clamp", when=dict(type="clamp"), low="min", high="max")),
 "lagCHOP": c(M, HYP, "CHOP", model=dict(kind="lag", attack="lag1", release="lag2"), stateful=True, units={"lag1": "seconds", "lag2": "seconds"}, state_safe_params=["lag1", "lag2"]),
 "inCHOP": c(S, HYP, "CHOP"),
 "infoCHOP": c(S, HYP, "CHOP"),
 "crossTOP": c(M, HYP, "TOP", model=dict(kind="blend", amount="cross")),
 "levelTOP": c(M, HYP, "TOP", model=dict(kind="combine", gain="brightness1")),
 "compositeTOP": c(M, HYP, "TOP", model=dict(kind="combine", fold=dict(param="operand", values=dict(add="+"), required=True))),
 "constantTOP": c(S, HYP, "TOP"),
 "nullTOP": c(M, HYP, "TOP", model=dict(kind="identity")),
 "inTOP": c(S, HYP, "TOP"),
 "feedbackTOP": c(M, HYP, "TOP", model=dict(kind="delay", source="top"), stateful=True, delayed_params=["top"]),
 "transformTOP": c(S, HYP, "TOP"),
 "glslTOP": c(S, HYP, "TOP", effects=["GpuCode"]),
 "glslmultiTOP": c(S, HYP, "TOP", effects=["GpuCode"]),
 "renderTOP": c(S, HYP, None),
 "boxSOP": c(M, HYP, "SOP", model=dict(kind="record")),
 "textDAT": c(S, HYP, "DAT"),
 "scriptCHOP": c(S, HYP, "CHOP", effects=["HostCode"]),
 "scriptTOP": c(S, HYP, "TOP", effects=["HostCode"]),
 "scriptSOP": c(S, HYP, "SOP", effects=["HostCode"]),
 "scriptDAT": c(S, HYP, "DAT", effects=["HostCode"]),
 "glslMAT": c(S, HYP, None, effects=["GpuCode"]),
 "midiinCHOP": c(S, HYP, None, effects=["DeviceRead"]),
 "oscinCHOP": c(S, HYP, None, effects=["ReadInput"]),
 "oscoutCHOP": c(S, HYP, "CHOP", effects=["ExternalWrite"]),
 "midioutCHOP": c(S, HYP, "CHOP", effects=["ExternalWrite"]),
 "buttonCOMP": c(S, HYP, None),
 "sliderCOMP": c(S, HYP, None),
 "cameraCOMP": c(S, HYP, "COMP"),
 "windowCOMP": c(S, HYP, None),
}
# Generic operation -> operator. Without a rule an operation has no native lowering (E460).
def r(cls, ev=HYP, values=None, operands=None, notes=()):
    return dict({"class": cls}, evidence=ev, values=values or {}, operands=operands or {}, notes=list(notes))
def fold(name, *notes): return r("mathCHOP", MENU, dict(chopop=name), notes=notes)
lowering = {
 "constant": r("constantCHOP", SPEC, operands=dict(value="const0value")),
 "scale": r("mathCHOP", SPEC, operands=dict(factor="gain")),
 "offset": r("mathCHOP", operands=dict(amount="postoff")),
 "add": fold("add"), "subtract": fold("sub"), "multiply": fold("mul"), "minimum": fold("min"), "maximum": fold("max"),
 "divide": fold("div", "division by zero in mathCHOP is not confirmed"),
 "absolute": r("mathCHOP", MENU, dict(preop="pos")),
 "negate": r("mathCHOP", MENU, dict(preop="negate")),
 "clamp": r("limitCHOP", MENU, dict(type="clamp"), dict(low="min", high="max")),
 "lag": r("lagCHOP", operands=dict(attack="lag1", release="lag2"), notes=["lagCHOP units, method and first cook are not confirmed"]),
 "blend": r("crossTOP", operands=dict(amount="cross")),
 "frame-delay": r("feedbackTOP", operands=dict(source="top"), notes=["feedbackTOP start value and frame order are not confirmed"]),
 "text": r("textDAT"),
 "export": r("selectCHOP", "offline help, CHOP Export: with this method a channel is exported if its name resolves to path:parameter; live conformance pending",
    dict(exportmethod="autoname", renamefrom="*"), dict(source="chops", channel="channames", name="renameto")),
 # A component of the program, and the operators that lead a wire in and out, per family.
 "component": r("baseCOMP"),
 **{k + " " + f: r(o + f, operands=dict(order="connectorder")) for k, o in (("enter", "in"), ("leave", "out")) for f in ["CHOP", "TOP", "SOP", "POP", "DAT", "MAT"]},
}
inputs = {f: r("in" + f) for f in ["CHOP", "TOP", "SOP", "POP", "DAT", "MAT"]}
code = dict(evidence="naming conventions of the declared classes and parameters; review them for every new catalog",
  class_prefixes=["script", "glsl", "cplusplus"], class_substrings=["execute"], classes=["evaluateDAT", "expressionCHOP"],
  param_suffixes=["callbacks", "callback", "script", "expr"], param_shapes=[["ext", "object"]], params_of_code_classes=["file"])
doc = dict(format="tdl.adapters/3", lowering=lowering, inputs=inputs, code=code, name="stage-a", builds=["2025.33230", "2025.33550"],
  live_status="no rule has been checked in a running TouchDesigner",
  classes=k)
if len(sys.argv) != 2:
    sys.exit("usage: gen_adapters.py schemas/adapters/stage-a.json")
with open(sys.argv[1], "w", encoding="utf-8", newline="\n") as f:
    f.write(json.dumps(doc, indent=1, sort_keys=True) + "\n")
