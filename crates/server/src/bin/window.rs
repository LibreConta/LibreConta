//! What the icon starts: the program in its own window, without a console.
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() -> std::process::ExitCode {
    libreconta_server::window()
}
