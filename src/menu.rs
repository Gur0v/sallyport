use crate::config::{self, App};
use crate::{At, DIM, GREEN, Result, YELLOW, color, error};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::{env, fs};

/// Followed by APP:FILE, so copies that someone made aren't mistaken for ours.
const MARK: &str = "X-Sallyport=";

pub fn sync() -> Result<u8> {
    let program = env::current_exe()?
        .into_os_string()
        .into_string()
        .map_err(|_| "path isn't UTF-8")?;
    let menu = config::data()?.join("applications");
    let changes = update(&config::dir()?, "/usr/share/applications".as_ref(), &menu, &program)?;
    for (what, name) in &changes.done {
        let paint = if *what == "removed" { YELLOW } else { GREEN };
        println!("{} {name}", color(paint, format!("{what:<8}")));
    }
    if changes.done.is_empty() && changes.failed.is_empty() {
        println!("{}", color(DIM, "The menu is up to date."));
    }
    for (name, e) in &changes.failed {
        error(format!("skipped {name}: {e}"));
    }
    Ok(!changes.failed.is_empty() as u8)
}

#[derive(Default)]
struct Changes {
    done: Vec<(&'static str, String)>,
    failed: BTreeMap<String, String>,
}

fn update(configs: &Path, system: &Path, menu: &Path, program: &str) -> Result<Changes> {
    fs::create_dir_all(menu).at(menu)?;
    let mut changes = Changes::default();
    let mut names = vec![];
    match fs::read_dir(configs) {
        Ok(files) => {
            for file in files {
                let path = file?.path();
                if path.extension().is_some_and(|e| e == "toml")
                    && let Some(name) = path.file_stem()
                {
                    names.push(name.to_string_lossy().into_owned());
                }
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e).at(configs),
    }
    names.sort();

    let mut wanted = vec![];
    for name in names {
        let entry = config::load_from(configs, &name).and_then(|app| entry(&name, &app, system, menu, program));
        match entry {
            Ok(Some((path, text))) => {
                let old = fs::read_to_string(&path).ok();
                if old.as_ref() != Some(&text) {
                    fs::write(&path, text).at(&path)?;
                    changes
                        .done
                        .push((if old.is_some() { "updated" } else { "added" }, name));
                }
                wanted.push(path);
            }
            Ok(None) => {}
            Err(e) => {
                changes.failed.insert(name, e.to_string());
            }
        }
    }
    for file in fs::read_dir(menu).at(menu)? {
        let path = file?.path();
        if let Some(owner) = owner(&path)
            && !wanted.contains(&path)
            // It still works, or at least says what's wrong.
            && !changes.failed.contains_key(&owner)
        {
            fs::remove_file(&path).at(&path)?;
            changes.done.push(("removed", owner));
        }
    }
    Ok(changes)
}

fn entry(name: &str, app: &App, system: &Path, menu: &Path, program: &str) -> Result<Option<(PathBuf, String)>> {
    let Some(desktop) = &app.desktop else {
        return Ok(None);
    };
    let file = format!("{desktop}.desktop");
    let original = system.join(&file);
    let text = fs::read_to_string(&original).at(&original)?;
    let target = menu.join(&file);
    if target.exists() && owner(&target).is_none() {
        return Err(format!("{} wasn't made by sallyport, move it away first", target.display()).into());
    }
    let text = rewrite(
        &text,
        &app.command[0],
        &format!("\"{program}\" run {name}"),
        &format!("{MARK}{name}:{file}"),
    );
    Ok(Some((target, text.map_err(|e| format!("{file}: {e}"))?)))
}

/// The app this entry belongs to, if sallyport made it.
fn owner(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let mark = text.lines().find_map(|line| line.strip_prefix(MARK))?;
    // Version 0.1 only wrote "true".
    let (app, file) = mark
        .split_once(':')
        .unwrap_or((path.file_stem()?.to_str()?, path.file_name()?.to_str()?));
    (path.file_name()? == file).then(|| app.into())
}

/// Puts `run` in place of the program and keeps its arguments.
fn rewrite(text: &str, program: &str, run: &str, mark: &str) -> Result<String> {
    let mut out = String::new();
    let mut found = false;
    for line in text.lines() {
        let (key, value) = line
            .split_once('=')
            .map_or(("", ""), |(key, value)| (key.trim(), value.trim()));
        if key == "Exec" {
            // Some entries set variables first, like "env A=1 app".
            let mut command = value;
            if let Some(mut words) = value.strip_prefix("env ") {
                while let Some((word, rest)) = words.split_once(' ')
                    && word.contains('=')
                {
                    words = rest;
                }
                command = words;
            }
            let env = &value[..value.len() - command.len()];
            let (first, rest) = match command.strip_prefix('"') {
                Some(quoted) => quoted.split_once('"').ok_or("unclosed quote in Exec")?,
                None => command.split_at(command.find(' ').unwrap_or(command.len())),
            };
            if Path::new(first).file_name() != Path::new(program).file_name() {
                return Err(format!("it starts {first}, not {program}").into());
            }
            out += &format!("Exec={env}{run}{rest}\n");
            found = true;
        } else if key != "DBusActivatable" {
            // D-Bus would start the app without the sandbox.
            out += &format!("{line}\n");
            if line == "[Desktop Entry]" {
                out += &format!("{mark}\n");
            }
        }
    }
    if !found {
        return Err("it has no Exec line".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_lines() {
        let entry = "[Desktop Entry]\nName=A\nDBusActivatable=true\nExec=\"/opt/A B/app\" %U\n[Desktop Action x]\nExec = app --new\n";
        let expected = "[Desktop Entry]\nM\nName=A\nExec=S run a %U\n[Desktop Action x]\nExec=S run a --new\n";
        assert_eq!(rewrite(entry, "/opt/A B/app", "S run a", "M").unwrap(), expected);
        assert_eq!(
            rewrite("Exec=env A=1 B=2 app -- %U", "/usr/bin/app", "S", "M").unwrap(),
            "Exec=env A=1 B=2 S -- %U\n"
        );
        assert!(rewrite("Exec=env A=1 other", "/usr/bin/app", "S", "M").is_err());
        assert!(rewrite("[Desktop Entry]\nName=A", "/usr/bin/app", "S", "M").is_err());
    }

    #[test]
    fn one_bad_config_only_affects_its_app() {
        let dir = env::temp_dir().join(format!("sallyport-menu-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let [configs, system, menu] = ["c", "s", "m"].map(|name| dir.join(name));
        fs::create_dir_all(&configs).unwrap();
        fs::create_dir_all(&system).unwrap();
        for name in ["a", "b"] {
            let config = format!("command = ['/usr/bin/{name}']\ndesktop = '{name}'");
            fs::write(configs.join(name).with_extension("toml"), config).unwrap();
            let entry = format!("[Desktop Entry]\nExec={name} %U\n");
            fs::write(system.join(name).with_extension("desktop"), entry).unwrap();
        }
        let update = || update(&configs, &system, &menu, "sallyport").unwrap();

        assert_eq!(update().done, [("added", "a".into()), ("added", "b".into())]);
        assert!(update().done.is_empty());

        // a breaks, b goes away, and someone copied a's entry.
        fs::write(configs.join("a.toml"), "command = []").unwrap();
        fs::remove_file(configs.join("b.toml")).unwrap();
        fs::copy(menu.join("a.desktop"), menu.join("mine.desktop")).unwrap();
        let changes = update();
        assert_eq!(changes.done, [("removed", "b".into())]);
        assert!(changes.failed.contains_key("a"));
        assert!(menu.join("a.desktop").exists() && menu.join("mine.desktop").exists());

        fs::remove_dir_all(&configs).unwrap();
        assert_eq!(update().done, [("removed", "a".into())]);
        fs::remove_dir_all(dir).unwrap();
    }
}
