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

fn main() -> ExitCode {
    #[cfg(windows)]
    if std::env::args().len() > 1 {
        attach_parent_console_for_cli();
    }
    match yali::parse_cli_args(std::env::args()) {
        yali::CliAction::PrintStdout(text) => {
            let _ = writeln!(std::io::stdout(), "{text}");
            ExitCode::SUCCESS
        }
        yali::CliAction::ErrorExit(err) => {
            let _ = writeln!(std::io::stderr(), "{err}");
            ExitCode::from(2)
        }
        yali::CliAction::RunGui => match yali::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                let _ = writeln!(std::io::stderr(), "yali: {err:#}");
                ExitCode::FAILURE
            }
        },
    }
}
