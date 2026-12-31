//! The engine processes: one job per project, one computation at a time, followed and cancelled.
use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{watch, Semaphore};

const SOURCE: &str = include_str!("../engine/ppg_web_engine.py");
const ARCHAEO: &str = include_str!("../engine/ppg_web_archaeo.py");
const MORE: &str = include_str!("../engine/ppg_web_more.py");
const LOG: usize = 500;
const ASK: Duration = Duration::from_secs(120);
/// Given to a cancelled step to stop by itself before its process is killed.
const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Clone, Default, serde::Serialize)]
pub struct State {
    pub running: bool,
    pub command: String,
    pub fraction: f64,
    pub log: VecDeque<String>,
    /// done, error or cancelled, once over.
    pub outcome: Option<String>,
    pub error: Option<String>,
}

struct Job {
    state: Mutex<State>,
    /// 1: stop by yourself; 2: killed now (the project is going away).
    cancel: watch::Sender<u8>,
    over: watch::Sender<bool>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Returns once a cancel is asked (keeps no borrow of the channel across an await).
async fn asked_to_stop(cancel: &mut watch::Receiver<u8>, level: u8) {
    let _ = cancel.wait_for(|c| *c >= level).await;
}

/// The engine and what it started.
pub(crate) fn kill_all(child: &mut tokio::process::Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        // SAFETY: a signal to the group the engine leads; no memory is involved
        unsafe {
            libc::killpg(pid as i32, libc::SIGKILL);
        }
    }
    let _ = child.start_kill();
}

pub struct Jobs {
    python: String,
    engine: PathBuf,
    turn: Arc<Semaphore>,
    jobs: Mutex<HashMap<String, Arc<Job>>>,
    /// Projects a plugin's window is computing on: no job starts on them.
    held: Mutex<std::collections::HashSet<String>>,
    /// What `status` last said of each project: asked again after every job.
    status: Mutex<HashMap<String, Value>>,
    /// One `status` process at a time: each takes as much memory as a small step.
    asking: tokio::sync::Mutex<()>,
    schema: tokio::sync::OnceCell<Value>,
}

impl Jobs {
    /// `engine`: a script to use instead of the one the server carries (written into `data`).
    pub fn new(python: String, engine: Option<PathBuf>, data: &std::path::Path) -> std::io::Result<Jobs> {
        let engine = match engine {
            Some(path) => path,
            None => {
                std::fs::create_dir_all(data)?;
                let path = data.join("engine.py");
                std::fs::write(&path, SOURCE)?;
                std::fs::write(data.join("ppg_web_archaeo.py"), ARCHAEO)?;
                std::fs::write(data.join("ppg_web_more.py"), MORE)?;
                path
            }
        };
        Ok(Jobs {
            python,
            engine,
            turn: Arc::new(Semaphore::new(1)),
            jobs: Mutex::default(),
            held: Mutex::default(),
            status: Mutex::default(),
            asking: Default::default(),
            schema: tokio::sync::OnceCell::new(),
        })
    }

    /// The engine script run for every job.
    pub fn script(&self) -> &std::path::Path {
        &self.engine
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.python);
        command.arg(&self.engine).kill_on_drop(true);
        command
    }

    /// The one JSON line of `commands` or `status`.
    async fn ask(&self, args: &[OsString]) -> Option<Value> {
        // a project that makes the engine loop must not hold up every other one
        let run = self.command().args(args).stdin(Stdio::null()).output();
        let done = tokio::time::timeout(ASK, run).await.ok()?.ok()?;
        if !done.status.success() {
            eprintln!("engine: {}", String::from_utf8_lossy(&done.stderr));
            return None;
        }
        serde_json::from_slice(done.stdout.split(|b| *b == b'\n').next()?).ok()
    }

    pub async fn schema(&self) -> Option<Value> {
        self.schema.get_or_try_init(|| async { self.ask(&["commands".into()]).await.ok_or(()) }).await.ok().cloned()
    }

    /// Copy the rows of an uploaded PyArchInit database into the project's one; false when refused.
    pub async fn import_database(&self, project: PathBuf, upload: PathBuf) -> bool {
        let _one = self.asking.lock().await;
        self.ask(&["import-db".into(), project.into(), upload.into()]).await.is_some_and(|v| v["ok"] == true)
    }

    pub async fn importable(&self, folder: PathBuf) -> Option<Value> {
        let _one = self.asking.lock().await;
        self.ask(&["importable".into(), folder.into()]).await
    }

    pub async fn plugin_form(&self, name: &str) -> Option<Value> {
        let _one = self.asking.lock().await;
        self.ask(&["plugin-form".into(), name.into()]).await
    }

    pub async fn plugins(&self) -> Option<Value> {
        let _one = self.asking.lock().await;
        self.ask(&["plugins".into()]).await
    }

    pub async fn status(&self, slug: &str, project: PathBuf) -> Option<Value> {
        if let Some(known) = lock(&self.status).get(slug) {
            return Some(known.clone());
        }
        let _one = self.asking.lock().await;
        if let Some(known) = lock(&self.status).get(slug) {
            return Some(known.clone());
        }
        let status = self.ask(&["status".into(), project.into()]).await?;
        // a job that started meanwhile will say something newer
        if !self.busy(slug) {
            lock(&self.status).insert(slug.into(), status.clone());
        }
        Some(status)
    }

    pub fn state(&self, slug: &str) -> State {
        lock(&self.jobs).get(slug).map(|j| lock(&j.state).clone()).unwrap_or_default()
    }

    /// A file of the project changed outside a job: its status is asked again.
    pub fn changed(&self, slug: &str) {
        lock(&self.status).remove(slug);
    }

    /// Keep jobs off a project; false when one is running on it.
    pub fn hold(&self, slug: &str) -> bool {
        let jobs = lock(&self.jobs); // as `start` does: the two never pass each other
        if jobs.get(slug).is_some_and(|j| lock(&j.state).running) {
            return false;
        }
        lock(&self.held).insert(slug.into());
        true
    }

    pub fn release(&self, slug: &str) {
        lock(&self.held).remove(slug);
    }

    pub fn busy(&self, slug: &str) -> bool {
        self.state(slug).running
    }

    /// Start a job; false when the project already has one.
    pub fn start(self: &Arc<Self>, slug: &str, name: &str, args: Vec<OsString>, input: String) -> bool {
        let job = {
            let mut jobs = lock(&self.jobs);
            if jobs.get(slug).is_some_and(|j| lock(&j.state).running) || lock(&self.held).contains(slug) {
                return false;
            }
            let state = State { running: true, command: name.into(), ..State::default() };
            let job = Arc::new(Job { state: Mutex::new(state), cancel: watch::channel(0).0, over: watch::channel(false).0 });
            jobs.insert(slug.into(), job.clone());
            job
        };
        let (this, slug) = (self.clone(), slug.to_string());
        tokio::spawn(async move {
            let (outcome, error, result) = this.follow(&job, args, input).await;
            match result {
                Some(status) if status.get("cameras").is_some() => lock(&this.status).insert(slug.clone(), status),
                _ => lock(&this.status).remove(&slug),
            };
            {
                let mut state = lock(&job.state);
                state.running = false;
                state.outcome = Some(outcome);
                state.error = error;
            }
            job.over.send_replace(true);
        });
        true
    }

    async fn follow(&self, job: &Job, args: Vec<OsString>, input: String) -> (String, Option<String>, Option<Value>) {
        let failed = |why: String| ("error".to_string(), Some(why), None);
        let cancelled = ("cancelled".to_string(), None, None);
        let mut cancel = job.cancel.subscribe();
        let _turn = tokio::select! {
            turn = self.turn.clone().acquire_owned() => turn,
            _ = asked_to_stop(&mut cancel, 1) => return cancelled,
        };
        let mut command = self.command();
        command.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        #[cfg(unix)]
        command.process_group(0);
        let spawned = command.spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(e) => return failed(format!("the engine does not start: {e}")),
        };
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return failed("no pipes".into());
        };
        let _ = stdin.write_all(format!("{input}\n").as_bytes()).await;
        let mut lines = BufReader::new(stdout).lines();
        let mut killing = cancel.clone();
        let mut end = None;
        let mut asked = false;
        let deadline = tokio::time::sleep(Duration::from_secs(3600 * 24 * 365));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                line = lines.next_line() => {
                    let Ok(Some(line)) = line else { break };
                    let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
                    match event["type"].as_str() {
                        Some("progress") => {
                            let mut state = lock(&job.state);
                            state.fraction = event["fraction"].as_f64().unwrap_or(state.fraction);
                            if let Some(text) = event["message"].as_str().filter(|t| !t.is_empty()) {
                                state.log.push_back(text.into());
                                if state.log.len() > LOG {
                                    state.log.pop_front();
                                }
                            }
                        }
                        Some(kind @ ("done" | "cancelled" | "error")) => {
                            end = Some((kind.to_string(), event["message"].as_str().map(String::from), event.get("result").cloned()));
                        }
                        _ => {}
                    }
                }
                _ = asked_to_stop(&mut cancel, 1), if !asked => {
                    asked = true;
                    let _ = stdin.write_all(b"cancel\n").await;
                    deadline.as_mut().reset(tokio::time::Instant::now() + PATIENCE);
                }
                _ = asked_to_stop(&mut killing, 2) => {
                    kill_all(&mut child);
                    break;
                }
                _ = &mut deadline => {
                    kill_all(&mut child);
                    break;
                }
            }
        }
        let _ = child.wait().await;
        match end {
            Some(end) => end,
            None if asked => cancelled,
            None => failed("the engine stopped without a result (see the server's log)".into()),
        }
    }

    pub fn cancel(&self, slug: &str) {
        if let Some(job) = lock(&self.jobs).get(slug) {
            job.cancel.send_modify(|c| *c = (*c).max(1));
        }
    }

    /// Cancel and wait: before a project's files are removed.
    pub async fn forget(&self, slug: &str) {
        let job = lock(&self.jobs).remove(slug);
        if let Some(job) = job {
            job.cancel.send_replace(2);
            let mut over = job.over.subscribe();
            let _ = over.wait_for(|o| *o).await;
        }
        lock(&self.status).remove(slug);
    }

    pub fn summary(&self, slug: &str) -> Value {
        json!(self.state(slug))
    }
}
