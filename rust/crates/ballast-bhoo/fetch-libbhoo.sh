#!/usr/bin/env bash
# Gets Libbhoo into libbhoo/, at the commit this app was made for. It deletes
# nothing, and stops if something in there was changed.
#
# Not a git dependency: cargo would fetch all of SpectreOS's submodules with
# it, and one of those is the Linux kernel.
#
# To work on both at once, make libbhoo a link to a clone of SpectreOS.
set -euo pipefail
cd "$(dirname "$0")"

repository=https://github.com/reloadlife/spectreos
commit=e0eef18cddb62b57a67ab9194a2f9d01a9c59a0f

if [ -L libbhoo ]; then
  echo "libbhoo is a link to $(readlink libbhoo), and stays as it is."
  exit
fi
git init --quiet libbhoo
cd libbhoo
if [ "$(git rev-parse --quiet --verify HEAD)" != "$commit" ]; then
  git sparse-checkout set codes/libs/libbhoo
  git fetch --quiet --depth 1 --filter=blob:none "$repository" "$commit"
  git -c core.autocrlf=false -c advice.detachedHead=false checkout --quiet "$commit"
fi
echo "Libbhoo is at $commit."
