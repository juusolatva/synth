#!/usr/bin/env bash
# Enforces the crate boundaries from PLAN.md 2.1 / AGENTS.md using cargo tree.
set -euo pipefail
cd "$(dirname "$0")/.."

fail=0
# usage: forbid <crate> <regex of forbidden dependency names>
forbid() {
    local crate=$1 pattern=$2 hits
    hits=$(cargo tree -p "$crate" -e normal,build --prefix none --format '{p}' \
        | awk '{print $1}' | sort -u | grep -Ex "$pattern" || true)
    if [[ -n $hits ]]; then
        echo "error: crate '$crate' must not depend on: $(echo "$hits" | tr '\n' ' ')" >&2
        fail=1
    fi
}

# usage: forbid_direct <crate> <regex>: like forbid, but only direct dependencies.
forbid_direct() {
    local crate=$1 pattern=$2 hits
    hits=$(cargo tree -p "$crate" -e normal,build --prefix none --format '{p}' --depth 1 \
        | awk 'NR>1 {print $1}' | sort -u | grep -Ex "$pattern" || true)
    if [[ -n $hits ]]; then
        echo "error: crate '$crate' must not depend directly on: $(echo "$hits" | tr '\n' ' ')" >&2
        fail=1
    fi
}

ui='ratatui|ratatui-.*|crossterm|egui|eframe|egui-.*|termwiz|termion'

# dsp: no dependencies at all except the optional libm.
hits=$(cargo tree -p dsp -e normal --prefix none --format '{p}' --depth 1 | awk 'NR>1 {print $1}' | grep -vx 'libm' || true)
if [[ -n $hits ]]; then echo "error: crate 'dsp' must have no dependencies (found: $(echo "$hits" | tr '\n' ' '))" >&2; fail=1; fi

forbid project "cpal|midir|rtrb|$ui|engine|audio-io|app-core"
forbid engine  "cpal|midir|$ui|audio-io|app-core|tokio"
forbid audio-io "$ui|app-core"
forbid app-core "cpal|midir|$ui|audio-io"   # the binary opens audio and hands app-core an EngineHandle
forbid frontend "$ui"                 # shared by the TUI and the GUI
forbid_direct frontend "cpal|midir"   # a frontend reaches them only through audio-io
forbid_direct tui "cpal|midir"
forbid_direct gui "cpal|midir"
forbid tui "egui|egui-.*|eframe|winit"
forbid gui "ratatui|ratatui-.*|crossterm"

if [[ $fail -ne 0 ]]; then exit 1; fi
echo "crate boundaries OK"
