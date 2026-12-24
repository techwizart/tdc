#!/usr/bin/env bash
# graph-shape.sh: operators and wires in every network of the project in this directory, busiest first. Needs jq.
# A person can follow a network with about as many wires as operators and with few inputs per box.
set -euo pipefail
tdl build --emit native | jq -r '
  [.nodes[] | {at: (.name | split("/")[:-1] | join("/")), name, wires: ([.inputs[] | select(.)] | length)}] | group_by(.at)
  | map({at: .[0].at, operators: length, wires: (map(.wires) | add), most: max_by(.wires)}) | sort_by(-.wires)[]
  | "\(if .at == "" then "(top)" else .at end): \(.operators) operators, \(.wires) wires, most inputs: \(.most.name) with \(.most.wires)"'
