#![windows_subsystem = "windows"]

fn main() -> std::process::ExitCode {
    sirius_i18n::init();
    if sirius_shell::run_helper().is_ok() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
