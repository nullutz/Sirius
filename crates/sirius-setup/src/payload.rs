//! Build-time and runtime must agree on the complete set of installed binaries.
pub const APP: &str = "sirius-app.exe";
pub const SHELL: &str = "sirius-shell.exe";
pub const CLI: &str = "sirius-cli.exe";
pub const MCP: &str = "sirius-mcp.exe";
pub const REQUIRED: [&str; 5] = [APP, SHELL, CLI, MCP, "README.md"];
pub const MODERN: [&str; 2] = ["SiriusMenu.dll", "SiriusIdentity.msix"];

pub fn names() -> impl Iterator<Item = &'static str> {
    REQUIRED.into_iter().chain(MODERN)
}
