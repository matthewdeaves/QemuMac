//! QemuMac: run classic Macs in QEMU. Pure logic (`config`, `db`, `qemu`, `hfs`,
//! `cli`) is kept apart from the modules that touch files and processes.
//!
//! All of it is the one program, with no library beside it, so that the
//! compiler sees what nothing uses.

mod catalog;
mod cli;
mod config;
mod db;
mod doctor;
mod download;
mod fail;
mod fetch;
mod files;
mod hfs;
mod hfsutils;
mod host;
mod install;
mod inuse;
mod lock;
mod macroman;
mod new;
mod pram;
mod proc;
mod qemu;
mod run;
mod shared;
mod ui;

use crate::fail::Result;
use std::io::Write;

fn dispatch() -> Result<()> {
    let args = arguments()?;
    let command = cli::parse(&args)?;
    if let cli::Command::Help(text) = &command {
        let _ = write!(std::io::stdout(), "{text}");
        return Ok(());
    }
    let mut host = host::Host::detect()?;
    // Doctor changes nothing, so it does not make the folder.
    if matches!(command, cli::Command::Doctor) && !host.home.is_dir() {
        // Relative to the folder, as it will be, not to where this was typed.
        host.qemu_install_dir = host.home.join(&host.qemu_install_dir);
        return doctor::doctor(&host, false);
    }
    crate::files::ensure_directory(&host.home)?;
    host.enter()?;
    carry_out(&host, command)
}

fn arguments() -> Result<Vec<String>> {
    std::env::args_os()
        .skip(1)
        .map(std::ffi::OsString::into_string)
        .collect::<std::result::Result<_, _>>()
        .map_err(|a| {
            let shown = a.to_string_lossy();
            crate::fail::Fail::new(format!("This argument is not text: {shown}"))
        })
}

fn carry_out(host: &host::Host, command: cli::Command) -> Result<()> {
    match command {
        cli::Command::Help(_) => Ok(()),
        cli::Command::Run(o) => catalog::first_use().and_then(|()| run::run(host, &o)),
        cli::Command::New(o) => catalog::first_use().and_then(|()| new::new(host, o)),
        cli::Command::List(what) => catalog::first_use().and_then(|()| cli::list(what)),
        cli::Command::Download(o) => download::download(host, &o),
        cli::Command::Shared(o) => shared_disk(host, o),
        cli::Command::Install(o) => install::install(host, &o),
        cli::Command::Doctor => doctor::doctor(host, true),
    }
}

fn put_one(host: &host::Host, disk: &shared::Shared, file: &str, replace: bool) -> Result<()> {
    let path = host.caller_dir.join(file);
    let name = match path.file_name() {
        Some(n) => n.to_str().ok_or_else(|| {
            crate::fail::Fail::new(format!(
                "The file name of {} is not text. Rename it, then run this again.",
                path.display()
            ))
        })?,
        None => file,
    };
    disk.put(&path, name, replace)
}

fn shared_disk(host: &host::Host, o: cli::SharedOptions) -> Result<()> {
    let disk = shared::Shared::new(host, o.disk.as_deref());
    match o.action {
        cli::Action::Mount => disk.mount(),
        cli::Action::Release => disk.release(),
        cli::Action::List => disk.list(),
        cli::Action::Put(files) => {
            for (done, file) in files.iter().enumerate() {
                let put = put_one(host, &disk, file, o.replace);
                if put.is_err() && files.len() > 1 {
                    ui::info(&format!("Not copied: {}", files[done..].join(" ")));
                }
                put?;
            }
            Ok(())
        }
        cli::Action::Get(name, folder) => {
            let folder = folder.map(|f| host.caller_dir.join(f));
            disk.get(&name, folder.as_deref().unwrap_or(&host.caller_dir))
        }
    }
}

fn main() {
    // A closed pipe ends the program as it does any other, not with a panic.
    // SAFETY: restoring the default action before anything else runs.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    std::panic::set_hook(Box::new(|info| {
        eprintln!("Error: QemuMac hit a fault of its own: {info}\nPlease report it, with the command you ran.");
    }));
    if let Err(fail) = dispatch() {
        if !fail.message.is_empty() {
            ui::error(&fail.message);
        }
        std::process::exit(fail.code);
    }
}
