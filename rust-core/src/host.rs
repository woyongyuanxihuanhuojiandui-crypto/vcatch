use crate::bundle;
use crate::core::{
    self, ProgressTracker, RequestHeaders, NAME, VERSION,
};
use crate::platform::{self, ProcessJob};
use crate::smartnaming;
use crate::store::{self, HistoryItem, NamingRule, Settings, Store};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

const MAX_MESSAGE_BYTES: usize = 64 * 1024 * 1024;

pub type SharedWriter = Arc<Mutex<Box<dyn Write + Send>>>;

pub fn read_message<R: Read>(reader: &mut R) -> io::Result<Option<Value>> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid native message length: {len}"),
        ));
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    let val = serde_json::from_slice(&body)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(Some(val))
}

pub fn write_message<W: Write>(writer: &mut W, value: &Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(value)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if bytes.len() > u32::MAX as usize {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "native message too large",
        ));
    }
    let len_bytes = (bytes.len() as u32).to_le_bytes();
    writer.write_all(&len_bytes)?;
    writer.write_all(&bytes)?;
    writer.flush()
}

fn send_json(writer: &SharedWriter, value: &Value) {
    if let Ok(mut w) = writer.lock() {
        let _ = write_message(&mut *w, value);
    }
}

fn response_base(req_id: Option<&Value>, ok: bool, state: &str) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("type".to_string(), json!("response"));
    if let Some(id) = req_id {
        m.insert("reqId".to_string(), id.clone());
    }
    m.insert("ok".to_string(), json!(ok));
    m.insert("state".to_string(), json!(state));
    m
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskRecord {
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "tabId", skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<i64>,
    pub url: String,
    pub title: String,
    #[serde(rename = "pageUrl")]
    pub page_url: String,
    pub mode: String,
    pub quality: String,
    pub state: String,
    pub percent: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(rename = "createdAt")]
    pub created_at: u64,
    #[serde(rename = "updatedAt")]
    pub updated_at: u64,
}

#[derive(Debug, Clone)]
pub struct TaskSpec {
    pub task_id: String,
    pub url: String,
    pub title: String,
    pub page_url: String,
    pub mode: String,
    pub quality: String,
    pub prefer_mkv: bool,
    pub headers: Option<RequestHeaders>,
    pub out_dir: PathBuf,
    pub output_template: Option<String>,
}

pub enum RunOutcome {
    Done { path: String },
    Stopped,
    Error { message: String },
}

pub struct TaskCallbacks<'a> {
    pub on_job: Box<dyn FnOnce(Arc<ProcessJob>) + 'a>,
    pub on_progress: Box<dyn FnMut(u8) + 'a>,
    pub is_cancelled: Box<dyn Fn() -> bool + 'a>,
}

pub trait TaskRunner: Send + Sync + 'static {
    fn run(&self, spec: &TaskSpec, cb: TaskCallbacks<'_>) -> RunOutcome;
}

pub struct YtDlpRunner;

impl TaskRunner for YtDlpRunner {
    fn run(&self, spec: &TaskSpec, mut cb: TaskCallbacks<'_>) -> RunOutcome {
        let engines = bundle::discover_engines();
        let Some(yt_dlp) = engines.yt_dlp.as_deref() else {
            return RunOutcome::Error {
                message: "未找到 yt-dlp.exe，请安装到 bin/ 或加入系统 PATH".to_string(),
            };
        };
        if let Err(err) = fs::create_dir_all(&spec.out_dir) {
            return RunOutcome::Error {
                message: format!("无法创建下载目录: {err}"),
            };
        }
        let safe_id = smartnaming::sanitize_segment(&spec.task_id, 48);
        let temp_dir = std::env::temp_dir().join(format!("vcatch-ytdlp-{safe_id}"));
        let _ = fs::create_dir_all(&temp_dir);

        // mode "stream" also executes via yt-dlp so HLS/DASH/HTTPS + headers share one engine.
        let args = core::build_download_args(
            yt_dlp,
            engines.ffmpeg_dir.as_deref(),
            engines.plugins_dir.as_deref(),
            &spec.out_dir.to_string_lossy(),
            &temp_dir.to_string_lossy(),
            &spec.url,
            Some(&spec.quality),
            spec.prefer_mkv,
            spec.output_template.as_deref(),
            spec.headers.clone(),
        );
        let outcome = run_subprocess_with_job(&args, &spec.url, &mut cb);
        let _ = fs::remove_dir_all(&temp_dir);
        outcome
    }
}

pub fn run_subprocess_with_job(
    args: &[String],
    source_url: &str,
    cb: &mut TaskCallbacks<'_>,
) -> RunOutcome {
    if args.is_empty() {
        return RunOutcome::Error {
            message: "empty command".to_string(),
        };
    }
    let mut cmd = Command::new(&args[0]);
    cmd.args(&args[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8");
    platform::apply_no_window(&mut cmd);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return RunOutcome::Error {
                message: format!("启动下载进程失败: {e}"),
            }
        }
    };

    let job = match ProcessJob::new() {
        Ok(j) => {
            let _ = j.assign(&child);
            let arc = Arc::new(j);
            let on_job = std::mem::replace(&mut cb.on_job, Box::new(|_| {}));
            on_job(arc.clone());
            Some(arc)
        }
        Err(_) => None,
    };

    if (cb.is_cancelled)() {
        if let Some(ref j) = job {
            let _ = j.terminate(1);
        } else {
            let _ = child.kill();
        }
        let _ = child.wait();
        return RunOutcome::Stopped;
    }

    let last_line = Arc::new(Mutex::new(String::new()));
    let stderr_handle = child.stderr.take().map(|err_pipe| {
        let last_ref = last_line.clone();
        thread::spawn(move || {
            let mut reader = BufReader::new(err_pipe);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let line = platform::decode_subprocess_line(&buf);
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            if let Ok(mut last) = last_ref.lock() {
                                *last = trimmed.to_string();
                            }
                        }
                    }
                }
            }
        })
    });

    let mut output_path = String::new();
    let mut tracker = ProgressTracker::new();
    if let Some(out_pipe) = child.stdout.take() {
        let mut reader = BufReader::new(out_pipe);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let line = platform::decode_subprocess_line(&buf);
                    if let Some(p) = core::parse_path(&line) {
                        output_path = p;
                        continue;
                    }
                    let (handled, percent) = tracker.feed(&line);
                    if handled {
                        if let Some(pct) = percent {
                            (cb.on_progress)(pct);
                        }
                    } else {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            if let Ok(mut last) = last_line.lock() {
                                *last = trimmed.to_string();
                            }
                        }
                    }
                }
            }
        }
    }

    let status = child.wait();
    if let Some(h) = stderr_handle {
        let _ = h.join();
    }
    if (cb.is_cancelled)() {
        return RunOutcome::Stopped;
    }
    match status {
        Ok(st) if st.success() => RunOutcome::Done { path: output_path },
        Ok(_) => {
            let msg = last_line.lock().map(|s| s.clone()).unwrap_or_default();
            RunOutcome::Error {
                message: core::format_download_error(source_url, &msg),
            }
        }
        Err(e) => RunOutcome::Error {
            message: e.to_string(),
        },
    }
}

struct Inner {
    store: Store,
    tasks: HashMap<String, TaskRecord>,
    task_order: Vec<String>,
    pending_specs: HashMap<String, TaskSpec>,
    queue: VecDeque<String>,
    active_count: usize,
    jobs: HashMap<String, Arc<ProcessJob>>,
    cancelled: HashSet<String>,
    shutting_down: bool,
    seq: u64,
    workers: Vec<JoinHandle<()>>,
}

impl Inner {
    fn tasks_list(&self) -> Vec<TaskRecord> {
        self.task_order
            .iter()
            .filter_map(|id| self.tasks.get(id).cloned())
            .collect()
    }

    fn state_snapshot(&self) -> Value {
        json!({
            "type": "event",
            "event": "state_snapshot",
            "tasks": self.tasks_list(),
            "history": self.store.history,
            "settings": self.store.settings,
            "rules": self.store.rules,
            "downloads_dir": self.store.settings.effective_downloads_dir().to_string_lossy(),
        })
    }
}

#[derive(Clone)]
pub struct HostApp {
    inner: Arc<Mutex<Inner>>,
    writer: SharedWriter,
    runner: Arc<dyn TaskRunner>,
}

impl HostApp {
    pub fn new(store: Store, writer: SharedWriter, runner: Arc<dyn TaskRunner>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                store,
                tasks: HashMap::new(),
                task_order: Vec::new(),
                pending_specs: HashMap::new(),
                queue: VecDeque::new(),
                active_count: 0,
                jobs: HashMap::new(),
                cancelled: HashSet::new(),
                shutting_down: false,
                seq: 0,
                workers: Vec::new(),
            })),
            writer,
            runner,
        }
    }

    fn emit_task_update(&self, task: &TaskRecord) {
        let mut msg = Map::new();
        msg.insert("type".to_string(), json!("event"));
        msg.insert("event".to_string(), json!("task_update"));
        msg.insert("taskId".to_string(), json!(task.task_id));
        msg.insert("state".to_string(), json!(task.state));
        msg.insert("percent".to_string(), json!(task.percent));
        if let Some(ref p) = task.path {
            msg.insert("path".to_string(), json!(p));
        }
        if let Some(ref m) = task.message {
            msg.insert("message".to_string(), json!(m));
        }
        msg.insert("task".to_string(), json!(task));
        send_json(&self.writer, &Value::Object(msg));
    }

    fn emit_history_update(&self, history: &[HistoryItem]) {
        send_json(
            &self.writer,
            &json!({
                "type": "event",
                "event": "history_update",
                "history": history,
            }),
        );
    }

    fn spawn_worker(&self, spec: TaskSpec) {
        let app = self.clone();
        let task_id = spec.task_id.clone();
        let runner = self.runner.clone();

        let handle = thread::spawn(move || {
            let outcome = runner.run(
                &spec,
                TaskCallbacks {
                    on_job: Box::new({
                        let app = app.clone();
                        let tid = task_id.clone();
                        move |job| {
                            let should_kill = {
                                let mut g = app.inner.lock().expect("poisoned");
                                if g.cancelled.contains(&tid) || g.shutting_down {
                                    true
                                } else {
                                    g.jobs.insert(tid, job.clone());
                                    false
                                }
                            };
                            if should_kill {
                                let _ = job.terminate(1);
                            }
                        }
                    }),
                    on_progress: Box::new({
                        let app = app.clone();
                        let tid = task_id.clone();
                        move |pct| {
                            let snapshot = {
                                let mut g = app.inner.lock().expect("poisoned");
                                if g.cancelled.contains(&tid) {
                                    None
                                } else if let Some(t) = g.tasks.get_mut(&tid) {
                                    if t.state == "downloading" {
                                        t.percent = Some(pct.min(99));
                                        t.updated_at = store::now_millis();
                                        Some(t.clone())
                                    } else {
                                        None
                                    }
                                } else {
                                    None
                                }
                            };
                            if let Some(t) = snapshot {
                                app.emit_task_update(&t);
                            }
                        }
                    }),
                    is_cancelled: Box::new({
                        let app = app.clone();
                        let tid = task_id.clone();
                        move || {
                            let g = app.inner.lock().expect("poisoned");
                            g.cancelled.contains(&tid) || g.shutting_down
                        }
                    }),
                },
            );

            let (task_event, history_event, next_specs) = {
                let mut g = app.inner.lock().expect("poisoned");
                g.jobs.remove(&task_id);
                if g.active_count > 0 {
                    g.active_count -= 1;
                }
                let was_cancelled = g.cancelled.remove(&task_id) || g.shutting_down;
                let now = store::now_millis();
                let mut hist_item = None;
                let task_snap = if let Some(t) = g.tasks.get_mut(&task_id) {
                    if was_cancelled {
                        t.state = "stopped".to_string();
                        t.percent = None;
                    } else {
                        match outcome {
                            RunOutcome::Done { path } => {
                                t.state = "done".to_string();
                                t.percent = None;
                                t.path = if path.is_empty() { None } else { Some(path.clone()) };
                                t.message = None;
                                if !path.is_empty() {
                                    let ext = Path::new(&path)
                                        .extension()
                                        .map(|e| e.to_string_lossy().to_lowercase())
                                        .unwrap_or_default();
                                    let size_bytes = fs::metadata(&path).ok().map(|m| m.len());
                                    hist_item = Some(HistoryItem {
                                        path,
                                        title: if t.title.is_empty() {
                                            t.url.clone()
                                        } else {
                                            t.title.clone()
                                        },
                                        url: t.url.clone(),
                                        page_url: t.page_url.clone(),
                                        host: smartnaming::host_from_url(if t.page_url.is_empty() {
                                            &t.url
                                        } else {
                                            &t.page_url
                                        }),
                                        quality: t.quality.clone(),
                                        ext,
                                        size_bytes,
                                        completed_at: now,
                                    });
                                }
                            }
                            RunOutcome::Stopped => {
                                t.state = "stopped".to_string();
                                t.percent = None;
                            }
                            RunOutcome::Error { message } => {
                                t.state = "error".to_string();
                                t.percent = None;
                                t.message = Some(message);
                            }
                        }
                    }
                    t.updated_at = now;
                    Some(t.clone())
                } else {
                    None
                };
                let hist_out = hist_item.map(|item| {
                    let _ = g.store.append_history(item);
                    g.store.history.clone()
                });

                let next = app.drain_queue_locked(&mut g);
                (task_snap, hist_out, next)
            };

            if let Some(t) = task_event {
                app.emit_task_update(&t);
            }
            if let Some(hist) = history_event {
                app.emit_history_update(&hist);
            }
            for (next_spec, next_task) in next_specs {
                app.emit_task_update(&next_task);
                app.spawn_worker(next_spec);
            }
        });

        let mut g = self.inner.lock().expect("poisoned");
        g.workers.push(handle);
    }

    fn drain_queue_locked(&self, g: &mut Inner) -> Vec<(TaskSpec, TaskRecord)> {
        let mut started = Vec::new();
        if g.shutting_down {
            return started;
        }
        let max_c = g.store.settings.max_concurrent as usize;
        while g.active_count < max_c {
            let Some(next_id) = g.queue.pop_front() else {
                break;
            };
            let Some(spec) = g.pending_specs.remove(&next_id) else {
                continue;
            };
            if g.cancelled.remove(&next_id) {
                continue;
            }
            if let Some(t) = g.tasks.get_mut(&next_id) {
                t.state = "downloading".to_string();
                t.percent = Some(0);
                t.updated_at = store::now_millis();
                g.active_count += 1;
                started.push((spec, t.clone()));
            }
        }
        started
    }

    pub fn handle_request(&self, req: &Value) {
        let req_id = req.get("reqId");
        let action = req.get("action").and_then(Value::as_str).unwrap_or("");
        match action {
            "ping" => {
                let engines = bundle::discover_engines();
                let max_c = self.inner.lock().expect("poisoned").store.settings.max_concurrent;
                let mut m = response_base(req_id, true, "ready");
                m.insert("version".to_string(), json!(VERSION));
                m.insert(
                    "engine".to_string(),
                    json!({
                        "yt_dlp": engines.yt_dlp,
                        "ffmpeg": engines.ffmpeg,
                        "ffprobe": engines.ffprobe,
                        "plugins_dir": engines.plugins_dir,
                    }),
                );
                m.insert("max_concurrent".to_string(), json!(max_c));
                send_json(&self.writer, &Value::Object(m));
            }
            "get_state" => {
                let g = self.inner.lock().expect("poisoned");
                let mut m = response_base(req_id, true, "ready");
                m.insert("tasks".to_string(), json!(g.tasks_list()));
                m.insert("history".to_string(), json!(g.store.history));
                m.insert("settings".to_string(), json!(g.store.settings));
                m.insert("rules".to_string(), json!(g.store.rules));
                m.insert(
                    "downloads_dir".to_string(),
                    json!(g.store.settings.effective_downloads_dir().to_string_lossy()),
                );
                drop(g);
                send_json(&self.writer, &Value::Object(m));
            }
            "download" => self.handle_download(req_id, req),
            "stop" => self.handle_stop(req_id, req),
            "clear_task" => {
                let task_id = req.get("taskId").and_then(Value::as_str).unwrap_or("");
                let (tasks, snap) = {
                    let mut g = self.inner.lock().expect("poisoned");
                    let can_remove = g
                        .tasks
                        .get(task_id)
                        .map(|t| t.state != "downloading" && t.state != "queued")
                        .unwrap_or(false);
                    if can_remove {
                        g.tasks.remove(task_id);
                        g.task_order.retain(|id| id != task_id);
                    }
                    (g.tasks_list(), g.state_snapshot())
                };
                let mut m = response_base(req_id, true, "done");
                m.insert("tasks".to_string(), json!(tasks));
                send_json(&self.writer, &Value::Object(m));
                send_json(&self.writer, &snap);
            }
            "clear_completed" => {
                let (tasks, snap) = {
                    let mut g = self.inner.lock().expect("poisoned");
                    let keep: Vec<String> = g
                        .task_order
                        .iter()
                        .filter(|id| {
                            g.tasks
                                .get(*id)
                                .map(|t| t.state == "downloading" || t.state == "queued")
                                .unwrap_or(false)
                        })
                        .cloned()
                        .collect();
                    g.tasks.retain(|_, t| t.state == "downloading" || t.state == "queued");
                    g.task_order = keep;
                    (g.tasks_list(), g.state_snapshot())
                };
                let mut m = response_base(req_id, true, "done");
                m.insert("tasks".to_string(), json!(tasks));
                send_json(&self.writer, &Value::Object(m));
                send_json(&self.writer, &snap);
            }
            "exists" => {
                let missing: Vec<String> = req
                    .get("paths")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|s| !s.is_empty() && !Path::new(s).exists())
                    .map(ToString::to_string)
                    .collect();
                let mut m = response_base(req_id, true, "done");
                m.insert("missing".to_string(), json!(missing));
                send_json(&self.writer, &Value::Object(m));
            }
            "prune" => {
                let (missing, history, tasks, snap, pruned_any) = {
                    let mut g = self.inner.lock().expect("poisoned");
                    let mut missing = g.store.prune_missing_history().unwrap_or_default();
                    let hist_pruned = !missing.is_empty();
                    let mut removed_ids = Vec::new();
                    for (id, t) in &g.tasks {
                        if t.state == "done" {
                            if let Some(ref p) = t.path {
                                if !p.is_empty() && !Path::new(p).exists() {
                                    removed_ids.push(id.clone());
                                    if !missing.contains(p) {
                                        missing.push(p.clone());
                                    }
                                }
                            }
                        }
                    }
                    let tasks_pruned = !removed_ids.is_empty();
                    for id in &removed_ids {
                        g.tasks.remove(id);
                    }
                    if tasks_pruned {
                        g.task_order.retain(|id| !removed_ids.contains(id));
                    }
                    (
                        missing,
                        g.store.history.clone(),
                        g.tasks_list(),
                        g.state_snapshot(),
                        hist_pruned || tasks_pruned,
                    )
                };
                let mut m = response_base(req_id, true, "done");
                m.insert("missing".to_string(), json!(missing));
                m.insert("history".to_string(), json!(history));
                m.insert("tasks".to_string(), json!(tasks));
                send_json(&self.writer, &Value::Object(m));
                if pruned_any {
                    self.emit_history_update(&history);
                    send_json(&self.writer, &snap);
                }
            }
            "open" | "show" => {
                let raw = req.get("path").and_then(Value::as_str).unwrap_or("");
                let path = Path::new(raw);
                if raw.is_empty() || !path.exists() {
                    let dropped = if !raw.is_empty() {
                        let mut g = self.inner.lock().expect("poisoned");
                        let hist_removed = g.store.remove_history_by_path(raw).unwrap_or(false);
                        let removed_ids: Vec<String> = g
                            .tasks
                            .iter()
                            .filter(|(_, t)| t.state == "done" && t.path.as_deref() == Some(raw))
                            .map(|(id, _)| id.clone())
                            .collect();
                        let tasks_removed = !removed_ids.is_empty();
                        for id in &removed_ids {
                            g.tasks.remove(id);
                        }
                        if tasks_removed {
                            g.task_order.retain(|id| !removed_ids.contains(id));
                        }
                        if hist_removed || tasks_removed {
                            Some((g.store.history.clone(), g.state_snapshot()))
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let m = response_base(req_id, false, "missing");
                    send_json(&self.writer, &Value::Object(m));
                    if let Some((history, snap)) = dropped {
                        self.emit_history_update(&history);
                        send_json(&self.writer, &snap);
                    }
                    return;
                }
                let res = if action == "open" {
                    platform::open_path(path)
                } else {
                    platform::show_in_explorer(path)
                };
                match res {
                    Ok(()) => send_json(&self.writer, &Value::Object(response_base(req_id, true, "done"))),
                    Err(e) => {
                        let mut m = response_base(req_id, false, "error");
                        m.insert("message".to_string(), json!(e.to_string()));
                        send_json(&self.writer, &Value::Object(m));
                    }
                }
            }
            "open_downloads_dir" => {
                let dir = self
                    .inner
                    .lock()
                    .expect("poisoned")
                    .store
                    .settings
                    .effective_downloads_dir();
                let _ = fs::create_dir_all(&dir);
                match platform::open_path(&dir) {
                    Ok(()) => {
                        let mut m = response_base(req_id, true, "done");
                        m.insert("path".to_string(), json!(dir.to_string_lossy()));
                        send_json(&self.writer, &Value::Object(m));
                    }
                    Err(e) => {
                        let mut m = response_base(req_id, false, "error");
                        m.insert("message".to_string(), json!(e.to_string()));
                        send_json(&self.writer, &Value::Object(m));
                    }
                }
            }
            "delete" => {
                let raw = req.get("path").and_then(Value::as_str).unwrap_or("");
                if raw.is_empty() {
                    let mut m = response_base(req_id, false, "error");
                    m.insert("message".to_string(), json!("缺少文件路径"));
                    send_json(&self.writer, &Value::Object(m));
                    return;
                }
                let path = Path::new(raw);
                if let Err(e) = fs::remove_file(path) {
                    if e.kind() != io::ErrorKind::NotFound {
                        let mut m = response_base(req_id, false, "error");
                        m.insert("message".to_string(), json!(e.to_string()));
                        send_json(&self.writer, &Value::Object(m));
                        return;
                    }
                }
                let history = {
                    let mut g = self.inner.lock().expect("poisoned");
                    let _ = g.store.remove_history_by_path(raw);
                    g.store.history.clone()
                };
                let mut m = response_base(req_id, true, "done");
                m.insert("history".to_string(), json!(history));
                send_json(&self.writer, &Value::Object(m));
                self.emit_history_update(&history);
            }
            "remove_history" => {
                let raw = req.get("path").and_then(Value::as_str).unwrap_or("");
                let history = {
                    let mut g = self.inner.lock().expect("poisoned");
                    let _ = g.store.remove_history_by_path(raw);
                    g.store.history.clone()
                };
                let mut m = response_base(req_id, true, "done");
                m.insert("history".to_string(), json!(history));
                send_json(&self.writer, &Value::Object(m));
                self.emit_history_update(&history);
            }
            "clear_history" => {
                let history = {
                    let mut g = self.inner.lock().expect("poisoned");
                    let _ = g.store.clear_history();
                    g.store.history.clone()
                };
                let mut m = response_base(req_id, true, "done");
                m.insert("history".to_string(), json!(history));
                send_json(&self.writer, &Value::Object(m));
                self.emit_history_update(&history);
            }
            "update_settings" => {
                let (settings, downloads_dir, save_res, started) = {
                    let mut g = self.inner.lock().expect("poisoned");
                    if let Some(patch) = req.get("settings") {
                        g.store.settings.merge_patch(patch);
                    }
                    let res = g.store.save_settings();
                    let next = self.drain_queue_locked(&mut g);
                    let dl_dir = g
                        .store
                        .settings
                        .effective_downloads_dir()
                        .to_string_lossy()
                        .into_owned();
                    (g.store.settings.clone(), dl_dir, res, next)
                };
                if let Err(e) = save_res {
                    let mut m = response_base(req_id, false, "error");
                    m.insert("message".to_string(), json!(e.to_string()));
                    send_json(&self.writer, &Value::Object(m));
                    return;
                }
                let mut m = response_base(req_id, true, "done");
                m.insert("settings".to_string(), json!(settings));
                m.insert("downloads_dir".to_string(), json!(downloads_dir));
                send_json(&self.writer, &Value::Object(m));
                send_json(
                    &self.writer,
                    &json!({
                        "type": "event",
                        "event": "settings_update",
                        "settings": settings,
                        "downloads_dir": downloads_dir,
                    }),
                );
                for (spec, task) in started {
                    self.emit_task_update(&task);
                    self.spawn_worker(spec);
                }
            }
            "update_rules" => {
                let parsed: Result<Vec<NamingRule>, _> = match req.get("rules") {
                    Some(v) => serde_json::from_value(v.clone()),
                    None => Ok(Vec::new()),
                };
                let rules = match parsed {
                    Ok(r) => r,
                    Err(e) => {
                        let mut m = response_base(req_id, false, "error");
                        m.insert("message".to_string(), json!(format!("无效规则格式: {e}")));
                        send_json(&self.writer, &Value::Object(m));
                        return;
                    }
                };
                let save_res = {
                    let mut g = self.inner.lock().expect("poisoned");
                    g.store.rules = rules.clone();
                    g.store.save_rules()
                };
                if let Err(e) = save_res {
                    let mut m = response_base(req_id, false, "error");
                    m.insert("message".to_string(), json!(e.to_string()));
                    send_json(&self.writer, &Value::Object(m));
                    return;
                }
                let mut m = response_base(req_id, true, "done");
                m.insert("rules".to_string(), json!(rules));
                send_json(&self.writer, &Value::Object(m));
                send_json(
                    &self.writer,
                    &json!({
                        "type": "event",
                        "event": "rules_update",
                        "rules": rules,
                    }),
                );
            }
            "preview_name" => {
                let url = req.get("url").and_then(Value::as_str).unwrap_or("");
                let title = req.get("title").and_then(Value::as_str).unwrap_or("");
                let ext = req.get("ext").and_then(Value::as_str);
                let quality = req.get("quality").and_then(Value::as_str);
                let g = self.inner.lock().expect("poisoned");
                let base = g.store.settings.base_downloads_dir();
                let preview = smartnaming::preview_name(
                    url,
                    title,
                    ext,
                    quality,
                    &g.store.rules,
                    &g.store.settings,
                    &base,
                );
                drop(g);
                let mut m = response_base(req_id, true, "done");
                m.insert("filename".to_string(), json!(preview.filename));
                m.insert("subdir".to_string(), json!(preview.subdir));
                m.insert("full_path".to_string(), json!(preview.full_path));
                m.insert("matched_rule".to_string(), json!(preview.matched_rule));
                send_json(&self.writer, &Value::Object(m));
            }
            _ => {
                let mut m = response_base(req_id, false, "error");
                m.insert("message".to_string(), json!("未知操作"));
                send_json(&self.writer, &Value::Object(m));
            }
        }
    }

    fn handle_download(&self, req_id: Option<&Value>, req: &Value) {
        let url = req.get("url").and_then(Value::as_str).unwrap_or("");
        if !core::is_valid_http_url(url) {
            let mut m = response_base(req_id, false, "error");
            m.insert("message".to_string(), json!("无效网页地址"));
            send_json(&self.writer, &Value::Object(m));
            return;
        }
        let tab_id = req.get("tabId").and_then(Value::as_i64);
        let title = req
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let page_url = req
            .get("pageUrl")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mode = req
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("auto")
            .to_string();
        let headers: Option<RequestHeaders> = req
            .get("headers")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        let req_quality = req.get("quality").and_then(Value::as_str);
        let req_prefer_mkv = req.get("preferMkv").and_then(Value::as_bool);

        let (task, start_now_spec) = {
            let mut g = self.inner.lock().expect("poisoned");
            let now = store::now_millis();
            g.seq += 1;
            let task_id = req
                .get("taskId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("task-{now}-{}", g.seq));
            let quality = req_quality
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&g.store.settings.preferred_quality)
                .to_string();
            let prefer_mkv = req_prefer_mkv.unwrap_or(g.store.settings.prefer_mkv);
            let naming_url = if !page_url.is_empty() && mode == "stream" {
                &page_url
            } else {
                url
            };
            let (out_dir, output_template) = smartnaming::resolve_download_target(
                naming_url,
                &title,
                Some(&quality),
                &g.store.rules,
                &g.store.settings,
            );
            let spec = TaskSpec {
                task_id: task_id.clone(),
                url: url.to_string(),
                title: title.clone(),
                page_url: page_url.clone(),
                mode: mode.clone(),
                quality: quality.clone(),
                prefer_mkv,
                headers,
                out_dir,
                output_template,
            };
            let max_c = g.store.settings.max_concurrent as usize;
            let can_start = g.active_count < max_c && !g.shutting_down;
            let record = TaskRecord {
                task_id: task_id.clone(),
                tab_id,
                url: url.to_string(),
                title,
                page_url,
                mode,
                quality,
                state: if can_start { "downloading" } else { "queued" }.to_string(),
                percent: if can_start { Some(0) } else { None },
                path: None,
                message: None,
                created_at: now,
                updated_at: now,
            };
            g.cancelled.remove(&task_id);
            g.tasks.insert(task_id.clone(), record.clone());
            if !g.task_order.contains(&task_id) {
                g.task_order.push(task_id.clone());
            }
            if can_start {
                g.active_count += 1;
                (record, Some(spec))
            } else {
                g.pending_specs.insert(task_id.clone(), spec);
                g.queue.push_back(task_id);
                (record, None)
            }
        };

        let mut m = response_base(req_id, true, &task.state);
        m.insert("taskId".to_string(), json!(task.task_id));
        m.insert("task".to_string(), json!(task));
        send_json(&self.writer, &Value::Object(m));
        self.emit_task_update(&task);

        if let Some(spec) = start_now_spec {
            self.spawn_worker(spec);
        }
    }

    fn handle_stop(&self, req_id: Option<&Value>, req: &Value) {
        let task_id = req.get("taskId").and_then(Value::as_str).unwrap_or("");
        if task_id.is_empty() {
            let mut m = response_base(req_id, false, "error");
            m.insert("message".to_string(), json!("缺少 taskId"));
            send_json(&self.writer, &Value::Object(m));
            return;
        }
        let (job_to_kill, stopped_task, already_terminal) = {
            let mut g = self.inner.lock().expect("poisoned");
            let is_terminal = g
                .tasks
                .get(task_id)
                .map(|t| matches!(t.state.as_str(), "done" | "error" | "stopped"))
                .unwrap_or(false);
            if is_terminal {
                (None, g.tasks.get(task_id).cloned(), true)
            } else {
                g.cancelled.insert(task_id.to_string());
                let was_queued = g.pending_specs.remove(task_id).is_some();
                if was_queued {
                    g.queue.retain(|id| id != task_id);
                    g.cancelled.remove(task_id);
                }
                let job = g.jobs.remove(task_id);
                let task_snap = g.tasks.get_mut(task_id).map(|t| {
                    t.state = "stopped".to_string();
                    t.percent = None;
                    t.updated_at = store::now_millis();
                    t.clone()
                });
                (job, task_snap, false)
            }
        };
        if let Some(job) = job_to_kill {
            let _ = job.terminate(1);
        }
        let state_str = if already_terminal {
            stopped_task
                .as_ref()
                .map(|t| t.state.as_str())
                .unwrap_or("stopped")
        } else {
            "stopped"
        };
        let mut m = response_base(req_id, true, state_str);
        m.insert("taskId".to_string(), json!(task_id));
        if let Some(ref t) = stopped_task {
            m.insert("task".to_string(), json!(t));
        }
        send_json(&self.writer, &Value::Object(m));
        if !already_terminal {
            if let Some(t) = stopped_task {
                self.emit_task_update(&t);
            }
        }
    }

    pub fn shutdown(&self) {
        let (jobs, workers) = {
            let mut g = self.inner.lock().expect("poisoned");
            g.shutting_down = true;
            g.queue.clear();
            g.pending_specs.clear();
            let jobs: Vec<Arc<ProcessJob>> = g.jobs.drain().map(|(_, j)| j).collect();
            let workers = std::mem::take(&mut g.workers);
            (jobs, workers)
        };
        for job in jobs {
            let _ = job.terminate(1);
        }
        for w in workers {
            let _ = w.join();
        }
    }

    pub fn settings(&self) -> Settings {
        self.inner.lock().expect("poisoned").store.settings.clone()
    }
}

pub fn run_host_io<R: Read>(input: &mut R, writer: SharedWriter, store: Store, runner: Arc<dyn TaskRunner>) -> io::Result<()> {
    let app = HostApp::new(store, writer, runner);
    while let Some(msg) = read_message(input)? {
        app.handle_request(&msg);
    }
    app.shutdown();
    Ok(())
}

pub fn run_stdio_host() -> io::Result<()> {
    let store = Store::load(store::data_dir());
    let writer: SharedWriter = Arc::new(Mutex::new(Box::new(BufWriter::new(io::stdout()))));
    let mut stdin = BufReader::new(io::stdin());
    run_host_io(&mut stdin, writer, store, Arc::new(YtDlpRunner))
}

pub fn native_host_name() -> &'static str {
    NAME
}
