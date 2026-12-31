//! The desktop program without a screen, one per project in use, for the plugins' windows in the browser.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::jobs::{kill_all, Jobs};

const SOURCE: &str = include_str!("../engine/ppg_web_desk.py");
/// One answer: the first one opens the program with every plugin.
const ANSWER: Duration = Duration::from_secs(180);
/// A program nobody has touched for this long is closed.
const IDLE: Duration = Duration::from_secs(20 * 60);
const LOOK: Duration = Duration::from_secs(5);
/// Each takes some hundreds of MB.
const OPEN: usize = 3;

struct Session {
    child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
}

struct Open {
    session: Arc<tokio::sync::Mutex<Option<Session>>>,
    used: Instant,
    busy: bool,
    project: PathBuf,
}

pub struct Desks {
    python: String,
    script: PathBuf,
    plugins: PathBuf,
    data: PathBuf,
    jobs: Arc<Jobs>,
    open: Mutex<HashMap<String, Open>>,
}

impl Desks {
    pub fn new(python: String, script: Option<PathBuf>, plugins: PathBuf, data: &Path, jobs: Arc<Jobs>) -> std::io::Result<Arc<Desks>> {
        let script = match script {
            Some(path) => path,
            None => {
                std::fs::create_dir_all(data)?;
                let path = data.join("desk.py");
                std::fs::write(&path, SOURCE)?;
                path
            }
        };
        let desks = Arc::new(Desks { python, script, plugins, data: data.join("desk"), jobs, open: Mutex::default() });
        let watched = Arc::downgrade(&desks);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(LOOK).await;
                let Some(desks) = watched.upgrade() else { break };
                // a plugin left computing with its window closed: asked until it is over, or the project stays held
                let working: Vec<(String, PathBuf)> = desks.lock().iter().filter(|(_, o)| o.busy && o.used.elapsed() >= LOOK).map(|(s, o)| (s.clone(), o.project.clone())).collect();
                for (slug, project) in working {
                    desks.ask(&slug, project, &serde_json::json!({"op": "show"})).await;
                }
                let idle: Vec<String> = desks.lock().iter().filter(|(_, o)| !o.busy && o.used.elapsed() > IDLE).map(|(s, _)| s.clone()).collect();
                for slug in idle {
                    desks.close(&slug).await;
                }
            }
        });
        Ok(desks)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Open>> {
        self.open.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn start(&self, slug: &str, project: &Path) -> Option<Session> {
        let mut command = Command::new(&self.python);
        command.arg(&self.script).arg(project).arg("--plugins").arg(&self.plugins).arg("--data").arg(self.data.join(slug));
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command.spawn().map_err(|e| eprintln!("desk: {e}")).ok()?;
        let (stdin, stdout) = (child.stdin.take()?, child.stdout.take()?);
        Some(Session { child, stdin, lines: BufReader::new(stdout).lines() })
    }

    /// Do one thing in the project's program (started if need be); None when it did not answer.
    pub async fn ask(&self, slug: &str, project: PathBuf, request: &Value) -> Option<Value> {
        let oldest = {
            let open = self.lock();
            (!open.contains_key(slug) && open.len() >= OPEN)
                .then(|| open.iter().filter(|(_, o)| !o.busy).min_by_key(|(_, o)| o.used).map(|(s, _)| s.clone()))
        };
        match oldest {
            Some(Some(slug)) => self.close(&slug).await,
            Some(None) => return None, // every one of them is computing
            None => {}
        }
        let session = {
            let mut open = self.lock();
            let entry = open.entry(slug.into()).or_insert_with(|| Open { session: Default::default(), used: Instant::now(), busy: false, project: project.clone() });
            entry.used = Instant::now();
            entry.session.clone()
        };
        let mut held = session.lock().await;
        if held.is_none() {
            *held = self.start(slug, &project);
        }
        // held while it works on it, and after as long as the program says it is computing
        self.jobs.hold(slug, true);
        let answer = match held.as_mut() {
            Some(s) => exchange(s, request).await,
            None => None,
        };
        let busy = answer.as_ref().is_some_and(|a| a["busy"] == true);
        self.jobs.hold(slug, busy);
        self.jobs.changed(slug);
        if answer.is_none() {
            if let Some(mut s) = held.take() {
                kill_all(&mut s.child);
            }
        }
        if let Some(entry) = self.lock().get_mut(slug) {
            entry.busy = busy;
            entry.used = Instant::now();
        }
        answer
    }

    pub async fn close(&self, slug: &str) {
        let Some(open) = self.lock().remove(slug) else { return };
        if let Some(mut s) = open.session.lock().await.take() {
            kill_all(&mut s.child);
            let _ = s.child.wait().await;
        }
        self.jobs.hold(slug, false);
    }
}

async fn exchange(session: &mut Session, request: &Value) -> Option<Value> {
    let line = format!("{request}\n");
    let talk = async {
        session.stdin.write_all(line.as_bytes()).await.ok()?;
        serde_json::from_str(&session.lines.next_line().await.ok()??).ok()
    };
    tokio::time::timeout(ANSWER, talk).await.ok()?
}
