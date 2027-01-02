#!/bin/zsh
# Finder launches .command files with a minimal PATH.
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
exec python3 -B "${0:A:h}/../.agents/skills/compare-diff-and-fix/scripts/export_overlay.py" "$@"
