use std::process::ExitCode;

fn main() -> ExitCode {
    match mdr_cli::app::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mdr: {error:#}");
            ExitCode::FAILURE
        }
    }
}
