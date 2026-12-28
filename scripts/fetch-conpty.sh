#!/usr/bin/env bash
set -euo pipefail

# Download Microsoft's packaged console host (MIT licensed) for use beside betamax.exe.
#
# The host built into Windows redraws a program's output before Betamax sees it. This newer one
# passes it through. portable-pty loads conpty.dll from the program's directory or PATH, and
# conpty.dll starts the OpenConsole.exe beside it.
#
# Usage:
#
#   scripts/fetch-conpty.sh <x64|arm64> <directory>
arch="${1:?architecture is required}"
directory="${2:?directory is required}"

version="1.25.261218001"
sha256="86e2d70f26646b6d717471d31d3c66651de9c2d96fd3e893a798e1682c9054ed"
name="microsoft.windows.console.conpty"

work_dir="$(mktemp -d)"
trap 'rm -rf "$work_dir"' EXIT

curl -fsSL --retry 3 -o "$work_dir/conpty.zip" \
  "https://api.nuget.org/v3-flatcontainer/$name/$version/$name.$version.nupkg"
# Git for Windows lacks shasum, and older macOS lacks sha256sum.
if command -v sha256sum > /dev/null; then
  check=(sha256sum)
else
  check=(shasum -a 256)
fi
echo "$sha256  $work_dir/conpty.zip" | "${check[@]}" -c - >&2

mkdir -p "$directory"
files=("runtimes/win-$arch/native/conpty.dll" "build/native/runtimes/$arch/OpenConsole.exe")
if command -v unzip > /dev/null; then
  unzip -q "$work_dir/conpty.zip" "${files[@]}" -d "$work_dir"
else
  # Git for Windows has no unzip, but the tar in Windows reads zip files.
  (cd "$work_dir" && "$(cygpath -u "$SYSTEMROOT")/System32/tar.exe" -xf conpty.zip "${files[@]}")
fi
cp "${files[@]/#/$work_dir/}" "$directory/"
