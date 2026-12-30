use crate::{Result, config};
use std::path::Path;
use std::{env, fs};

const MARK: &str = "X-Sallyport=true";

pub fn sync() -> Result<u8> {
    let program = env::current_exe()?
        .into_os_string()
        .into_string()
        .map_err(|_| "path is not UTF-8")?;
    let menu = config::data()?.join("applications");
    fs::create_dir_all(&menu)?;

    let mut entries = vec![];
    for file in fs::read_dir(config::dir()?)? {
        let path = file?.path();
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if path.extension().is_none_or(|e| e != "toml") {
            continue;
        }
        let app = config::load(name)?;
        let Some(desktop) = app.desktop else { continue };
        let file = format!("{desktop}.desktop");
        let original = Path::new("/usr/share/applications").join(&file);
        let text = fs::read_to_string(&original).map_err(|e| format!("{}: {e}", original.display()))?;
        let target = menu.join(&file);
        if target.exists() && !ours(&target) {
            return Err(format!("{} wasn't written by sallyport, move it away first", target.display()).into());
        }
        let run = format!("\"{program}\" run {name}");
        entries.push((
            target,
            rewrite(&text, &app.command[0], &run).map_err(|e| format!("{file}: {e}"))?,
        ));
    }

    // Nothing is touched until every app turned out fine.
    for file in fs::read_dir(&menu)? {
        let path = file?.path();
        if ours(&path) && !entries.iter().any(|(target, _)| *target == path) {
            fs::remove_file(&path)?;
            println!("removed {}", path.display());
        }
    }
    for (target, text) in entries {
        fs::write(&target, text)?;
        println!("wrote {}", target.display());
    }
    Ok(0)
}

fn ours(path: &Path) -> bool {
    fs::read_to_string(path).is_ok_and(|text| text.lines().any(|line| line == MARK))
}

/// Puts `run` in place of the program and keeps its arguments.
fn rewrite(text: &str, program: &str, run: &str) -> Result<String> {
    let mut out = String::new();
    for line in text.lines() {
        if let Some(exec) = line.strip_prefix("Exec=") {
            let (first, rest) = match exec.strip_prefix('"') {
                Some(quoted) => quoted.split_once('"').ok_or("unclosed quote in Exec")?,
                None => exec.split_at(exec.find(' ').unwrap_or(exec.len())),
            };
            if Path::new(first).file_name() != Path::new(program).file_name() {
                return Err(format!("it starts {first}, not {program}").into());
            }
            out += &format!("Exec={run}{rest}\n");
        } else if !line.starts_with("DBusActivatable=") {
            // D-Bus would start the app without the sandbox.
            out += &format!("{line}\n");
            if line == "[Desktop Entry]" {
                out += &format!("{MARK}\n");
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::rewrite;

    #[test]
    fn exec_lines() {
        let entry = "[Desktop Entry]\nName=A\nDBusActivatable=true\nExec=\"/opt/A B/app\" %U\n[Desktop Action x]\nExec=app --new\n";
        let expected =
            "[Desktop Entry]\nX-Sallyport=true\nName=A\nExec=S run a %U\n[Desktop Action x]\nExec=S run a --new\n";
        assert_eq!(rewrite(entry, "/opt/A B/app", "S run a").unwrap(), expected);
        assert!(rewrite("Exec=env A=1 app", "/usr/bin/app", "S").is_err());
    }
}
