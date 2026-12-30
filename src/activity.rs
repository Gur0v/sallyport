use crate::{Result, config};
use rustix::process::{Signal, set_parent_process_death_signal};
use std::fs;
use std::io::{self, Read, Write};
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
        let (from_app, to_discord) = (app.try_clone()?, discord.try_clone()?);
        pass_on(from_app, to_discord, only_activities);
        pass_on(discord, app, |from, to| io::copy(from, to).map(drop));
    }
    Ok(0)
}

/// Discord takes many commands here, such as reading messages. Apps only get to set their activity.
fn only_activities(from: &mut UnixStream, to: &mut UnixStream) -> io::Result<()> {
    #[derive(serde::Deserialize)]
    struct Frame {
        cmd: String,
    }
    const FRAME: u32 = 1;
    loop {
        let mut head = [0; 8];
        from.read_exact(&mut head)?;
        let [kind, size] = [0, 4].map(|at| u32::from_le_bytes(head[at..at + 4].try_into().unwrap()));
        if size > 64 * 1024 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut body = vec![0; size as usize];
        from.read_exact(&mut body)?;
        if kind != FRAME || serde_json::from_slice::<Frame>(&body).is_ok_and(|frame| frame.cmd == "SET_ACTIVITY") {
            to.write_all(&head)?;
            to.write_all(&body)?;
        }
    }
}

fn pass_on(
    mut from: UnixStream,
    mut to: UnixStream,
    copy: impl Fn(&mut UnixStream, &mut UnixStream) -> io::Result<()> + Send + 'static,
) {
    thread::spawn(move || {
        let _ = copy(&mut from, &mut to);
        let _ = to.shutdown(Shutdown::Both);
        let _ = from.shutdown(Shutdown::Both);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_can_only_set_their_activity() {
        let frame =
            |kind: u32, body: &str| [&kind.to_le_bytes(), &(body.len() as u32).to_le_bytes(), body.as_bytes()].concat();
        let hello = frame(0, r#"{"v":1,"client_id":"1"}"#);
        let song = frame(1, r#"{"cmd":"SET_ACTIVITY","args":{}}"#);
        let (mut app, relay_in) = UnixStream::pair().unwrap();
        let (relay_out, mut discord) = UnixStream::pair().unwrap();
        pass_on(relay_in, relay_out, only_activities);
        for sent in [
            &hello,
            &frame(1, r#"{"cmd":"AUTHORIZE","args":{}}"#),
            &frame(1, r#"{"cmd":"SET_ACTIVITY","cmd":"AUTHORIZE"}"#),
            &frame(1, r#"{"cmd":"SET_ACTIVITY","\u0063md":"AUTHORIZE"}"#),
            &frame(1, "nonsense"),
            &song,
        ] {
            app.write_all(sent).unwrap();
        }
        app.shutdown(Shutdown::Write).unwrap();
        let mut got = vec![];
        discord.read_to_end(&mut got).unwrap();
        assert_eq!(got, [hello, song].concat());
    }
}
