//! Lightweight Windows-native networking (WinHTTP) and DPAPI secret sealing
//! for Sirius specialized applet panels. Uses OS Schannel TLS and inherits
//! system proxy / PAC configuration automatically with zero extra TLS crates.
pub mod http;
pub mod secret;
