use std::process::ExitCode;

fn main() -> ExitCode {
    match yali::parse_cli_args(std::env::args()) {
        yali::CliAction::PrintStdout(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        yali::CliAction::ErrorExit(err) => {
            eprintln!("{err}");
            ExitCode::from(2)
        }
        yali::CliAction::RunGui => match yali::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("yali: {err:#}");
                ExitCode::FAILURE
            }
        },
    }
}
