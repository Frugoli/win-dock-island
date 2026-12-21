#!/usr/bin/env bash
# Starts Win Dock Island (Dock + Dynamic Island) on Windows 11 when Ubuntu (WSL2) opens.
# Safe, non-blocking and single-instance: when the app is already running (it also starts with
# Windows, through the Dock's autostart), it is told that WSL is up (`--wsl-ready`) so the
# Dynamic Island reconnects right away instead of waiting for its next check (≤ 5 s).

[ -n "${WSL_INTEROP:-}" ] || exit 0

APP_EXE="${WIN_DOCK_ISLAND_EXE:-/mnt/c/Users/henri/AppData/Local/Win Dock Island/Win Dock Island.exe}"

# Only when installed on Windows 11
[ -f "$APP_EXE" ] || exit 0

if /mnt/c/Windows/System32/tasklist.exe /FI "IMAGENAME eq Win Dock Island.exe" /NH </dev/null 2>/dev/null | grep -qi "Win Dock Island.exe"; then
  # Running: the second launch only forwards the flag to the first instance and exits.
  nohup "$APP_EXE" --wsl-ready </dev/null >/dev/null 2>&1 &
  exit 0
fi

# Launch detached on Windows 11 without blocking the WSL2 terminal
nohup "$APP_EXE" </dev/null >/dev/null 2>&1 &
