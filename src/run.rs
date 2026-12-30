use crate::config::{self, Activity, App, INSIDE};
use crate::{Result, activity, wayland};
use rustix::io::{FdFlags, fcntl_setfd};
use std::fs::{self, DirBuilder, File};
use std::os::unix::{fs::DirBuilderExt, net::UnixStream, process::CommandExt};
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use std::{env, path, thread};

const HEADER: &str = "# Written by sallyport, changes will be lost.\n";

pub fn run(name: &str, args: &[&str]) -> Result<u8> {
    let app = config::load(name)?;
    let mut command = app.command.clone();
    if app.activity == Some(Activity::Receive) {
        command.splice(0..0, [INSIDE.into(), "receive".into()]);
    }
    for arg in args {
        // The sandbox starts in another folder, so relative paths would break.
        command.push(match Path::new(arg).exists() {
            true => path::absolute(arg)?
                .into_os_string()
                .into_string()
                .map_err(|_| "path is not UTF-8")?,
            false => arg.to_string(),
        });
    }
    start(name, &app, &command, false)
}

/// Becomes bubblejail, so this only returns if something went wrong.
pub fn start(name: &str, app: &App, command: &[String], wait: bool) -> Result<u8> {
    let runtime = config::runtime()?;
    let dir = runtime.join("sallyport");
    fs::create_dir_all(&dir)?;
    let leftovers = runtime.join("bubblejail").join(name);
    let answers = || UnixStream::connect(leftovers.join("helper/helper.socket")).is_ok();

    let mut bubblejail = Command::new(if app.skip_vpn { "mullvad-exclude" } else { "bubblejail" });
    if app.skip_vpn {
        bubblejail.arg("bubblejail");
    }
    bubblejail.arg("run");
    if wait {
        bubblejail.arg("--wait");
    }
    bubblejail.arg(name).args(command);

    // bubblejail inherits the lock and holds it for as long as the sandbox runs.
    let lock = File::create(dir.join(format!("{name}.lock")))?;
    let mut tries = 0;
    while lock.try_lock().is_err() {
        if answers() {
            // Already running: bubblejail passes the command on.
            return Err(bubblejail.exec().into());
        }
        tries += 1;
        if tries > 100 {
            return Err(format!("{name} is starting or stopping, but never finished").into());
        }
        thread::sleep(Duration::from_millis(100));
    }
    if answers() {
        return Err(format!("{name} already runs in a sandbox that sallyport didn't start, quit it first").into());
    }
    // bubblejail refuses to start if a crash left its folder behind.
    if leftovers.exists() {
        fs::remove_dir_all(&leftovers)?;
    }

    write_services(name, app)?;
    fcntl_setfd(&lock, FdFlags::empty())?;
    if app.x11 {
        return Err(bubblejail.exec().into());
    }
    let socket = dir.join(format!("{name}.wayland"));
    // The compositor closes the socket once nobody holds this anymore.
    // KWin finds the window's icon by this name.
    let alive = wayland::restrict(&socket, app.desktop.as_deref().unwrap_or(name))?;
    fcntl_setfd(&alive, FdFlags::empty())?;
    Err(bubblejail.env("WAYLAND_DISPLAY", socket).exec().into())
}

fn write_services(name: &str, app: &App) -> Result<()> {
    let home = config::home()?;
    let instance = config::data()?.join("bubblejail/instances").join(name);
    let file = instance.join("services.toml");
    if file.exists() && !fs::read_to_string(&file)?.starts_with(HEADER) {
        return Err(format!("{} wasn't written by sallyport, move it away first", file.display()).into());
    }
    let runtime = config::runtime()?;
    let services = app.services(&home, &runtime, &env::current_exe()?)?;
    let mut private = DirBuilder::new();
    private.recursive(true).mode(0o700).create(instance.join("home"))?;
    if app.activity.is_some() {
        private.create(activity::dir(&runtime))?;
    }
    for path in &app.share {
        let path = home.join(path);
        if !path.exists() {
            fs::create_dir_all(path)?;
        }
    }
    Ok(fs::write(file, format!("{HEADER}{services}"))?)
}
