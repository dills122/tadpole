//! `treepool-demo`: see `treepool_demo` (the library) and docs/demo.md.

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use treepool_demo::args::{self, Command, USAGE};
use treepool_demo::{report, run, DemoError};

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_sig: libc::c_int) {
    // Only an atomic store: async-signal-safe. The run polls it between steps
    // and cleans up through its destructors.
    STOP.store(true, Ordering::SeqCst);
}

fn install_signal_handlers() {
    let handler = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
    for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        // SAFETY: `on_signal` only performs an atomic store.
        unsafe {
            libc::signal(sig, handler);
        }
    }
}

fn main() -> ExitCode {
    let cmd = match args::parse(std::env::args_os().skip(1)) {
        Ok(c) => c,
        Err(e) => return fail(&e),
    };
    let (opts, json) = match cmd {
        Command::Help => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Command::Run { opts, json } => (opts, json),
    };
    install_signal_handlers();
    match run(&opts, &STOP) {
        Ok(r) => {
            if json {
                println!("{}", report::to_json(&r));
            } else {
                print!("{}", report::to_text(&r));
            }
            // A parity failure is a failure of the product, not a quiet result.
            if r.parity_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(e) => fail(&e),
    }
}

fn fail(e: &DemoError) -> ExitCode {
    eprintln!("treepool-demo: {e}");
    ExitCode::from(u8::try_from(e.exit_code()).unwrap_or(1))
}
