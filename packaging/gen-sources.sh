#!/usr/bin/env bash
# Regenerates cargo-sources.json (every crate of ../Cargo.lock as a flatpak-builder source).
# Run it again whenever Cargo.lock changes. Needs python3 and network access.
set -euo pipefail

# flatpak-builder-tools, cargo/flatpak-cargo-generator.py at a pinned commit.
GENERATOR_COMMIT=41c20aa10819cdb2a4f3ca171758a96d1955c018
GENERATOR_URL="https://raw.githubusercontent.com/flatpak/flatpak-builder-tools/${GENERATOR_COMMIT}/cargo/flatpak-cargo-generator.py"

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

curl -sSfL "$GENERATOR_URL" -o "$work/flatpak-cargo-generator.py"

python=python3
if ! python3 -c 'import aiohttp, tomlkit, yaml' 2>/dev/null; then
    python3 -m venv "$work/venv"
    "$work/venv/bin/pip" install --quiet aiohttp tomlkit PyYAML
    python="$work/venv/bin/python"
fi

"$python" "$work/flatpak-cargo-generator.py" "$here/../Cargo.lock" -o "$here/cargo-sources.json"
echo "wrote $here/cargo-sources.json"
