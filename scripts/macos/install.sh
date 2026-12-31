#!/bin/sh
# Installs tdl for this user, without a password: sh install.sh
# Running it again updates. The folder that was there before stays as ~/.local/share/tdl.old.
set -eu
from=$(cd "$(dirname "$0")" && pwd)
home=$HOME/.local/share/tdl; bin=$HOME/.local/bin
[ "$(uname -s)" = Darwin ] || { echo "This package is for macOS."; exit 1; }
# A terminal under Rosetta calls an Apple processor x86_64.
if [ "$(uname -m)" = arm64 ] || [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = 1 ]; then arch=arm64; else arch=x86_64; fi

mkdir -p "$home.new" "$bin"
rm -rf "$home.new"; cp -R "$from" "$home.new"
mv "$home.new/tdl-$arch" "$home.new/tdl"; rm -f "$home.new"/tdl-arm64 "$home.new"/tdl-x86_64
chmod 755 "$home.new/tdl"
# macOS marks what a browser loaded and refuses to start it, because Apple does not know who made it. Running this script is the permission.
xattr -dr com.apple.quarantine "$home.new" 2>/dev/null || true
"$home.new/tdl" --version > /dev/null || { rm -rf "$home.new"; echo "tdl does not start on this Mac. Nothing was changed."; exit 1; }
if [ -d "$home" ]; then
  # Catalogs of other TouchDesigner builds that were made here.
  for f in "$home"/schemas/td-*; do
    [ ! -e "$f" ] || [ -e "$home.new/schemas/$(basename "$f")" ] || cp "$f" "$home.new/schemas/"
  done
  rm -rf "$home.old"; mv "$home" "$home.old"
fi
mv "$home.new" "$home"; ln -sf "$home/tdl" "$bin/tdl"

# The skill for coding agents, for all projects. A link belongs to whoever made it.
for agent in "$HOME/.agents" "$HOME/.claude"; do
  skill=$agent/skills/tdl
  if [ "$agent" = "$HOME/.claude" ] && [ ! -d "$agent" ] || [ -L "$skill" ] || [ -L "$skill/SKILL.md" ]; then continue; fi
  mkdir -p "$skill"; cp "$home/agents/skills/tdl/SKILL.md" "$skill/SKILL.md"; echo "skill: $skill"
done

case "${SHELL:-}" in */bash) profile=$HOME/.bash_profile ;; *) profile=$HOME/.zprofile ;; esac
case ":$PATH:" in
  *":$bin:"*) ;;
  *) grep -qsF '.local/bin' "$profile" || printf '\n# tdl\nexport PATH="$HOME/.local/bin:$PATH"\n' >> "$profile"
     echo "Open a new Terminal window, so that it finds tdl." ;;
esac
echo "$("$home/tdl" --version) is installed. Next: $home/INSTALL.txt"
