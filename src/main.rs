mod activity;
mod check;
mod config;
mod menu;
mod run;
mod wayland;

use std::io::{IsTerminal, stderr};
use std::process::{Command, ExitCode};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const HELP: &str = "\
sallyport run APP [ARGS]   start an app in its sandbox
sallyport check APP        show what the app can reach, tested from inside
sallyport sync             make the menu entries start the sandboxes

Apps are described in ~/.config/sallyport/APP.toml";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["run", app, rest @ ..] => run::run(app, rest),
        ["check", app] => check::check(app),
        ["probe"] => check::probe(),
        ["receive", command @ ..] => activity::receive(command),
        ["relay"] => activity::relay(),
        ["sync"] => menu::sync(),
        ["help" | "-h" | "--help"] => {
            println!("{HELP}");
            Ok(0)
        }
        _ => Err(HELP.into()),
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("{e}");
            // Started from the menu, nobody would see the line above.
            if args.first() == Some(&"run") && !stderr().is_terminal() {
                let _ = Command::new("notify-send")
                    .args(["-a", "sallyport", "--", "sallyport", &e.to_string()])
                    .status();
            }
            ExitCode::FAILURE
        }
    }
}
