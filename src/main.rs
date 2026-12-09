//! `marknext [FILE]`: runs the editor on the machine's native backend.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
use nsh_platform_linux as platform;
#[cfg(target_os = "macos")]
use nsh_platform_macos as platform;
#[cfg(target_os = "windows")]
use nsh_platform_windows as platform;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn main() -> impl std::process::Termination {
    nsh_app_marknext::logger::init();
    let args = match nsh_app_marknext::startup::Args::parse(std::env::args_os().skip(1)) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("marknext: {message}\n\n{}", nsh_app_marknext::startup::USAGE);
            std::process::exit(2);
        }
    };
    if args.help {
        println!("{}", nsh_app_marknext::startup::USAGE);
        std::process::exit(0);
    }
    nsh_app_marknext::startup::set(args);
    #[cfg(target_os = "linux")]
    nsh_app_marknext::ime::install();
    platform::run_app(
        platform::AppSource::Rust(platform::Root::of::<nsh_app_marknext::App>()),
        platform::AppOptions {
            title: "Marknext".to_owned(),
            app_id: "dev.marknext.Marknext".to_owned(),
            size: (1100, 760),
            // A second `marknext FILE` hands FILE to the running window.
            // macOS keeps one instance of an app itself.
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            single_instance: true,
            ..Default::default()
        },
    )
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
compile_error!("Marknext runs on Linux, macOS and Windows.");
