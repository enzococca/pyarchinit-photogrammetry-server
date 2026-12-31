//! "Start when I sign in": the small file, or registry value, each system reads for that. Written only when the
//! set-up is asked to, removed when it is asked not to.
use std::path::{Path, PathBuf};
use std::process::Command;

pub const NAME: &str = "org.pyarchinit.ppg-server";

fn xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// macOS: a launch agent.
pub fn agent(program: &str, data: &str) -> String {
    let arguments: String = [program, "--data", data, "--no-browser", "serve-configured"].iter().map(|a| format!("<string>{}</string>", xml(a))).collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict><key>Label</key><string>{NAME}</string><key>ProgramArguments</key><array>{arguments}</array><key>RunAtLoad</key><true/></dict></plist>\n"
    )
}

/// Linux: a unit of the user's systemd.
pub fn unit(program: &str, data: &str) -> String {
    // inside double quotes systemd reads backslashes, quotes, % and $
    let quoted = |a: &str| format!("\"{}\"", a.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%").replace('$', "$$"));
    format!(
        "[Unit]\nDescription=PPG web\n\n[Service]\nExecStart={} --data {} --no-browser serve-configured\nRestart=on-failure\n\n[Install]\nWantedBy=default.target\n",
        quoted(program),
        quoted(data)
    )
}

/// Windows: the line kept under the user's Run key.
pub fn line(program: &str, data: &str) -> String {
    format!("\"{program}\" --data \"{}\" --no-browser serve-configured", data.trim_end_matches('\\'))
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

fn put(path: &Path, content: Option<String>) -> std::io::Result<()> {
    match content {
        Some(content) => {
            std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
            std::fs::write(path, content)
        }
        None => match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

/// Turn starting at sign-in on or off, for the program that is running and the data folder `data`.
pub fn set(data: &Path, on: bool) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let program = program.display().to_string();
    // a Mac program opened from where it was downloaded runs from a temporary copy
    if on && program.contains("/AppTranslocation/") {
        return Err("move PPG Server to Applications first, then set it up again".into());
    }
    let data = data.canonicalize().map_err(|e| e.to_string())?.display().to_string();
    let fail = |e: std::io::Error| e.to_string();
    if cfg!(target_os = "macos") {
        put(&home().join("Library/LaunchAgents").join(format!("{NAME}.plist")), on.then(|| agent(&program, &data))).map_err(fail)
    } else if cfg!(windows) {
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        let mut reg = Command::new("reg");
        if on {
            reg.args(["add", key, "/v", "PPG web", "/f", "/t", "REG_SZ", "/d"]).arg(line(&program, &data));
        } else {
            reg.args(["delete", key, "/v", "PPG web", "/f"]);
        }
        let done = reg.output().map_err(fail)?;
        (done.status.success() || !on).then_some(()).ok_or_else(|| "the registry was not written".into())
    } else {
        let units = home().join(".config/systemd/user");
        put(&units.join("ppg-server.service"), on.then(|| unit(&program, &data))).map_err(fail)?;
        #[cfg(unix)]
        {
            let wanted = units.join("default.target.wants");
            let link = wanted.join("ppg-server.service");
            let _ = std::fs::remove_file(&link);
            if on {
                std::fs::create_dir_all(&wanted).map_err(fail)?;
                std::os::unix::fs::symlink("../ppg-server.service", link).map_err(fail)?;
            }
        }
        Ok(())
    }
}
