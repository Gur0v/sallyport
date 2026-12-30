mod activity;
mod check;
mod config;
mod menu;
mod run;
mod wayland;

use std::io::{self, IsTerminal, stderr, stdout};
use std::path::Path;
use std::process::{Command, ExitCode};
use std::{env, fmt};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const HELP: &str = "\
Run desktop apps in bubblejail sandboxes

Usage: sallyport <COMMAND>

Commands:
  run <APP> [ARGS]...  Start an app in its sandbox
  check <APP>          Show what an app can reach, tested from inside
  sync                 Make the menu entries start the sandboxes

Options:
  -h, --help     Print help
  -V, --version  Print version

Each app has a file in ~/.config/sallyport, named <APP>.toml.";

/// Says which file an error is about.
trait At<T> {
    fn at(self, path: &Path) -> Result<T>;
}

impl<T> At<T> for io::Result<T> {
    fn at(self, path: &Path) -> Result<T> {
        self.map_err(|e| format!("{}: {}", path.display(), reason(&e)).into())
    }
}

/// The error without Rust's "(os error 2)".
fn reason(e: &io::Error) -> String {
    let text = e.to_string();
    text.split(" (os error").next().unwrap_or(&text).into()
}

const BOLD: u8 = 1;
const DIM: u8 = 2;
const RED: u8 = 31;
const GREEN: u8 = 32;
const YELLOW: u8 = 33;

fn paint(color: u8, text: impl fmt::Display, terminal: bool) -> String {
    if terminal && env::var_os("NO_COLOR").is_none_or(|v| v.is_empty()) {
        format!("\x1b[{color}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

/// For text that goes to stdout.
fn color(color: u8, text: impl fmt::Display) -> String {
    paint(color, text, stdout().is_terminal())
}

fn error(e: impl fmt::Display) {
    eprintln!("{} {e}", paint(RED, "error:", stderr().is_terminal()));
}

fn command(args: &[String]) -> Result<u8> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["run", app, rest @ ..] => run::run(app, rest),
        ["check", app] => check::check(app),
        ["sync"] => menu::sync(),
        // These run inside a sandbox.
        ["probe", network] => check::probe(network),
        ["receive", command @ ..] => activity::receive(command),
        ["relay"] => activity::relay(),
        ["help" | "-h" | "--help"] => {
            println!("{HELP}");
            Ok(0)
        }
        ["-V" | "--version"] => {
            println!("sallyport {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        [] => {
            eprintln!("{HELP}");
            Ok(2)
        }
        ["run" | "check"] => Err("which app? Try 'sallyport --help'".into()),
        [other, ..] => Err(format!("can't make sense of '{other}', try 'sallyport --help'").into()),
    }
}

fn main() -> ExitCode {
    let args: std::result::Result<Vec<_>, _> = env::args_os().skip(1).map(|arg| arg.into_string()).collect();
    let from_menu = env::args_os().nth(1).is_some_and(|arg| arg == "run") && !stderr().is_terminal();
    let result = match args {
        Ok(args) => command(&args),
        Err(arg) => Err(format!("{} isn't valid UTF-8", arg.display()).into()),
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            error(&e);
            // Nobody would see the line above.
            if from_menu {
                let _ = Command::new("notify-send")
                    .args(["-a", "sallyport", "--", "sallyport", &e.to_string()])
                    .status();
            }
            ExitCode::FAILURE
        }
    }
}
