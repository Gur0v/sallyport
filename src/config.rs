use crate::{At, Result, activity};
use std::path::{Component, Path, PathBuf};
use std::{env, fs};
use toml::{Table, Value, toml};

/// Where the sandbox sees this program, so `check` can test from inside.
pub const INSIDE: &str = "/run/sallyport";

/// What the app does with Discord activities, such as the song that's playing.
#[derive(serde::Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Activity {
    Send,
    Receive,
}

#[derive(serde::Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Network {
    /// The same network as everything else, which includes programs on localhost.
    #[default]
    Host,
    /// Internet access from a network of its own.
    Private,
    None,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct App {
    /// Program and the options it always gets.
    pub command: Vec<String>,
    /// Name of the menu entry in /usr/share/applications.
    pub desktop: Option<String>,
    /// Paths in the home folder the app can change.
    #[serde(default)]
    pub share: Vec<String>,
    /// Paths in the home folder the app can only read.
    #[serde(default)]
    pub read: Vec<String>,
    /// D-Bus names the app may own.
    #[serde(default)]
    pub own: Vec<String>,
    #[serde(default)]
    pub wallet: bool,
    pub activity: Option<Activity>,
    #[serde(default)]
    pub network: Network,
    #[serde(default)]
    pub x11: bool,
    #[serde(default)]
    pub skip_vpn: bool,
    /// Tells the app about clicks on notifications, including those of other apps.
    #[serde(default = "yes")]
    pub notification_clicks: bool,
    /// Extra bubblejail services.
    #[serde(default)]
    pub bubblejail: Table,
}

fn yes() -> bool {
    true
}

pub fn home() -> Result<PathBuf> {
    Ok(env::home_dir().ok_or("no home folder")?)
}

/// The path as people write it.
pub fn short(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

fn xdg(var: &str, default: &str) -> Result<PathBuf> {
    match env::var_os(var).map(PathBuf::from) {
        Some(dir) if dir.is_absolute() => Ok(dir),
        _ => Ok(home()?.join(default)),
    }
}

pub fn dir() -> Result<PathBuf> {
    Ok(xdg("XDG_CONFIG_HOME", ".config")?.join("sallyport"))
}

pub fn data() -> Result<PathBuf> {
    xdg("XDG_DATA_HOME", ".local/share")
}

pub fn runtime() -> Result<PathBuf> {
    Ok(env::var_os("XDG_RUNTIME_DIR")
        .ok_or("XDG_RUNTIME_DIR is not set")?
        .into())
}

/// The name ends up in paths and in Exec lines.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
}

pub fn load(name: &str) -> Result<App> {
    load_from(&dir()?, name)
}

pub fn load_from(dir: &Path, name: &str) -> Result<App> {
    if !valid_name(name) {
        return Err(format!("\"{name}\" isn't a valid app name, use letters, digits, - and _").into());
    }
    let path = dir.join(name).with_extension("toml");
    parse(&fs::read_to_string(&path).at(&path)?).map_err(|e| format!("{}: {e}", path.display()).into())
}

fn parse(text: &str) -> Result<App> {
    let app: App = toml::from_str(text)?;
    if app.command.is_empty() {
        return Err("command is empty".into());
    }
    for path in app.share.iter().chain(&app.read) {
        let mut parts = Path::new(path).components().peekable();
        if parts.peek().is_none() || !parts.all(|part| matches!(part, Component::Normal(_))) {
            return Err(format!("\"{path}\" has to be a path inside the home folder").into());
        }
    }
    if app.desktop.as_ref().is_some_and(|desktop| desktop.contains('/')) {
        return Err("desktop is a name, not a path".into());
    }
    // Set twice, one of them could undo what the other one restricts.
    for (service, option) in [
        ("network", "network"),
        ("pasta_network", "network"),
        ("slirp4netns", "network"),
        ("wayland", "x11"),
        ("x11", "x11"),
    ] {
        if app.bubblejail.contains_key(service) {
            return Err(format!("use the {option} option instead of [bubblejail.{service}]").into());
        }
    }
    Ok(app)
}

impl App {
    pub fn services(&self, home: &Path, runtime: &Path, exe: &Path) -> Result<Table> {
        let mut services = toml! {
            [direct_rendering]
            [notify]
            [pulse_audio]
            [systray]
            [xdg_desktop_portal]
            add_flatpak_info = true
            file_chooser = true
            global_shortcuts = true
            inhibit = true
            notification = true
            open_uri = true
            screen_cast = true
            settings = true
        };
        let text = |path: PathBuf| {
            path.into_os_string()
                .into_string()
                .map_err(|p| format!("{p:?} is not UTF-8"))
        };
        let paths = |list: &[String]| {
            // A path that doesn't exist would stop bwrap from starting.
            let paths = list.iter().map(|p| home.join(p)).filter(|p| p.exists());
            paths.map(text).collect::<std::result::Result<Vec<_>, _>>()
        };

        let mut dbus: Vec<String> = [
            // xdg-open and gdbus look at the portal before they call it.
            "Desktop=org.freedesktop.DBus.Introspectable.Introspect@/org/freedesktop/portal/desktop",
            // GLib asks for a proxy before every connection, and gives up without an answer.
            "Desktop=org.freedesktop.portal.ProxyResolver.*@/org/freedesktop/portal/desktop",
            // Without these an app can block sleep or share the screen, but never stop doing it.
            "Desktop=org.freedesktop.portal.Request.Close@/org/freedesktop/portal/desktop/request/*",
            "Desktop=org.freedesktop.portal.Session.Close@/org/freedesktop/portal/desktop/session/*",
            // Dropped files arrive through this one.
            "Documents=org.freedesktop.portal.FileTransfer.*@/org/freedesktop/portal/documents",
            "Documents=org.freedesktop.DBus.Properties.*@/org/freedesktop/portal/documents",
            "Documents=org.freedesktop.DBus.Introspectable.Introspect@/org/freedesktop/portal/documents",
        ]
        .map(|rule| format!("--call=org.freedesktop.portal.{rule}"))
        .into();
        // Clicks on a notification come back as signals, which bubblejail doesn't let in.
        if self.notification_clicks {
            dbus.extend(
                [
                    // Every app gets these for all notifications, so leave out NotificationReplied with its text.
                    "org.freedesktop.Notifications=org.freedesktop.Notifications.ActionInvoked@/org/freedesktop/Notifications",
                    "org.freedesktop.Notifications=org.freedesktop.Notifications.ActivationToken@/org/freedesktop/Notifications",
                    "org.freedesktop.Notifications=org.freedesktop.Notifications.NotificationClosed@/org/freedesktop/Notifications",
                    "org.freedesktop.portal.Desktop=org.freedesktop.portal.Notification.ActionInvoked@/org/freedesktop/portal/desktop",
                ]
                .map(|rule| format!("--broadcast={rule}")),
            );
        }
        dbus.extend(self.own.iter().map(|name| format!("--own={name}")));
        if self.wallet {
            dbus.extend(["org.freedesktop.secrets", "org.kde.kwalletd6"].map(|name| format!("--talk={name}")));
        }

        // xdg-open only asks the portal if this file exists, any file will do. Discord can't have /.flatpak-info.
        let marker = text(runtime.join("flatpak-info"))?;
        let exe = text(exe.into())?;
        let mut bwrap = ["--ro-bind", &exe, INSIDE, "--symlink", INSIDE, &marker]
            .map(String::from)
            .to_vec();
        // GLib reads bubblejail's empty /.flatpak-info as "no network", so have it look for itself.
        bwrap.extend(["--setenv", "GIO_USE_NETWORK_MONITOR", "netlink"].map(String::from));
        if let Some(activity) = &self.activity {
            let bind = if *activity == Activity::Receive {
                "--bind"
            } else {
                "--ro-bind"
            };
            let dir = text(activity::dir(runtime))?;
            bwrap.extend([bind.into(), dir.clone(), dir]);
        }

        let mut add = |service: &str, options: Vec<(&str, Vec<String>)>| {
            let options = options.into_iter().map(|(key, list)| (key.into(), list.into()));
            services.insert(service.into(), Table::from_iter(options).into());
        };
        add(if self.x11 { "x11" } else { "wayland" }, vec![]);
        match self.network {
            Network::Host => add("network", vec![]),
            Network::Private => add("slirp4netns", vec![]),
            Network::None => {}
        }
        // bubblejail sorts these, so a folder can have other access than the one around it.
        add(
            "root_share",
            vec![("paths", paths(&self.share)?), ("read_only_paths", paths(&self.read)?)],
        );
        add(
            "debug",
            vec![("raw_bwrap_args", bwrap), ("raw_dbus_session_args", dbus)],
        );
        merge(&mut services, self.bubblejail.clone());
        services.retain(|_, service| service.as_bool() != Some(false));
        Ok(services)
    }
}

/// Tables are merged, lists are joined, anything else is replaced.
fn merge(into: &mut Table, from: Table) {
    for (key, value) in from {
        match (into.get_mut(&key), value) {
            (Some(Value::Table(old)), Value::Table(new)) => merge(old, new),
            (Some(Value::Array(old)), Value::Array(new)) => old.extend(new),
            (_, value) => {
                into.insert(key, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn services(text: &str) -> Table {
        parse(text)
            .unwrap()
            .services("/home/me".as_ref(), "/run/user/1".as_ref(), "/bin/sallyport".as_ref())
            .unwrap()
    }

    #[test]
    fn closed_by_default() {
        let s = services("command = ['x']");
        for service in ["x11", "joystick", "v4l", "pipewire"] {
            assert!(!s.contains_key(service), "{service}");
        }
        assert!(s.contains_key("wayland") && s.contains_key("network"));
        assert!(!s["debug"].to_string().contains("--talk"));
    }

    #[test]
    fn options() {
        let s = services("command = ['x']\nx11 = true\nnetwork = 'none'\nwallet = true\nown = ['a.b']");
        assert!(s.contains_key("x11") && !s.contains_key("wayland") && !s.contains_key("network"));
        assert!(s["debug"].to_string().contains("--talk=org.freedesktop.secrets"));
        assert!(s["debug"].to_string().contains("--talk=org.kde.kwalletd6"));
        assert!(s["debug"].to_string().contains("--own=a.b"));
        let s = services("command = ['x']\nnetwork = 'private'");
        assert!(s.contains_key("slirp4netns") && !s.contains_key("network"));
    }

    #[test]
    fn replies_to_notifications_stay_private() {
        let rules = services("command = ['x']")["debug"]["raw_dbus_session_args"].to_string();
        assert!(!rules.contains("Notifications=*") && !rules.contains("Replied"));
    }

    #[test]
    fn notification_clicks_can_be_turned_off() {
        let dbus = |text| services(text)["debug"]["raw_dbus_session_args"].to_string();
        assert!(dbus("command = ['x']").contains("--broadcast=org.freedesktop.portal.Desktop"));
        assert!(!dbus("command = ['x']\nnotification_clicks = false").contains("--broadcast"));
    }

    #[test]
    fn only_discord_can_change_the_activity_folder() {
        let bwrap = |text| services(text)["debug"]["raw_bwrap_args"].to_string();
        assert!(!bwrap("command = ['x']").contains("Discord"));
        let dir = "\"/run/user/1/app/com.discordapp.Discord\"";
        assert!(bwrap("command = ['x']\nactivity = 'send'").contains(&format!("\"--ro-bind\", {dir}, {dir}")));
        assert!(bwrap("command = ['x']\nactivity = 'receive'").contains(&format!("\"--bind\", {dir}, {dir}")));
    }

    #[test]
    fn extra_services_keep_the_defaults() {
        let s = services("command = ['x']\n[bubblejail.v4l]\n[bubblejail.debug]\nraw_bwrap_args = ['--a']");
        assert!(s.contains_key("v4l"));
        let args = s["debug"]["raw_bwrap_args"].as_array().unwrap();
        assert!(args.len() > 1 && args.last().unwrap().as_str() == Some("--a"));
        assert!(s.contains_key("systray"));
        assert!(!services("command = ['x']\n[bubblejail]\nsystray = false").contains_key("systray"));
    }

    #[test]
    fn refuses_bad_files() {
        for bad in [
            "command = []",
            "command = ['x']\nwalet = true",
            "command = ['x']\nshare = ['']",
            "command = ['x']\nshare = ['.']",
            "command = ['x']\nshare = ['../other']",
            "command = ['x']\nread = ['/etc']",
            "command = ['x']\ndesktop = '../x'",
            "command = ['x']\nx11 = true\n[bubblejail.wayland]",
            "command = ['x']\nnetwork = 'none'\n[bubblejail.network]",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(!valid_name("../x") && !valid_name("a b") && !valid_name("-x") && valid_name("mpv"));
    }
}
