// SPDX-License-Identifier: GPL-3.0-only

//! Plays audiobooks without a window. The session bus starts it when the window asks for it.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into())).with_writer(std::io::stderr).init();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(audiobooks::service::run(audiobooks::paths::Dirs::new()))
}
