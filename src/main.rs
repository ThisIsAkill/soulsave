// On Windows the app is built as a GUI program, so no console window opens next to it.
// Command-line use re-attaches to the console it was started from (see `attach_console`).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod additem;
mod cli;
mod container;
mod ds1char;
mod ds1world;
mod extras;
mod games;
mod gui;
mod inventory;
mod items;
mod reinforce;
mod scan;
mod world;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        gui::run(None)
    } else if args.len() == 1 && std::path::Path::new(&args[0]).is_file() {
        gui::run(Some(std::path::PathBuf::from(&args[0])))
    } else {
        attach_console();
        cli::run(&args)
    }
}

/// A Windows GUI program has no console, so print to the one of the shell that started it.
#[cfg(windows)]
fn attach_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    // SAFETY: plain Win32 call with no pointers; failure (no parent console) is harmless.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(windows))]
fn attach_console() {}
