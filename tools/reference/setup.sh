#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -ne 1 ]; then
  echo "usage: setup.sh TOOLS_DIR" >&2
  exit 2
fi

tools="$1"
pin_file="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/tmux.pin"
version="$(sed -n 's/^version=//p' "$pin_file")"
pin="$(sed -n 's/^commit=//p' "$pin_file")"
if [ -z "$version" ] || [ -z "$pin" ]; then
  echo "setup.sh: $pin_file needs a version= line and a commit= line" >&2
  exit 2
fi
binary="$tools/tmux/bin/tmux"
record="$binary.commit"

if [ -f "$record" ] && [ "$(cat "$record")" = "$pin" ] &&
    [ "$(env -u TMUX -u TMUX_PANE "$binary" -V 2>/dev/null || true)" = "tmux $version" ]; then
  exit 0
fi

mkdir -p "$tools"
if [ ! -d "$tools/tmux-src/.git" ]; then
  git clone --quiet https://github.com/tmux/tmux "$tools/tmux-src"
fi
cd "$tools/tmux-src"
if ! git checkout --quiet --detach "$pin"; then
  git fetch --quiet origin "$pin"
  git checkout --quiet --detach "$pin"
fi
git diff --exit-code HEAD --
sh autogen.sh
ac_cv_prog_found_vlock=no ./configure --prefix="$tools/tmux"
make clean
make --jobs "$(nproc)"
rm -f "$record"
make install
built="$(env -u TMUX -u TMUX_PANE "$binary" -V)"
if [ "$built" != "tmux $version" ]; then
  echo "setup.sh: commit $pin built '$built', and $pin_file says tmux $version" >&2
  exit 1
fi
git rev-parse HEAD > "$record"
