// GTK signal handlers are naturally `Rc<dyn Fn(..)>`-shaped; aliasing each adds noise.
#![allow(clippy::type_complexity)]

mod application;
mod core;
mod database;
mod integrations;
mod services;
mod settings;
mod ui;

use gtk::glib;

fn main() -> glib::ExitCode {
    // Before an update can replace the executable.
    services::update::remember_launch();
    // `luma --cleanup-run` is what the systemd timer starts. It must work with
    // no display, so it is handled before GTK or logging are touched.
    let args: Vec<String> = std::env::args().collect();
    match core::diskmgr::headless::parse_args(&args) {
        Ok(Some(a)) => std::process::exit(core::diskmgr::headless::main(a)),
        Ok(None) => {}
        Err(e) => {
            eprintln!("luma: {e}\nUsage: luma --cleanup-run [--dry-run] [--config FILE]");
            std::process::exit(2);
        }
    }
    // `RUST_LOG=debug luma` for diagnostics; warnings only by default.
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();
    // Started by the D-Bus activation file when an app wants an Open or Save dialog.
    if args.get(1).map(String::as_str) == Some("--portal") {
        return application::portal::run();
    }
    let code = application::app::run();
    // "Restart now" after an update: start the new version in this process.
    services::update::restart_if_requested();
    code
}
