// GUI subsystem in every build: no console window (a debug console would steal focus and,
// launched hidden, its SW_HIDE startup flag would hide the island's first ShowWindow).
// Logs still reach stderr when it is redirected; the Dock logs to %APPDATA%\dock-win11\dock.log.
#![windows_subsystem = "windows"]

fn main() {
    win_dock_island_lib::main_entry()
}
