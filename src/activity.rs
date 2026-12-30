use crate::{Result, config};
use rustix::process::{Signal, set_parent_process_death_signal};
use std::fs;
use std::io;
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, thread};

const SOCKET: &str = "discord-ipc-0";

/// Discord's Flatpak uses this folder, so apps already look there.
pub fn dir(runtime: &Path) -> PathBuf {
    runtime.join("app/com.discordapp.Discord")
}

/// Runs inside Discord's sandbox: starts the relay, then becomes Discord.
pub fn receive(command: &[&str]) -> Result<u8> {
    let (program, args) = command.split_first().ok_or("command is empty")?;
    if UnixStream::connect(dir(&config::runtime()?).join(SOCKET)).is_err() {
        Command::new(env::current_exe()?).arg("relay").spawn()?;
    }
    Err(Command::new(program).args(args).exec().into())
}

/// Discord only listens in its private runtime folder, this passes on what arrives in the shared one.
pub fn relay() -> Result<u8> {
    // The sandbox stays open for as long as anything runs in it.
    set_parent_process_death_signal(Some(Signal::TERM))?;
    let runtime = config::runtime()?;
    let shared = dir(&runtime).join(SOCKET);
    if shared.exists() {
        fs::remove_file(&shared)?;
    }
    for app in UnixListener::bind(shared)?.incoming() {
        let app = app?;
        // Discord isn't ready yet or has this turned off, the app will try again.
        let Ok(discord) = UnixStream::connect(runtime.join(SOCKET)) else {
            continue;
        };
        pass_on(app.try_clone()?, discord.try_clone()?);
        pass_on(discord, app);
    }
    Ok(0)
}

fn pass_on(mut from: UnixStream, mut to: UnixStream) {
    thread::spawn(move || {
        let _ = io::copy(&mut from, &mut to);
        let _ = to.shutdown(Shutdown::Both);
        let _ = from.shutdown(Shutdown::Both);
    });
}
