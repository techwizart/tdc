#!/usr/bin/env bash
# new-project.sh DIR [URL]: a new TouchDesigner project in DIR with its own id, a first program and the tdl skill for agents that work there.
# URL is the address the bridge printed. The catalog comes from local/ (tools/schema/from_install.py), newest build first; without one the
# project uses the default catalog. The component /project1/NAME is created by the first send.
set -euo pipefail
tdc=$(cd "$(dirname "$0")/.." && pwd); dir=${1:?name a directory}; url=${2:-http://192.168.1.100:9876/mcp}
name=$(basename "$dir" | tr -c 'A-Za-z0-9_\n' '_'); [[ $name =~ ^[A-Za-z_] ]] || name="p_$name"
mkdir -p "$dir/.agents/skills"
ln -sfn "$tdc/skills/tdl" "$dir/.agents/skills/tdl"
[ ! -e "$dir/tdl.toml" ] || { echo "$dir has a tdl.toml already; only the skill was linked"; exit 0; }
mkdir -p "$dir/src"; lines=""
newest=$(ls "$tdc"/local/catalog-*.json 2>/dev/null | sort -V | tail -1 || true)
if [ -n "$newest" ]; then
  n=$(basename "$newest" .json); n=${n#catalog-}
  mkdir -p "$dir/catalog"; cp "$newest" "$tdc/local/adapters-$n.json" "$dir/catalog/"
  lines=$(printf 'catalog = "catalog/catalog-%s.json"\nadapters = "catalog/adapters-%s.json"' "$n" "$n")
fi
cat > "$dir/tdl.toml" <<T
[project]
id = "$(python3 -c 'import uuid; print(uuid.uuid4())')"
main = "src/main.tdl"

[target.stage]
root = "/project1/$name"
$lines
# Allows \`tdl apply\` to change this component.
mutations = true

[target.stage.host]
profile = "touchdesigner"
url = "$url"
timeout_ms = 60000

[optimization]
level = "O1"
T
printf '.tdl/\nchange.json\n' > "$dir/.gitignore"
printf '(module %s)\n\n(defpatch main []\n  (let [; Picture. Replace this with your own.\n        noise (td/noiseTOP :id "noise")\n        out (td/nullTOP :id "out1" :inputs [noise])]\n    (outputs :image out)))\n' "$name" > "$dir/src/main.tdl"
echo "$dir: component /project1/$name, bridge $url"
