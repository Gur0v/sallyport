use crate::config::{self, Activity, App, INSIDE, Network};
use crate::{At, Result, activity, reason, wayland};
use rustix::io::{FdFlags, fcntl_setfd};
use std::fs::{self, DirBuilder, File};
use std::io::PipeWriter;
use std::os::unix::{ffi::OsStringExt, fs::DirBuilderExt, net::UnixStream, process::CommandExt};
use std::path::{self, Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use std::{env, thread};

const HEADER: &str = "# Written by sallyport, changes will be lost.\n";

/// Folders outside the home folder that every sandbox has.
const SYSTEM: [&str; 6] = ["/dev", "/etc", "/opt", "/proc", "/sys", "/usr"];

pub fn run(name: &str, args: &[&str]) -> Result<u8> {
    let app = config::load(name)?;
    let home = config::home()?;
    let mut command = app.command.clone();
    if app.activity == Some(Activity::Receive) {
        command.splice(0..0, [INSIDE.into(), "receive".into()]);
    }
    for arg in args {
        let path = file(arg)?;
        if let Some(path) = &path
            && !visible(path, &app, &home)
        {
            return Err(format!(
                "{name} can't see {}, add its folder to share or read in {name}.toml",
                config::short(path, &home)
            )
            .into());
        }
        command.push(match path {
            // The sandbox starts in another folder, so relative paths would break.
            Some(path) if !arg.starts_with("file:") => {
                path.into_os_string().into_string().map_err(|_| "path isn't UTF-8")?
            }
            _ => arg.to_string(),
        });
    }
    start(name, &app, &command, false)?.exec()
}

/// The existing file an argument stands for.
fn file(arg: &str) -> Result<Option<PathBuf>> {
    let path = match arg.strip_prefix("file://") {
        Some(url) => decode(url),
        None => arg.into(),
    };
    Ok(if path.exists() {
        Some(path::absolute(path)?)
    } else {
        None
    })
}

fn decode(url: &str) -> PathBuf {
    let mut bytes = vec![];
    let mut rest = url.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        let code = tail.get(..2).and_then(|hex| str::from_utf8(hex).ok());
        match code.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) if first == b'%' => {
                bytes.push(byte);
                rest = &tail[2..];
            }
            _ => {
                bytes.push(first);
                rest = tail;
            }
        }
    }
    std::ffi::OsString::from_vec(bytes).into()
}

fn visible(path: &Path, app: &App, home: &Path) -> bool {
    let shared = app.share.iter().chain(&app.read).map(|p| home.join(p));
    let extra = app.bubblejail.get("root_share").and_then(|v| v.as_table());
    let extra = extra.into_iter().flat_map(|t| t.values());
    let extra = extra.filter_map(|v| v.as_array()).flatten().filter_map(|v| v.as_str());
    shared
        .chain(extra.map(PathBuf::from))
        .chain(SYSTEM.map(PathBuf::from))
        .any(|folder| path.starts_with(folder))
}

pub struct Sandbox {
    pub command: Command,
    /// It was open already, so the command joins it.
    pub running: bool,
    /// bubblejail inherits these and holds them for as long as the sandbox runs.
    _held: (File, Option<PipeWriter>),
}

impl Sandbox {
    /// Becomes bubblejail, so this only returns if something went wrong.
    pub fn exec(mut self) -> Result<u8> {
        let e = self.command.exec();
        Err(format!("can't start {}: {}", self.command.get_program().display(), reason(&e)).into())
    }
}

pub fn start(name: &str, app: &App, command: &[String], wait: bool) -> Result<Sandbox> {
    let runtime = config::runtime()?;
    let dir = runtime.join("sallyport");
    fs::create_dir_all(&dir).at(&dir)?;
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
    let resolv = dir.join("resolv.conf");
    let inside = Path::new("/run/systemd/resolve/stub-resolv.conf");
    if app.network == Network::Private && fs::canonicalize("/etc/resolv.conf").is_ok_and(|real| real == inside) {
        // bubblejail puts a deleted file here, which containers inside the sandbox, like Steam's, can't mount.
        // Nothing can be mounted over it either, so replace the whole folder.
        bubblejail.args(["--debug-bwrap-args", "tmpfs", "/run/systemd/resolve"]);
        bubblejail
            .args(["--debug-bwrap-args", "ro-bind"])
            .args([&*resolv, inside]);
    }
    bubblejail.arg("--").arg(name).args(command);

    let lock = dir.join(format!("{name}.lock"));
    let lock = File::create(&lock).at(&lock)?;
    let mut tries = 0;
    while lock.try_lock().is_err() {
        if answers() {
            return Ok(Sandbox {
                command: bubblejail,
                running: true,
                _held: (lock, None),
            });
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
        fs::remove_dir_all(&leftovers).at(&leftovers)?;
    }

    // slirp4netns answers DNS here.
    fs::write(&resolv, "nameserver 10.0.2.3\n").at(&resolv)?;
    let instances = config::data()?.join("bubblejail/instances");
    write_services(&instances.join(name), app, &config::home()?, &runtime)?;
    fcntl_setfd(&lock, FdFlags::empty())?;
    let mut alive = None;
    if !app.x11 {
        let socket = dir.join(format!("{name}.wayland"));
        // The compositor closes the socket once nobody holds this anymore.
        // KWin finds the window's icon by this name.
        let pipe = wayland::restrict(&socket, app.desktop.as_deref().unwrap_or(name))?;
        fcntl_setfd(&pipe, FdFlags::empty())?;
        bubblejail.env("WAYLAND_DISPLAY", socket);
        alive = Some(pipe);
    }
    Ok(Sandbox {
        command: bubblejail,
        running: false,
        _held: (lock, alive),
    })
}

fn write_services(instance: &Path, app: &App, home: &Path, runtime: &Path) -> Result<()> {
    let file = instance.join("services.toml");
    if file.exists() && !fs::read_to_string(&file).at(&file)?.starts_with(HEADER) {
        return Err(format!(
            "{} wasn't made by sallyport, move the folder away first",
            instance.display()
        )
        .into());
    }
    for path in &app.share {
        let path = home.join(path);
        if !path.exists() {
            fs::create_dir_all(&path).at(&path)?;
            eprintln!("created {}", config::short(&path, home));
        }
    }
    for path in app.read.iter().map(|p| home.join(p)).filter(|p| !p.exists()) {
        eprintln!("{} doesn't exist, skipping it", config::short(&path, home));
    }
    let mut private = DirBuilder::new();
    private.recursive(true).mode(0o700);
    if app.activity.is_some() {
        let shared = activity::dir(runtime);
        private.create(&shared).at(&shared)?;
    }
    let services = app.services(home, runtime, &env::current_exe()?)?;

    // Last, because an instance without services.toml keeps bubblejail from starting any of them.
    private.create(instance.join("home")).at(instance)?;
    let new = instance.join("services.toml.new");
    fs::write(&new, format!("{HEADER}{services}")).at(&new)?;
    fs::rename(&new, &file).at(&file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn app(text: &str) -> App {
        toml::from_str(text).unwrap()
    }

    #[test]
    fn links_to_files() {
        assert_eq!(decode("/a%20b/%D1%97.txt"), Path::new("/a b/ї.txt"));
        assert_eq!(decode("/100%/%zz"), Path::new("/100%/%zz"));
        assert_eq!(file("https://example.com").unwrap(), None);
    }

    #[test]
    fn only_shared_files_are_visible() {
        let app = app("command = ['x']\nshare = ['A']\nread = ['B/c']\n[bubblejail.root_share]\npaths = ['/mnt/x']");
        let sees = |path: &str| visible(path.as_ref(), &app, "/home/me".as_ref());
        for path in ["/home/me/A/1", "/home/me/B/c", "/mnt/x/1", "/usr/bin/env"] {
            assert!(sees(path), "{path}");
        }
        for path in ["/home/me/Ab", "/home/me/B", "/home/me", "/mnt/y", "/tmp/1"] {
            assert!(!sees(path), "{path}");
        }
    }

    #[test]
    fn a_failed_start_leaves_no_instance() {
        let dir = env::temp_dir().join(format!("sallyport-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let write = |app: &App| write_services(&dir.join("i/x"), app, &dir, &dir);

        symlink("/nonexistent", dir.join("gone")).unwrap();
        assert!(write(&app("command = ['x']\nshare = ['gone/a']")).is_err());
        assert!(!dir.join("i").exists());

        write(&app("command = ['x']\nshare = ['new']")).unwrap();
        let services = fs::read_to_string(dir.join("i/x/services.toml")).unwrap();
        assert!(services.contains(dir.join("new").to_str().unwrap()));

        fs::write(dir.join("i/x/services.toml"), "[wayland]").unwrap();
        assert!(write(&app("command = ['x']")).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
