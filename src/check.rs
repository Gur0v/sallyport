use crate::config::{self, INSIDE};
use crate::{Result, run, wayland};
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

pub fn check(name: &str) -> Result<u8> {
    run::start(name, &config::load(name)?, &[INSIDE.into(), "probe".into()], true)
}

/// Runs inside the sandbox.
pub fn probe() -> Result<u8> {
    let yes = |b| if b { "yes" } else { "no" };
    let devices = |dir: &str, prefix: &str| {
        let names = fs::read_dir(dir).into_iter().flatten().flatten();
        names
            .filter(|e| e.file_name().to_string_lossy().starts_with(prefix))
            .count()
            > 0
    };

    let online = fs::read_to_string("/proc/net/dev")?
        .lines()
        .skip(2)
        .any(|line| !line.trim_start().starts_with("lo:"));
    println!("network    {}", yes(online));
    if env::var_os("DISPLAY").is_some() {
        println!("screen     X11, can watch and control other X11 apps");
    }
    if env::var_os("WAYLAND_DISPLAY").is_some() {
        let mut risky = wayland::interfaces()?;
        risky.retain(|name| RISKY.contains(&name.as_str()));
        match risky.as_slice() {
            [] => println!("screen     Wayland, only its own windows"),
            _ => println!("screen     Wayland, with access to {}", risky.join(", ")),
        }
    }
    println!("keyboards  {}", yes(devices("/dev/input", "event")));
    println!("camera     {}", yes(devices("/dev", "video")));
    println!("wallet     {}", yes(owned("org.freedesktop.secrets")));

    let home = config::home()?;
    println!("files");
    for (path, access) in mounts(&fs::read_to_string("/proc/self/mountinfo")?, &home) {
        println!("  {access}  ~/{path}");
    }
    Ok(0)
}

fn owned(name: &str) -> bool {
    let bus = "org.freedesktop.DBus";
    let call = [
        "--user",
        "call",
        bus,
        "/org/freedesktop/DBus",
        bus,
        "NameHasOwner",
        "s",
        name,
    ];
    Command::new("busctl")
        .args(call)
        .output()
        .is_ok_and(|out| out.stdout.starts_with(b"b true"))
}

fn mounts(mountinfo: &str, home: &Path) -> Vec<(String, &'static str)> {
    let mut found = vec![];
    for line in mountinfo.lines() {
        let mut fields = line.split(' ').skip(4);
        let (Some(path), Some(options)) = (fields.next(), fields.next()) else {
            continue;
        };
        let path = path.replace("\\040", " ");
        if let Ok(path) = Path::new(&path).strip_prefix(home)
            && path != Path::new("")
        {
            let access = if options.split(',').any(|o| o == "ro") {
                "read "
            } else {
                "write"
            };
            found.push((path.display().to_string(), access));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    #[test]
    fn mounts_in_home() {
        let info = "1 2 0:1 / / ro - x\n1 2 0:1 / /home/me rw - x\n1 2 0:1 / /home/me/My\\040Files ro,nosuid - x\n1 2 0:1 / /home/me/b rw - x";
        let found = super::mounts(info, "/home/me".as_ref());
        assert_eq!(found, [("My Files".into(), "read "), ("b".into(), "write")]);
    }
}
