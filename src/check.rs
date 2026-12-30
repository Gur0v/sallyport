use crate::config::{self, App, INSIDE};
use crate::{BOLD, DIM, Result, YELLOW, color, reason, run, wayland};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;
use std::{env, fs};

/// Wayland interfaces that can type, read the clipboard or look at other windows.
const RISKY: [&str; 12] = [
    "ext_data_control_manager_v1",
    "ext_foreign_toplevel_list_v1",
    "ext_image_copy_capture_manager_v1",
    "org_kde_kwin_fake_input",
    "org_kde_plasma_window_management",
    "zkde_screencast_unstable_v1",
    "zwlr_data_control_manager_v1",
    "zwlr_foreign_toplevel_manager_v1",
    "zwlr_screencopy_manager_v1",
    "zwlr_virtual_pointer_manager_v1",
    "zwp_input_method_manager_v2",
    "zwp_virtual_keyboard_manager_v1",
];

/// Folders every sandbox has, or that belong to sallyport and bubblejail.
const USUAL: [&str; 13] = [
    "/.flatpak-info",
    "/dev",
    "/etc",
    "/opt",
    "/proc",
    "/run/dbus",
    "/run/sallyport",
    "/run/systemd",
    "/sys",
    "/tmp/.X11-unix",
    "/tmp/.Xauthority",
    "/usr",
    "/var/run/dbus",
];

const NETWORK: &str = "/proc/self/ns/net";
const MARK: &str = "sallyport-report ";

/// What the sandbox looks like from inside.
#[derive(Serialize, Deserialize)]
struct Report {
    online: bool,
    localhost: bool,
    x11: bool,
    /// The risky interfaces, if there is Wayland at all.
    wayland: Option<Vec<String>>,
    keyboards: bool,
    camera: bool,
    sound: bool,
    /// Nothing if the test itself failed.
    wallet: Option<bool>,
    files: Vec<(String, bool)>,
}

pub fn check(name: &str) -> Result<u8> {
    let app = config::load(name)?;
    let network = fs::read_link(NETWORK)?.display().to_string();
    let mut sandbox = run::start(name, &app, &[INSIDE.into(), "probe".into(), network], true)?;
    let out = sandbox.command.output().map_err(|e| {
        format!(
            "can't start {}: {}",
            sandbox.command.get_program().display(),
            reason(&e)
        )
    })?;

    let text = String::from_utf8_lossy(&out.stdout);
    let report = text.lines().find_map(|line| line.strip_prefix(MARK));
    let Some(report) = report.and_then(|json| serde_json::from_str::<Report>(json).ok()) else {
        if sandbox.running {
            return Err(format!("{name} is running with an older sallyport, quit it and try again").into());
        }
        eprint!("{text}{}", String::from_utf8_lossy(&out.stderr));
        return Err("the test didn't run, bubblejail's output is above".into());
    };

    println!("{}", color(BOLD, name));
    if sandbox.running {
        println!("{}", color(DIM, "Already running, so this is what it started with."));
    }
    for (label, text, risky) in rows(&report, &app) {
        let label = color(DIM, format!("{label:<12}"));
        println!("  {label}{}", if risky { color(YELLOW, text) } else { text });
    }
    Ok(0)
}

/// Label, text, and whether it deserves a second look.
fn rows(report: &Report, app: &App) -> Vec<(&'static str, String, bool)> {
    let mut rows = vec![];
    let mut row = |label, text: &str, risky| rows.push((label, text.to_string(), risky));
    match (report.online, report.localhost) {
        (true, true) => row("Network", "yes, including programs on localhost", true),
        (true, false) => row("Network", "yes, but not programs on localhost", false),
        (false, _) => row("Network", "no", false),
    }
    if report.x11 {
        row("Screen", "all X11 apps", true);
    }
    match report.wayland.as_deref() {
        None => {}
        Some([]) => row("Screen", "only its own windows", false),
        Some(risky) => row("Screen", &format!("Wayland with {}", risky.join(", ")), true),
    }
    match (report.keyboards, report.x11) {
        (true, _) => row("Keyboard", "everything you type", true),
        (false, true) => row("Keyboard", "what you type in X11 apps", true),
        (false, false) => row("Keyboard", "only in its own windows", false),
    }
    row("Camera", if report.camera { "yes" } else { "no" }, report.camera);
    match report.sound {
        true => row("Sound", "yes, including the microphone", false),
        false => row("Sound", "no", false),
    }
    match (report.wallet, app.wallet) {
        (Some(true), _) => row("Wallet", "yes, every password in it", true),
        (Some(false), true) => row("Wallet", "yes, but no wallet is running", true),
        (Some(false), false) => row("Wallet", "no", false),
        (None, _) => row("Wallet", "unknown, busctl didn't work", true),
    }
    for (label, writable) in [("Can change", true), ("Can read", false)] {
        let mut label = label;
        for (path, _) in report.files.iter().filter(|(_, w)| *w == writable) {
            row(label, path, false);
            label = "";
        }
    }
    rows
}

/// Runs inside the sandbox.
pub fn probe(host_network: &str) -> Result<u8> {
    let devices = |dir: &str, prefix: &str| {
        let mut names = fs::read_dir(dir).into_iter().flatten().flatten();
        names.any(|e| e.file_name().to_string_lossy().starts_with(prefix))
    };
    let mut wayland = None;
    if env::var_os("WAYLAND_DISPLAY").is_some() {
        let mut risky = wayland::interfaces()?;
        risky.retain(|name| RISKY.contains(&name.as_str()));
        wayland = Some(risky);
    }
    let mounted = fs::read_to_string("/proc/self/mountinfo")?;
    let report = Report {
        online: fs::read_to_string("/proc/net/dev")?
            .lines()
            .skip(2)
            .any(|line| !line.trim_start().starts_with("lo:")),
        localhost: fs::read_link(NETWORK)?.to_str() == Some(host_network),
        x11: env::var_os("DISPLAY").is_some(),
        wayland,
        keyboards: devices("/dev/input", "event"),
        camera: devices("/dev", "video"),
        sound: config::runtime()?.join("pulse/native").exists(),
        wallet: owned("org.freedesktop.secrets"),
        files: mounts(&mounted, &config::home()?, &config::runtime()?),
    };
    println!("{MARK}{}", serde_json::to_string(&report)?);
    Ok(0)
}

fn owned(name: &str) -> Option<bool> {
    let bus = "org.freedesktop.DBus";
    let path = "/org/freedesktop/DBus";
    let out = Command::new("busctl")
        .args(["--user", "call", bus, path, bus, "NameHasOwner", "s", name])
        .output()
        .ok()?;
    match out.stdout.trim_ascii() {
        b"b true" => Some(true),
        b"b false" => Some(false),
        _ => None,
    }
}

/// Paths the user shared, and whether they are writable.
fn mounts(mountinfo: &str, home: &Path, runtime: &Path) -> Vec<(String, bool)> {
    let mut found = vec![];
    for line in mountinfo.lines() {
        let mut fields = line.split(' ').skip(4);
        let (Some(path), Some(options)) = (fields.next(), fields.next()) else {
            continue;
        };
        let path = path.replace("\\040", " ");
        let path = Path::new(&path);
        if path == home || path == Path::new("/") || path.starts_with(runtime) {
            continue;
        }
        if !USUAL.iter().any(|usual| path.starts_with(usual)) {
            found.push((config::short(path, home), options.split(',').all(|o| o != "ro")));
        }
    }
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_paths() {
        let info = "1 2 0:1 / / ro - x\n1 2 0:1 / /usr ro - x\n1 2 0:1 / /home/me rw - x\n1 2 0:1 / /run/user/1/bus rw - x\n\
            1 2 0:1 / /home/me/My\\040Files ro,nosuid - x\n1 2 0:1 / /mnt/b rw - x";
        let found = mounts(info, "/home/me".as_ref(), "/run/user/1".as_ref());
        assert_eq!(found, [("/mnt/b".into(), true), ("~/My Files".into(), false)]);
    }

    #[test]
    fn a_failed_test_is_not_a_no() {
        let app: App = toml::from_str("command = ['x']").unwrap();
        let report = r#"{"online":true,"localhost":true,"x11":true,"wayland":null,"keyboards":false,
            "camera":false,"sound":true,"wallet":null,"files":[["~/A",true],["~/B",true]]}"#;
        let rows = rows(&serde_json::from_str(report).unwrap(), &app);
        let text = |label| rows.iter().find(|row| row.0 == label).unwrap().1.as_str();
        assert!(text("Network").contains("localhost"));
        assert!(text("Keyboard").contains("X11"));
        assert!(text("Wallet").starts_with("unknown"));
        assert_eq!(text(""), "~/B");
    }
}
