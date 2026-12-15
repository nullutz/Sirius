#![windows_subsystem = "windows"]

fn main() -> std::process::ExitCode {
    if sirius_shell::run_helper().is_ok() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
