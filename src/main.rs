use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use ppg_server::setup;
use ppg_server::store::Store;
use ppg_server::web::{app, Config};

/// PPG web: the surveys of pyarchinit-photogrammetry behind a login.
mod launch;

#[derive(Parser)]
#[command(version)]
struct Args {
    /// Folder of the database and of the sites. Without a command: the user's application folder, else `data`.
    #[arg(long)]
    data: Option<PathBuf>,
    /// Do not open a browser.
    #[arg(long)]
    no_browser: bool,
    /// Without a command the server starts as it was set up, the first time through a guided page.
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Open the guided set-up again.
    Setup,
    /// Start as it was set up and do nothing else (what starting at sign-in runs).
    #[command(hide = true)]
    ServeConfigured,
    /// Create an administrator (or set their new password); the password is asked.
    Admin { name: String },
    /// Bring an existing PPG project (.ppg) into a new web project. Its files are copied into the data folder,
    /// its photos stay where they are (linked, only read).
    Import {
        /// Short name of the new web project (lower case).
        slug: String,
        /// The .ppg file.
        source: PathBuf,
        #[arg(long)]
        title: Option<String>,
        #[arg(long, default_value = if cfg!(windows) { "python" } else { "python3" })]
        python: String,
    },
    /// Start the server.
    Serve {
        #[arg(long, default_value = "127.0.0.1:8090")]
        listen: SocketAddr,
        /// Without https (a local network): the cookie is also sent in clear.
        #[arg(long)]
        insecure_cookies: bool,
        /// The Python that has pyarchinit-photogrammetry installed.
        #[arg(long, default_value = if cfg!(windows) { "python" } else { "python3" })]
        python: String,
        /// Administrators may run the plugins' commands. Their arguments name files: only for people who
        /// could use this machine anyway.
        #[arg(long)]
        plugin_commands: bool,
        /// Turn the assistant on: claude, openai or local. It reads the project and answers; the key comes from
        /// the server's environment (ANTHROPIC_API_KEY, OPENAI_API_KEY) or keychain.
        #[arg(long, value_parser = ["claude", "openai", "local"])]
        assistant: Option<String>,
        /// Administrators may import into a project the PPG, Metashape and WebODM projects found in this folder.
        #[arg(long)]
        import_folder: Option<PathBuf>,
        /// Administrators get the plugins' windows of the desktop program, with the plugins of this folder.
        /// Who uses them can do about what a person at this machine could.
        #[arg(long)]
        desktop_panes: Option<PathBuf>,
        /// With --desktop-panes: the Python console too. It runs any code as the server's user.
        #[arg(long, requires = "desktop_panes")]
        desktop_console: bool,
        /// With --desktop-panes: the assistant that acts on the project, with the keys of the server (environment
        /// or keychain), which the plugins can then read too. It can write and run scripts.
        #[arg(long, requires = "desktop_panes")]
        desktop_assistant: bool,
    },
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // the Mac application, double clicked: it goes on in a Terminal window, where it is seen and can be stopped
    if std::env::args().len() == 1 && launch::reopen_in_terminal() {
        return Ok(());
    }
    let args = Args::parse();
    let data = args.data.clone().unwrap_or_else(|| {
        if matches!(args.command, None | Some(Command::Setup | Command::ServeConfigured)) { setup::home_data() } else { "data".into() }
    });
    std::fs::create_dir_all(&data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700))?;
    }
    let store = Store::open(&data.join("ppg.db")).map_err(|e| format!("database: {e:?}"))?;
    let command = match args.command {
        Some(command) => command,
        None => return launch::start(data, store, false, !args.no_browser).await,
    };
    match command {
        Command::Setup => return launch::start(data, store, true, !args.no_browser).await,
        Command::ServeConfigured => {
            if setup::Settings::load(&data).is_none() {
                return Err("not set up yet: start ppg-server without a command first".into());
            }
            return launch::start(data, store, false, false).await;
        }
        Command::Import { slug, source, title, python } => {
            let title = title.unwrap_or_else(|| slug.clone());
            if store.project(&slug).is_none() {
                store.create_project(&slug, &title).map_err(|e| format!("{e:?}"))?;
            }
            let jobs = ppg_server::jobs::Jobs::new(python.clone(), None, &data)?;
            let done = std::process::Command::new(&python)
                .arg(jobs.script())
                .arg("import")
                .arg(data.join("work").join(&slug).join("project.ppg"))
                .arg(&source)
                .arg("--site")
                .arg(data.join("views").join(&slug))
                .arg("--title")
                .arg(&title)
                .status()?;
            if !done.success() {
                return Err("the import did not finish: see the messages above".into());
            }
            println!("project {slug} ready");
        }
        Command::Admin { name } => {
            let password = rpassword::prompt_password("Password (10 characters or more): ")?;
            if store.users().iter().any(|u| u.name == name && u.admin) {
                store.set_password(&name, &password).map_err(|e| format!("{e:?}"))?;
            } else {
                store.create_user(&name, &password, true).map_err(|e| format!("{e:?}"))?;
            }
            println!("administrator {name} ready");
        }
        Command::Serve { listen, insecure_cookies, python, plugin_commands, assistant, import_folder, desktop_panes, desktop_console, desktop_assistant } => {
            let desktop_args = [(desktop_console, "--console"), (desktop_assistant, "--assistant")].iter().filter(|(on, _)| *on).map(|(_, a)| a.to_string()).collect();
            let router = app(Arc::new(store), Config { data: data, secure_cookies: !insecure_cookies, python, engine: None, plugin_commands, assistant, import_folder, desktop_panes, desktop_args });
            let listener = tokio::net::TcpListener::bind(listen).await?;
            println!("PPG web on http://{listen}");
            if !insecure_cookies {
                println!("Sign-in works through https only: for a try without it add --insecure-cookies.");
            }
            axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
                .with_graceful_shutdown(async {
                    let _ = tokio::signal::ctrl_c().await;
                })
                .await?;
        }
    }
    Ok(())
}
