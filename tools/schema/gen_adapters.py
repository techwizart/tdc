"""Writes schemas/adapters/stage-a.json: gen_adapters.py FILE. Every rule states its evidence. `MEASURED` was observed in TouchDesigner."""
import json, sys
SPEC = "Typed_Lisp_TD_Spec_0.2 section 1.1 profile rule"
HYP = "model hypothesis from the offline help; live conformance pending"
MEASURED = "order from the offline help; rounding measured on build 2025.33230 with scripts/optimizer-conformance.py"
MENU = "menu names from the offline help; " + HYP
def c(cap, ev, lo, hi, fam, out=1, effects=(), **kw):
    return dict(capability=cap, evidence=ev, min_inputs=lo, max_inputs=hi, input_family=fam, outputs=out, effects=list(effects), **kw)
S, M = "structural_rules", "modeled_semantics"
k = {
 "constantCHOP": c(M, SPEC, 0, 0, None, model=dict(kind="constant", value="const0value")),
 "mathCHOP": c(M, MEASURED, 1, None, "CHOP", model=dict(kind="combine",
    pre=dict(param="preop", values=dict(off="same", negate="negate", pos="absolute")),
    fold=dict(param="chopop", values=dict(add="+", sub="-", mul="*", div="/", min="min", max="max")),
    gain="gain", offset="postoff", fold_rounds=True), state_safe_params=["gain", "postoff"]),
 "nullCHOP": c(M, SPEC, 1, 1, "CHOP", model=dict(kind="identity")),
 "limitCHOP": c(M, HYP, 1, 1, "CHOP", model=dict(kind="clamp", when=dict(type="clamp"), low="min", high="max")),
 "lagCHOP": c(M, HYP, 1, 1, "CHOP", model=dict(kind="lag", attack="lag1", release="lag2"), stateful=True, units={"lag1": "seconds", "lag2": "seconds"}, state_safe_params=["lag1", "lag2"]),
 "inCHOP": c(S, HYP, 0, 1, "CHOP"),
 "infoCHOP": c(S, HYP, 0, 1, "CHOP"),
 "crossTOP": c(M, HYP, 2, 2, "TOP", model=dict(kind="blend", amount="cross")),
 "levelTOP": c(M, HYP, 1, 1, "TOP", model=dict(kind="combine", gain="brightness1")),
 "compositeTOP": c(M, HYP, 1, None, "TOP", model=dict(kind="combine", fold=dict(param="operand", values=dict(add="+"), required=True))),
 "constantTOP": c(S, HYP, 0, 1, "TOP"),
 "nullTOP": c(M, HYP, 1, 1, "TOP", model=dict(kind="identity")),
 "inTOP": c(S, HYP, 0, 1, "TOP"),
 "feedbackTOP": c(M, HYP, 0, 1, "TOP", model=dict(kind="delay", source="top"), stateful=True, delayed_params=["top"]),
 "transformTOP": c(S, HYP, 1, 1, "TOP"),
 "glslTOP": c(S, HYP, 0, None, "TOP", effects=["GpuCode"]),
 "renderTOP": c(S, HYP, 0, 0, None),
 "boxSOP": c(M, HYP, 0, 1, "SOP", model=dict(kind="record")),
 "textDAT": c(S, HYP, 0, 1, "DAT"),
 "scriptCHOP": c(S, HYP, 0, None, "CHOP", effects=["HostCode"]),
 "scriptTOP": c(S, HYP, 0, None, "TOP", effects=["HostCode"]),
 "scriptSOP": c(S, HYP, 0, None, "SOP", effects=["HostCode"]),
 "scriptDAT": c(S, HYP, 0, None, "DAT", effects=["HostCode"]),
 "glslMAT": c(S, HYP, 0, 0, None, effects=["GpuCode"]),
 "midiinCHOP": c(S, HYP, 0, 0, None, effects=["DeviceRead"]),
 "oscinCHOP": c(S, HYP, 0, 0, None, effects=["ReadInput"]),
 "oscoutCHOP": c(S, HYP, 1, 1, "CHOP", effects=["ExternalWrite"]),
 "midioutCHOP": c(S, HYP, 1, 1, "CHOP", effects=["ExternalWrite"]),
 "buttonCOMP": c(S, HYP, 0, 1, None),
 "sliderCOMP": c(S, HYP, 0, 1, None),
 "cameraCOMP": c(S, HYP, 0, 1, "COMP"),
 "windowCOMP": c(S, HYP, 0, 0, None),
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
 # A component of the program, and the operators that lead a wire in and out, per family.
 "component": r("baseCOMP"),
 **{k + " " + f: r(o + f, operands=dict(order="connectorder")) for k, o in (("enter", "in"), ("leave", "out")) for f in ["CHOP", "TOP", "SOP", "POP", "DAT", "MAT"]},
}
inputs = {f: r("in" + f) for f in ["CHOP", "TOP", "SOP", "POP", "DAT", "MAT"]}
def fk(lang, classes, param=None, values=None, required=(), callbacks=None, ev=HYP):
    return dict(language=lang, evidence=ev, classes=classes, code_param=param, values=values or {},
                required_options=list(required), callbacks=callbacks or {})
PIXEL = ["alpha", "color-space", "resolution"]
foreign = {
 "python-callback": fk("python", ["scriptCHOP", "scriptTOP", "scriptSOP", "scriptDAT"], "callbacks",
    callbacks=dict(onCook="scriptOp", onSetupParameters="scriptOp", onGetCookLevel="scriptOp", onPulse="par"),
    ev="offline help, Script*_Class pages; " + HYP),
 "python-events": fk("python", ["chopexecuteDAT", "datexecuteDAT", "parameterexecuteDAT", "opexecuteDAT", "panelexecuteDAT", "executeDAT"]),
 "glsl-pixel": fk("glsl", ["glslTOP"], "pixeldat", dict(mode="vertexpixel"), PIXEL, ev=MENU),
 "glsl-compute": fk("glsl", ["glslTOP"], "computedat", dict(mode="compute"), ["dispatch"], ev=MENU),
 "glsl-material": fk("glsl", ["glslMAT"], "pdat"),
}
code = dict(evidence="naming conventions of the declared classes and parameters; review them for every new catalog",
  class_prefixes=["script", "glsl", "cplusplus"], class_substrings=["execute"], classes=["evaluateDAT", "expressionCHOP"],
  param_suffixes=["callbacks", "callback", "script", "expr"], param_shapes=[["ext", "object"]], params_of_code_classes=["file"])
doc = dict(format="tdl.adapters/2", lowering=lowering, inputs=inputs, foreign=foreign, code=code, name="stage-a", builds=["2025.33230", "2025.33550"],
  live_status="no rule has been checked in a running TouchDesigner",
  slice_fields={"constantCHOP": ["const0value"], "mathCHOP": ["gain"], "nullCHOP": []},
  uniform_bindings={"glslTOP": dict(name_param="vec{n}name", value_params=["vec{n}valuex","vec{n}valuey","vec{n}valuez","vec{n}valuew"], max=32,
    evidence="names and values of the vec sequence from the catalog; adding blocks observed in build 2025.33230")},
  classes=k)
if len(sys.argv) != 2:
    sys.exit("usage: gen_adapters.py schemas/adapters/stage-a.json")
with open(sys.argv[1], "w", encoding="utf-8", newline="\n") as f:
    f.write(json.dumps(doc, indent=1, sort_keys=True) + "\n")
