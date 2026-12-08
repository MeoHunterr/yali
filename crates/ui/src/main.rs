#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::io::Write;
use std::process::ExitCode;

#[cfg(windows)]
fn attach_parent_console_for_cli() {
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    #[allow(unsafe_code)]
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AttachConsole(dw_process_id: u32) -> i32;
    }
    // SAFETY: `AttachConsole(ATTACH_PARENT_PROCESS)` takes a scalar sentinel with no pointers;
    // ignoring a 0 return cleanly handles launches with no parent console (e.g. Explorer/CI).
    #[allow(unsafe_code)]
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(windows)]
fn set_windows_app_user_model_id() {
    #[allow(unsafe_code)]
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
    }
    let wide: Vec<u16> = yali::app_icon::APP_ID
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is a NUL-terminated UTF-16 buffer alive for the synchronous FFI call.
    #[allow(unsafe_code)]
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(wide.as_ptr());
    }
}

fn main() -> ExitCode {
    match yali::parse_cli_args(std::env::args()) {
        yali::CliAction::PrintStdout(text) => {
            #[cfg(windows)]
            attach_parent_console_for_cli();
            let _ = writeln!(std::io::stdout(), "{text}");
            ExitCode::SUCCESS
        }
        yali::CliAction::ErrorExit(err) => {
            #[cfg(windows)]
            attach_parent_console_for_cli();
            let _ = writeln!(std::io::stderr(), "{err}");
            ExitCode::from(2)
        }
        yali::CliAction::RunGui { open_gguf } => {
            #[cfg(windows)]
            set_windows_app_user_model_id();
            match yali::run(open_gguf) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    #[cfg(windows)]
                    attach_parent_console_for_cli();
                    let _ = writeln!(std::io::stderr(), "yali: {err:#}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}
