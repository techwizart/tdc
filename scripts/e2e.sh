#!/usr/bin/env bash
# From source to a confirmed change on the simulated host: create, manual edit, conflict, decision,
# apply, read-back, empty replan, then a lost reply and its recovery. Modeled, not TouchDesigner.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --quiet --locked --bin tdl
tdl="$(realpath "${CARGO_TARGET_DIR:-target}")/debug/tdl"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cp -r examples/offline/project/. "$work"
cd "$work"

# Runs a command, checks its exit code and prints one value of its JSON output.
run() { # expected-code comma-separated-path arguments...
  local want="$1" path="$2" code=0 out
  shift 2
  out="$("$tdl" "$@" 2>>log)" || code=$?
  if [ "$code" != "$want" ]; then
    echo "tdl $*: exit $code, expected $want" >&2
    echo "$out" >&2
    exit 1
  fi
  python3 -I -c 'import json,sys
v=json.load(sys.stdin)
for k in filter(None,sys.argv[1].split(",")): v=v[int(k)] if isinstance(v,list) else v[k]
print(v if isinstance(v,str) else json.dumps(v))' "$path" <<<"$out"
}
expect() { # label actual expected
  if [ "$2" != "$3" ]; then echo "$1: got $2, expected $3" >&2; exit 1; fi
  echo "ok  $1"
}
plan() { run 0 "$1" plan --out change.json "${@:2}"; }
# Reads change.json through the same helper.
show_file() { python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["plan"]["base_revision"])' change.json; }
apply() { run "$1" "$2" apply change.json --expect-revision "$(show_file)" "${@:3}"; }

run 0 ok mock init >/dev/null
run 0 ok lock >/dev/null
expect "check" "$(run 0 readiness,lowering check)" complete
expect "compiling is not readiness" "$(run 0 readiness,safe_to_apply check)" false
plan operations >/dev/null
expect "create three operators" "$(apply 0 receipt,outcome)" confirmed
plan operations >/dev/null
expect "empty replan" "$(plan operations)" "[]"

run 0 ok mock edit scale1 gain 2.5 >/dev/null
sed -i 's/:gain 2\.0/:gain 3.0/' src/main.tdl
expect "conflict is reported" "$(run 3 conflicts,0,address plan)" "main/scale1#par.gain"
expect "the host keeps the manual value" "$(run 0 state,snapshot,objects,1,params,gain,value mock show)" 2.5
run 0 ok sync resolve 'main/scale1#par.gain' source >/dev/null
expect "one operation after the decision" "$(plan operations,0,after)" 3.0
expect "apply" "$(apply 0 receipt,outcome)" confirmed
expect "read-back" "$(run 0 objects,1,params,gain,value snapshot)" 3.0
expect "empty replan after the conflict" "$(plan operations)" "[]"

run 0 ok mock edit scale1 gain 2.75 >/dev/null
expect "a manual edit alone becomes an override" "$(run 0 'overrides,fields,main/scale1,par.gain,value,value' sync pull)" 2.75
expect "it survives the next build" "$(plan operations)" "[]"
run 0 ok sync write-back main/scale1 gain >/dev/null
expect "write-back changes the literal" "$(grep -c ':gain 2.75' src/main.tdl)" 1
expect "nothing left to write" "$(plan operations)" "[]"

sed -i 's/:gain 2\.75/:gain 4.0/' src/main.tdl
plan operations >/dev/null
run 0 ok mock fault '{"fault":"lose_reply"}' >/dev/null
expect "lost reply is unknown" "$(apply 5 diagnostics,0,code --request-id demo)" E720
expect "no blind retry" "$(apply 5 diagnostics,0,code)" E720
expect "recovery confirms from evidence" "$(run 0 requests,0,phase recover)" confirmed
expect "replay sends nothing" "$(apply 0 receipt,replayed --request-id demo)" true
expect "exactly one write per change" "$(run 0 state,writes mock show)" 5
# The optimizer: a reviewed migration, an edit of a shared operator, the decision, and the way back.
rm -rf .tdl overrides tdl.lock
cat > src/main.tdl <<'TDL'
(module stage)
(defpatch main []
  (let [k (td/constantCHOP :id "k" :const0value 0.25) x (channel k 0)
        a (* (abs x) 2.0) b (* (abs x) 2.0) p (max a 0.1) q (- 1.0 b)]
    (outputs :p p :q q)))
TDL
approve() { python3 -I -c 'import json,sys; [print("--approve",k) for k in json.load(sys.stdin)]' <<<"$1" | xargs; }
sync() { # level
  local need
  need="$(plan approvals_missing --opt-level "$1")"
  # shellcheck disable=SC2046
  plan operations --opt-level "$1" $(approve "$need") >/dev/null
  apply 0 ok --opt-level "$1" >/dev/null
}
run 0 ok mock init >/dev/null
sync O0
expect "nine operators at O0" "$(run 0 operators build --opt-level O0)" 9
case "$(plan approvals_missing --opt-level O1)" in *optimizer:O1*) echo "ok  the migration needs an approval" ;; *) exit 1 ;; esac
sync O1
expect "five operators at O1" "$(plan changes,kept --opt-level O1)" 5
expect "empty replan at O1" "$(plan operations --opt-level O1)" "[]"
run 0 ok mock edit a_mul gain 3 >/dev/null
expect "an edit of a shared operator is refused" "$(run 3 conflicts,0,code plan --opt-level O1)" E521
run 0 ok sync resolve 'main/a/mul#par.gain' live >/dev/null
sync O1
expect "the edit belongs to one value" "$(run 0 'overrides,fields,main/a/mul,par.gain,value,value' sync pull --opt-level O1)" 3
expect "the other value has its own operator" "$(plan changes,kept --opt-level O1)" 6
sync O0
expect "the edit survives the way back" "$(run 0 'overrides,fields,main/a/mul,par.gain,value,value' sync pull --opt-level O0)" 3
echo "end-to-end run finished (simulated host)"
