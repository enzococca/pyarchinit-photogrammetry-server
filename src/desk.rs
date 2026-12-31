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
/// One answer. A line typed in the console runs before the answer (a DEM built there takes hours): a program
/// that dies closes its pipe at once, this is only for one that hangs.
const ANSWER: Duration = Duration::from_secs(4 * 3600);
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
    /// It has a process.
    alive: bool,
    project: PathBuf,
}

pub struct Desks {
    python: String,
    script: PathBuf,
    plugins: PathBuf,
    /// The program's own panes that are on (`--console`, `--assistant`).
    extra: Vec<String>,
    data: PathBuf,
    jobs: Arc<Jobs>,
    open: Mutex<HashMap<String, Open>>,
}

impl Desks {
    pub fn new(python: String, script: Option<PathBuf>, plugins: PathBuf, extra: Vec<String>, data: &Path, jobs: Arc<Jobs>) -> std::io::Result<Arc<Desks>> {
        let script = match script {
            Some(path) => path,
            None => {
                std::fs::create_dir_all(data)?;
                let path = data.join("desk.py");
                std::fs::write(&path, SOURCE)?;
                path
            }
        };
        let desks = Arc::new(Desks { python, script, plugins, extra, data: data.join("desk"), jobs, open: Mutex::default() });
        let watched = Arc::downgrade(&desks);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(LOOK).await;
                let Some(desks) = watched.upgrade() else { break };
                // a plugin left computing with its window closed: asked until it is over, or the project stays held
                let working: Vec<(String, PathBuf)> = desks.lock().iter().filter(|(_, o)| o.busy && o.used.elapsed() >= LOOK).map(|(s, o)| (s.clone(), o.project.clone())).collect();
                for (slug, project) in working {
                    let _ = desks.ask(&slug, project, &serde_json::json!({"op": "show"})).await;
                }
                let idle: Vec<String> = desks.lock().iter().filter(|(_, o)| o.alive && !o.busy && o.used.elapsed() > IDLE).map(|(s, _)| s.clone()).collect();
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

    fn start(&self, slug: &str, project: &Path, lang: &str) -> Option<Session> {
        let mut command = Command::new(&self.python);
        command.arg(&self.script).arg(project).arg("--plugins").arg(&self.plugins).arg("--data").arg(self.data.join(slug)).args(&self.extra);
        // the program speaks the language of who opens it
        command.arg("--lang").arg(match lang { "en" => "en", "ar" => "ar", _ => "it" });
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command.spawn().map_err(|e| eprintln!("desk: {e}")).ok()?;
        let (stdin, stdout) = (child.stdin.take()?, child.stdout.take()?);
        Some(Session { child, stdin, lines: BufReader::new(stdout).lines() })
    }

    fn mark(&self, slug: &str, alive: bool, busy: bool) {
        if let Some(entry) = self.lock().get_mut(slug) {
            (entry.alive, entry.busy, entry.used) = (alive, busy, Instant::now());
        }
    }

    /// Close another program when there is no room for one more; false when every one of them is at work.
    async fn make_room(&self, slug: &str) -> bool {
        let victim = {
            let open = self.lock();
            let others: Vec<(&String, &Open)> = open.iter().filter(|(s, o)| o.alive && s.as_str() != slug).collect();
            if others.len() < OPEN {
                return true;
            }
            let mut idle: Vec<_> = others.into_iter().filter(|(_, o)| !o.busy).collect();
            idle.sort_by_key(|(_, o)| o.used);
            // one with a request on the way has its session locked
            idle.into_iter().find_map(|(s, o)| o.session.clone().try_lock_owned().ok().map(|held| (s.clone(), held)))
        };
        let Some((name, mut held)) = victim else { return false };
        self.end(&name, &mut held).await;
        true
    }

    /// Stop the program of a session, whose lock the caller has.
    async fn end(&self, slug: &str, held: &mut Option<Session>) {
        if let Some(mut s) = held.take() {
            kill_all(&mut s.child);
            let _ = s.child.wait().await;
        }
        self.mark(slug, false, false);
        self.jobs.release(slug);
    }

    /// Do one thing in the project's program (started if need be). Not to be dropped half way (a line written
    /// whose answer is not read): the server runs it in a task of its own.
    pub async fn ask(&self, slug: &str, project: PathBuf, request: &Value) -> Result<Value, Refusal> {
        let session = {
            let mut open = self.lock();
            let entry = open.entry(slug.into()).or_insert_with(|| Open { session: Default::default(), used: Instant::now(), busy: false, alive: false, project: project.clone() });
            entry.used = Instant::now();
            entry.session.clone()
        };
        let mut held = session.lock().await;
        if held.is_none() && (request["op"] == "voice" || !self.make_room(slug).await) {
            return Err(Refusal::Full);
        }
        // Jarvis's sound goes to a program already open and changes nothing by itself
        if request["op"] == "voice" {
            let Some(s) = held.as_mut() else { return Err(Refusal::Silent) };
            let Some(answer) = exchange(s, request).await else {
                self.end(slug, &mut held).await;
                return Err(Refusal::Silent);
            };
            if let Some(entry) = self.lock().get_mut(slug) {
                entry.used = Instant::now();
            }
            return Ok(answer);
        }
        // held while it works on it, and after as long as the program says it is computing
        if !self.jobs.hold(slug) {
            return Err(Refusal::Running);
        }
        if held.is_none() {
            *held = self.start(slug, &project, request["lang"].as_str().unwrap_or("it"));
            self.mark(slug, held.is_some(), false);
        }
        let answer = match held.as_mut() {
            Some(s) => exchange(s, request).await,
            None => None,
        };
        self.jobs.changed(slug);
        let Some(answer) = answer else {
            self.end(slug, &mut held).await;
            return Err(Refusal::Silent);
        };
        let busy = answer["busy"] == true;
        if !busy {
            self.jobs.release(slug);
        }
        self.mark(slug, true, busy);
        Ok(answer)
    }

    pub async fn close(&self, slug: &str) {
        let session = self.lock().get(slug).map(|o| o.session.clone());
        if let Some(session) = session {
            let mut held = session.lock().await;
            self.end(slug, &mut held).await;
        }
    }

    /// The project is gone, or another takes its name: nothing of its program is kept.
    pub async fn forget(&self, slug: &str) {
        self.close(slug).await;
        self.lock().remove(slug);
        let _ = std::fs::remove_dir_all(self.data.join(slug));
    }
}

/// Why nothing was done.
pub enum Refusal {
    /// A job of the engine is writing the project.
    Running,
    /// Every program that may be open is at work.
    Full,
    /// The program did not start or did not answer.
    Silent,
}

async fn exchange(session: &mut Session, request: &Value) -> Option<Value> {
    let line = format!("{request}\n");
    let talk = async {
        session.stdin.write_all(line.as_bytes()).await.ok()?;
        serde_json::from_str(&session.lines.next_line().await.ok()??).ok()
    };
    tokio::time::timeout(ANSWER, talk).await.ok()?
}
