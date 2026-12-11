#!/bin/sh
# Installs the latest Rexbox release in ~/.local/share/rex/rexbox, or updates it there:
#   curl -fsSL https://raw.githubusercontent.com/ugurcancaykara/rexbox/main/install.sh | sh
set -eu

repo=https://github.com/ugurcancaykara/rexbox
dir=$HOME/.local/share/rex/rexbox
tag=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$repo/releases/latest")
tag=${tag##*/}

if [ -d "$dir/.git" ]; then
  git -C "$dir" fetch --quiet --tags origin
  git -C "$dir" -c advice.detachedHead=false checkout --quiet "$tag"
else
  git -c advice.detachedHead=false clone --quiet --branch "$tag" "$repo" "$dir"
fi
"$dir/build.sh"

cat <<END

Rexbox $tag is in $dir. If your Rex config doesn't load it yet, add this line to
~/.config/rex/init.lua and run rex config reload:

  dofile(os.getenv("HOME") .. "/.local/share/rex/rexbox/rex/rexbox.lua").setup()
END
