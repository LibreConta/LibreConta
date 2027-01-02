//! The program: its screens, what they ask from the books, and the two ways to start it. The
//! window of Windows and the console program are the same program with another face.

mod anaf_forms;
mod anaf_kit;
mod anaf_tool;
mod api;
mod browser_window;
mod certificate;
mod console;
mod filing_net;
mod firebird_tool;
mod folder;
mod hooks;
mod mail_smtp;
#[cfg(test)]
mod mail_stand_in;
mod mcp_bridge;
#[cfg(any(windows, test))]
mod native_window;
mod net;
mod online_http;
mod rest_http;
mod saga_places;
mod saga_web;
mod service;
mod spv_http;
mod start;

pub use console::main as console;

/// What the icon of the program starts. On Windows the program has a window of its own; the other
/// systems show the same screens in a window without bars of the browser they have.
#[must_use]
pub fn window() -> std::process::ExitCode {
    #[cfg(windows)]
    return native_window::main();
    #[cfg(not(windows))]
    console::in_a_window()
}
