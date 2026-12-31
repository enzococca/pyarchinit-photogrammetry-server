//! The server started as it was set up: on this computer, on the network with its own certificate, on a domain
//! with a certificate of Let's Encrypt, or behind a proxy.
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use ppg_server::setup::{self, Settings, Wizard};
use ppg_server::store::Store;
use ppg_server::web::{app, Config};

type Done = Result<(), Box<dyn std::error::Error>>;

/// Started from the Mac application with no terminal to speak in: open one and start again there.
pub fn reopen_in_terminal() -> bool {
    use std::io::IsTerminal;
    if !cfg!(target_os = "macos") || std::io::stdin().is_terminal() {
        return false;
    }
    let Ok(program) = std::env::current_exe() else { return false };
    program.display().to_string().contains(".app/Contents/MacOS/")
        && std::process::Command::new("open").args(["-a", "Terminal"]).arg(program).status().is_ok_and(|s| s.success())
}

pub async fn start(data: PathBuf, store: Store, again: bool, browser: bool) -> Done {
    // already running: a second double click only shows it
    if let Some(running) = Settings::load(&data).filter(|_| !again) {
        if std::net::TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, running.port)), Duration::from_millis(500)).is_ok() {
            println!("PPG web is already running: {}", running.address());
            if browser {
                setup::open_browser(&running.address());
            }
            return Ok(());
        }
    }
    let store = Arc::new(store);
    let settings = match Settings::load(&data).filter(|_| !again) {
        Some(settings) => settings,
        None => ask(&data, store.clone(), browser).await?,
    };
    serve(data, store, settings, browser).await
}

/// The guided page, on this computer only, until the answers are written.
async fn ask(data: &Path, store: Arc<Store>, browser: bool) -> Result<Settings, Box<dyn std::error::Error>> {
    let (wizard, mut over) = Wizard::new(data.to_path_buf(), setup::code(), store);
    let mut port = 8090u16;
    let listener = loop {
        match tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
            Ok(listener) => break listener,
            Err(_) if port < 8110 => port += 1,
            Err(e) => return Err(e.into()),
        }
    };
    let address = format!("http://127.0.0.1:{port}/setup?t={}", wizard.code);
    println!("Set up PPG web in the browser:\n\n    {address}\n\nOn a server without a screen, first from your computer: ssh -L {port}:127.0.0.1:{port} you@server");
    if browser {
        setup::open_browser(&address);
    }
    let mut stop = over.clone();
    let serving = tokio::spawn(async move {
        axum::serve(listener, setup::routes(wizard))
            .with_graceful_shutdown(async move {
                let _ = stop.wait_for(Option::is_some).await;
                // time for the page to show what became of it
                tokio::time::sleep(Duration::from_secs(8)).await;
            })
            .await
    });
    tokio::select! {
        ended = serving => ended??,
        _ = tokio::signal::ctrl_c() => return Err("the set-up was given up".into()),
    }
    let settings = over.borrow_and_update().clone();
    settings.ok_or_else(|| "the set-up did not finish".into())
}

/// A certificate of this machine's own, made once and kept.
fn own_certificate(data: &Path) -> Result<(PathBuf, PathBuf), Box<dyn std::error::Error>> {
    let folder = data.join("tls");
    let (certificate, key) = (folder.join("cert.pem"), folder.join("key.pem"));
    if !certificate.is_file() || !key.is_file() {
        std::fs::create_dir_all(&folder)?;
        let names = vec!["localhost".to_string(), "127.0.0.1".to_string(), setup::local_address().to_string()];
        let made = rcgen::generate_simple_self_signed(names)?;
        std::fs::write(&certificate, made.cert.pem())?;
        std::fs::write(&key, made.key_pair.serialize_pem())?;
    }
    Ok((certificate, key))
}

async fn serve(data: PathBuf, store: Arc<Store>, settings: Settings, browser: bool) -> Done {
    let desktop_args = [(settings.console, "--console"), (settings.assistant, "--assistant")].iter().filter(|(on, _)| *on).map(|(_, a)| a.to_string()).collect();
    let router: Router = app(store, Config {
        data: data.clone(),
        secure_cookies: settings.access != "local",
        python: settings.python.clone(),
        engine: None,
        plugin_commands: settings.plugin_commands,
        assistant: None,
        import_folder: settings.import_folder.clone(),
        desktop_panes: settings.plugins.clone(),
        desktop_args,
    });
    let listen = settings.listen();
    let address = settings.address();
    println!("PPG web: {address}\nLeave this program running. To change the set-up: ppg-server setup");
    if browser && matches!(settings.access.as_str(), "local" | "network") {
        setup::open_browser(&address);
    }
    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    let handle = axum_server::Handle::new();
    let stopping = handle.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        stopping.graceful_shutdown(Some(Duration::from_secs(5)));
    });
    // HTTP/1.1 only: the Host header the server checks requests against is then always there
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    match settings.access.as_str() {
        "network" => {
            let (certificate, key) = own_certificate(&data)?;
            let config = axum_server::tls_rustls::RustlsConfig::from_pem_file(certificate, key).await?;
            let mut inner = (*config.get_inner()).clone();
            inner.alpn_protocols = vec![b"http/1.1".to_vec()];
            config.reload_from_config(Arc::new(inner));
            axum_server::bind_rustls(listen, config).handle(handle).serve(service).await?;
        }
        "domain" => {
            let mut acme = rustls_acme::AcmeConfig::new([settings.domain.clone()])
                .cache(rustls_acme::caches::DirCache::new(data.join("acme")))
                .directory_lets_encrypt(true);
            if !settings.email.is_empty() {
                acme = acme.contact_push(format!("mailto:{}", settings.email));
            }
            let mut state = acme.state();
            let mut inner = (*state.default_rustls_config()).clone();
            inner.alpn_protocols = vec![b"http/1.1".to_vec()];
            let acceptor = state.axum_acceptor(Arc::new(inner));
            tokio::spawn(async move {
                loop {
                    match std::future::poll_fn(|cx| futures_core::Stream::poll_next(std::pin::Pin::new(&mut state), cx)).await {
                        Some(Ok(event)) => println!("certificate: {event:?}"),
                        Some(Err(error)) => eprintln!("certificate: {error}"),
                        None => break,
                    }
                }
            });
            axum_server::bind(listen).acceptor(acceptor).handle(handle).serve(service).await?;
        }
        _ => axum_server::bind(listen).handle(handle).serve(service).await?,
    }
    Ok(())
}
