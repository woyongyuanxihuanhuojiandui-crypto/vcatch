use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use vcatch_host::bundle::{self, discover_engines_with_roots, pack_bundle, read_bundle_footer};
use vcatch_host::core::{
    self, build_download_args, download_args, find_extension_ids, format_download_error,
    is_host_mode, parse_path, ProgressTracker, RequestHeaders,
};
use vcatch_host::host::{
    read_message, run_host_io, run_subprocess_with_job, write_message, HostApp, RunOutcome,
    SharedWriter, TaskCallbacks, TaskRunner, TaskSpec,
};
use vcatch_host::installer::{self, InstallOptions};
use vcatch_host::smartnaming::{self, date_from_days, deduplicate_path, resolve_download_target, sanitize_segment, sanitize_subdir};
use vcatch_host::store::{HistoryItem, NamingRule, Settings, Store};

// Deterministic xorshift64 PRNG so PBT runs reproducibly with zero extra crates.
struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn range(&mut self, lo: usize, hi_inclusive: usize) -> usize {
        lo + (self.next_u64() as usize % (hi_inclusive - lo + 1))
    }
    fn irange(&mut self, lo: i64, hi_inclusive: i64) -> i64 {
        lo + (self.next_u64() % ((hi_inclusive - lo + 1) as u64)) as i64
    }
    fn chance(&mut self, pct: usize) -> bool {
        self.range(0, 99) < pct
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.range(0, items.len() - 1)]
    }
    fn str_from(&mut self, min_len: usize, max_len: usize, alphabet: &[u8]) -> String {
        let len = self.range(min_len, max_len);
        (0..len)
            .map(|_| alphabet[self.range(0, alphabet.len() - 1)] as char)
            .collect()
    }
}

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "vcatch-rust-test-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).expect("create temp dir");
        Self(p)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Default)]
struct CaptureWriter(Arc<Mutex<Vec<Value>>>);
impl CaptureWriter {
    fn shared(&self) -> SharedWriter {
        let store = self.0.clone();
        struct Sink {
            buf: Vec<u8>,
            store: Arc<Mutex<Vec<Value>>>,
        }
        impl Write for Sink {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                self.buf.extend_from_slice(data);
                while self.buf.len() >= 4 {
                    let len = u32::from_le_bytes(self.buf[0..4].try_into().unwrap()) as usize;
                    if self.buf.len() < 4 + len {
                        break;
                    }
                    let body = self.buf[4..4 + len].to_vec();
                    self.buf.drain(0..4 + len);
                    let val: Value = serde_json::from_slice(&body)
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                    self.store.lock().unwrap().push(val);
                }
                Ok(data.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        Arc::new(Mutex::new(Box::new(Sink {
            buf: Vec::new(),
            store,
        })))
    }
    fn messages(&self) -> Vec<Value> {
        self.0.lock().unwrap().clone()
    }
    fn wait_for<F>(&self, timeout: Duration, mut pred: F) -> bool
    where
        F: FnMut(&[Value]) -> bool,
    {
        let start = Instant::now();
        while start.elapsed() < timeout {
            let msgs = self.messages();
            if pred(&msgs) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        false
    }
}

// ============================================================================
// Category 1: host.py parity PBT invariants
// ============================================================================
#[test]
fn pbt_progress_tracker_monotonic_and_bounded() {
    let mut rng = Rng(201);
    let kinds = ["frag", "bytes", "est", "finished", "malformed", "noise", "na"];
    let fmts = ["137", "140", "22"];

    for run in 0..250 {
        let dual = rng.chance(65);
        let mut lines = Vec::new();
        if dual {
            lines.push("streams:137|140".to_string());
        } else {
            lines.push(rng.pick(&["streams:22|NA", "streams:NA|NA", ""]).to_string());
        }
        let n = rng.range(1, 35);
        for _ in 0..n {
            let kind = *rng.pick(&kinds);
            let fmt = *rng.pick(&fmts);
            match kind {
                "frag" => {
                    let cnt = if rng.chance(20) { 0 } else { rng.range(1, 50) };
                    let idx = rng.irange(-5, 60);
                    lines.push(format!("progress:{fmt}|downloading|{idx}|{cnt}|NA|NA|NA"));
                }
                "bytes" => {
                    let total = if rng.chance(20) { 0 } else { rng.range(1, 10_000_000) };
                    let dl = rng.range(0, 12_000_000);
                    lines.push(format!("progress:{fmt}|downloading|NA|NA|{dl}|{total}|NA"));
                }
                "est" => {
                    let est = if rng.chance(20) { 0 } else { rng.range(1, 10_000_000) };
                    let dl = rng.range(0, 12_000_000);
                    lines.push(format!("progress:{fmt}|downloading|NA|NA|{dl}|NA|{est}"));
                }
                "finished" => lines.push(format!("progress:{fmt}|finished|NA|NA|NA|NA|NA")),
                "na" => lines.push(format!("progress:{fmt}|downloading|NA|NA|NA|NA|NA")),
                "malformed" => lines.push(format!("progress:{fmt}|too|few")),
                _ => lines.push(rng.pick(&["[info] downloading", "WARNING: retry", "random line"]).to_string()),
            }
        }

        let mut tracker = ProgressTracker::new();
        let mut emitted: Vec<u8> = Vec::new();
        for line in &lines {
            let (handled, pct) = tracker.feed(line);
            let stripped = line.trim();
            if stripped.starts_with("streams:") || stripped.starts_with("progress:") {
                assert!(handled, "run {run} should handle {line}");
            } else {
                assert!(!handled && pct.is_none(), "run {run} noise {line}");
            }
            if let Some(p) = pct {
                assert!(p <= 99, "run {run} out of bounds: {p}");
                if let Some(&prev) = emitted.last() {
                    assert!(p > prev, "run {run} regressed/repeated: {prev} -> {p}");
                }
                if dual && stripped.starts_with("progress:137|") {
                    assert!(p <= 89, "run {run} stream 0 > 89: {p}");
                }
                if dual && stripped.starts_with("progress:140|") {
                    assert!((90..=99).contains(&p), "run {run} stream 1 not in 90..=99: {p}");
                }
                emitted.push(p);
            }
        }
    }

    // Also verify Python's truthiness fallback: total_bytes == 0 falls back to total_bytes_estimate.
    let mut tracker = ProgressTracker::new();
    let (_, pct) = tracker.feed("progress:22|downloading|NA|NA|500|0|1000");
    assert_eq!(pct, Some(50));
}

#[test]
fn pbt_parse_path_property() {
    let mut rng = Rng(202);
    let alpha = b"abcdefghijklmnopqrstuvwxyz0123456789";
    for _ in 0..200 {
        let is_file = rng.chance(60);
        let pad_l = " ".repeat(rng.range(0, 3));
        let pad_r = *rng.pick(&["", "\n", "\r\n", "  \n"]);
        if is_file {
            let body = format!("C:\\Users\\demo\\Downloads\\{} 视频.mp4", rng.str_from(2, 12, alpha));
            assert_eq!(parse_path(&format!("{pad_l}file:{body}{pad_r}")), Some(body));
        } else {
            let prefix = *rng.pick(&["[download] ", "progress:", "streams:", "path:", ""]);
            let line = format!("{pad_l}{prefix}{}{pad_r}", rng.str_from(0, 15, alpha));
            assert_eq!(parse_path(&line), None);
        }
    }
}

#[test]
fn pbt_format_download_error_property() {
    let mut rng = Rng(203);
    let alpha = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let network = [
        "unable to download video data",
        "connection reset",
        "timed out",
        "remote end closed",
        "fragment",
    ];
    let kinds = ["bili_root", "bili_sub", "bili_tv", "lookalike", "other"];
    for _ in 0..200 {
        let kind = *rng.pick(&kinds);
        let host = match kind {
            "bili_root" => "bilibili.com".to_string(),
            "bili_sub" => format!("{}.bilibili.com", rng.str_from(2, 5, alpha)),
            "bili_tv" => format!("{}.bilibili.tv", rng.str_from(2, 5, alpha)),
            "lookalike" => format!("{}bilibili.com", rng.str_from(2, 5, alpha)),
            _ => format!("{}.example.com", rng.str_from(3, 8, alpha)),
        };
        let is_net = rng.chance(50);
        let msg = if is_net {
            let mut kw = (*rng.pick(&network)).to_string();
            if rng.chance(50) {
                kw = kw.to_uppercase();
            }
            format!("ERROR: {} {kw} {}", rng.str_from(2, 8, alpha), rng.str_from(2, 8, alpha))
        } else {
            format!("ERROR: HTTP 403 forbidden {}", rng.str_from(2, 8, alpha))
        };
        let url = format!("https://{host}/video/BV1xx");
        let got = format_download_error(&url, &msg);
        let is_bili = matches!(kind, "bili_root" | "bili_sub" | "bili_tv");
        if is_bili && is_net {
            assert_eq!(got, "媒体 CDN 连接失败");
        } else {
            assert_eq!(got, msg);
        }
    }
}

#[test]
fn pbt_download_args_and_header_sanitization() {
    let mut rng = Rng(204);
    let alpha = b"abcdefghijklmnopqrstuvwxyz0123456789";
    for _ in 0..150 {
        let exe = format!("C:\\tools\\{}\\yt-dlp.exe", rng.str_from(3, 8, alpha));
        let ffmpeg = format!("C:\\tools\\{}", rng.str_from(3, 8, alpha));
        let out_dir = format!("C:\\Users\\{}\\Downloads", rng.str_from(3, 8, alpha));
        let tmp_dir = format!("C:\\Temp\\{}", rng.str_from(3, 8, alpha));
        let url = format!("https://{}.com/watch?v={}", rng.str_from(3, 8, alpha), rng.str_from(4, 10, alpha));
        let args = download_args(&exe, &ffmpeg, &out_dir, &tmp_dir, &url);
        let pos = |k: &str| args.iter().position(|x| x == k).unwrap();
        assert_eq!(args[0], exe);
        assert_eq!(args.last().unwrap(), &url);
        assert!(args.iter().any(|x| x == "--no-playlist"));
        assert!(!args.iter().any(|x| x == "--cookies-from-browser"));
        assert_eq!(args[pos("-f") + 1], "bv*+ba/b");
        assert_eq!(args[pos("--remux-video") + 1], "mp4");
        assert_eq!(args[pos("-N") + 1], "8");
        assert_eq!(args[pos("--ffmpeg-location") + 1], ffmpeg);
        assert!(args.iter().any(|x| x == &format!("home:{out_dir}")));
        assert!(args.iter().any(|x| x == &format!("temp:{tmp_dir}")));
        assert_eq!(
            args[pos("--plugin-dirs") + 1],
            Path::new(&ffmpeg).join("yt-dlp-plugins").to_string_lossy()
        );
    }

    let hdrs = RequestHeaders {
        referer: Some("https://example.com/\r\nX-Inject: 1".to_string()),
        user_agent: Some("DemoUA/1.0".to_string()),
        origin: None,
        cookie: Some("  ".to_string()),
    };
    let args = build_download_args(
        "yt-dlp.exe",
        Some("C:\\bin"),
        Some("C:\\plugins"),
        "C:\\out",
        "C:\\tmp",
        "https://example.com/v",
        Some("1080p"),
        true,
        Some("%(title).150B.%(ext)s"),
        Some(hdrs),
    );
    let pos = |k: &str| args.iter().position(|x| x == k).unwrap();
    assert_eq!(args[pos("--remux-video") + 1], "mkv");
    assert!(args[pos("-f") + 1].contains("height<=1080"));
    assert!(args.iter().any(|x| x == "Referer: https://example.com/X-Inject: 1"));
    assert!(args.iter().any(|x| x == "User-Agent: DemoUA/1.0"));
    assert!(!args.iter().any(|x| x.starts_with("Cookie:")));
    assert_eq!(args[pos("--encoding") + 1], "utf-8");
    assert!(args.iter().any(|x| x == "--force-overwrites"));
}

#[test]
fn quality_distinct_output_templates_and_force_overwrites() {
    let args_best = build_download_args(
        "yt-dlp.exe",
        Some("C:\\bin"),
        None,
        "C:\\out",
        "C:\\tmp",
        "https://www.bilibili.com/video/BV1JfSLzQETH",
        Some("best"),
        false,
        None,
        None,
    );
    let args_480 = build_download_args(
        "yt-dlp.exe",
        Some("C:\\bin"),
        None,
        "C:\\out",
        "C:\\tmp",
        "https://www.bilibili.com/video/BV1JfSLzQETH",
        Some("480p"),
        false,
        None,
        None,
    );
    let out_of = |a: &[String]| a[a.iter().position(|x| x == "-o").unwrap() + 1].clone();
    assert_eq!(out_of(&args_best), "%(title).150B [%(id)s].%(ext)s");
    assert_eq!(out_of(&args_480), "%(title).140B [%(id)s] [480p].%(ext)s");
    assert_ne!(out_of(&args_best), out_of(&args_480));
    assert!(args_best.iter().any(|x| x == "--force-overwrites"));
    assert!(args_480.iter().any(|x| x == "--force-overwrites"));

    // Custom Smart Naming rule without {quality} appends [480p], while rule with {quality} does not duplicate it.
    let settings = Settings::default();
    let rule_no_q = vec![NamingRule {
        id: "r1".into(),
        enabled: true,
        domain: "bilibili.com".into(),
        regex: None,
        template: "{title} [{id}]".into(),
        subdir: None,
    }];
    let (_, tpl_480) = resolve_download_target(
        "https://www.bilibili.com/video/BV1JfSLzQETH",
        "Demo",
        Some("480p"),
        &rule_no_q,
        &settings,
    );
    let (_, tpl_best) = resolve_download_target(
        "https://www.bilibili.com/video/BV1JfSLzQETH",
        "Demo",
        Some("best"),
        &rule_no_q,
        &settings,
    );
    assert_eq!(tpl_480.as_deref(), Some("Demo [BV1JfSLzQETH] [480p].%(ext)s"));
    assert_eq!(tpl_best.as_deref(), Some("Demo [BV1JfSLzQETH].%(ext)s"));

    let rule_with_q = vec![NamingRule {
        id: "r2".into(),
        enabled: true,
        domain: "bilibili.com".into(),
        regex: None,
        template: "{title}-{quality}".into(),
        subdir: None,
    }];
    let (_, tpl_q) = resolve_download_target(
        "https://www.bilibili.com/video/BV1JfSLzQETH",
        "Demo",
        Some("720p"),
        &rule_with_q,
        &settings,
    );
    assert_eq!(tpl_q.as_deref(), Some("Demo-720p.%(ext)s"));
}

#[test]
fn prune_and_show_remove_done_tasks_when_file_deleted_externally() {
    struct InstantFileRunner {
        dir: PathBuf,
    }
    impl TaskRunner for InstantFileRunner {
        fn run(&self, spec: &TaskSpec, _cb: TaskCallbacks<'_>) -> RunOutcome {
            let file = self.dir.join(format!("{}.mp4", spec.task_id));
            fs::write(&file, b"media-bytes").unwrap();
            RunOutcome::Done {
                path: file.to_string_lossy().into_owned(),
            }
        }
    }

    let tmp = TempDir::new("prune-ext-del");
    let store = Store::load(tmp.path().to_path_buf());
    let cap = CaptureWriter::default();
    let app = HostApp::new(
        store,
        cap.shared(),
        Arc::new(InstantFileRunner {
            dir: tmp.path().to_path_buf(),
        }),
    );

    // Download two files to completion.
    app.handle_request(&json!({"reqId": "d1", "action": "download", "taskId": "k1", "url": "https://example.com/1"}));
    app.handle_request(&json!({"reqId": "d2", "action": "download", "taskId": "k2", "url": "https://example.com/2"}));
    assert!(cap.wait_for(Duration::from_secs(3), |msgs| {
        ["k1", "k2"].iter().all(|id| {
            msgs.iter().any(|m| {
                m["type"] == "event" && m["event"] == "task_update" && m["taskId"] == *id && m["state"] == "done"
            })
        })
    }));

    let f1 = tmp.path().join("k1.mp4");
    let f2 = tmp.path().join("k2.mp4");
    assert!(f1.exists() && f2.exists());

    // 1. Delete f1 externally -> prune removes k1 from both history AND tasks, and emits history_update + state_snapshot.
    fs::remove_file(&f1).unwrap();
    let before_prune = cap.messages().len();
    app.handle_request(&json!({"reqId": "pr1", "action": "prune"}));
    let after_prune = &cap.messages()[before_prune..];
    let pr_resp = after_prune.iter().find(|m| m["reqId"] == "pr1").unwrap();
    assert_eq!(pr_resp["missing"].as_array().unwrap().len(), 1);
    assert_eq!(pr_resp["history"].as_array().unwrap().len(), 1);
    assert_eq!(pr_resp["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(pr_resp["tasks"][0]["taskId"], "k2");
    assert!(after_prune.iter().any(|m| m["type"] == "event" && m["event"] == "history_update"));
    assert!(after_prune.iter().any(|m| m["type"] == "event" && m["event"] == "state_snapshot" && m["tasks"].as_array().unwrap().len() == 1));

    // 2. Delete f2 externally -> show returns missing, drops k2 from history AND tasks, and emits history_update + state_snapshot.
    fs::remove_file(&f2).unwrap();
    let before_show = cap.messages().len();
    app.handle_request(&json!({"reqId": "sh2", "action": "show", "path": f2.to_string_lossy()}));
    let after_show = &cap.messages()[before_show..];
    let sh_resp = after_show.iter().find(|m| m["reqId"] == "sh2").unwrap();
    assert_eq!(sh_resp["state"], "missing");
    assert!(after_show.iter().any(|m| m["type"] == "event" && m["event"] == "history_update" && m["history"].as_array().unwrap().is_empty()));
    assert!(after_show.iter().any(|m| m["type"] == "event" && m["event"] == "state_snapshot" && m["tasks"].as_array().unwrap().is_empty()));

    app.shutdown();
}

#[test]
fn decode_subprocess_line_handles_utf8_emoji_and_gbk_fallback() {
    let utf8_sample = "file:C:\\downloads\\税率飙到36%🔥 [BV1JfSLzQETH].mp4\r\n";
    assert_eq!(
        vcatch_host::platform::decode_subprocess_line(utf8_sample.as_bytes()),
        utf8_sample
    );
    // Exact raw GBK/CP936 bytes emitted by frozen yt-dlp.exe without --encoding utf-8.
    let gbk_title: &[u8] = b"file:\xcb\xb0\xc2\xca\xec\xad\xb5\xbd36%\xbb\xb9\xb2\xbb\xb3\xb7\xcd\xcb\xa3\xbf\n";
    let decoded = vcatch_host::platform::decode_subprocess_line(gbk_title);
    assert_eq!(decoded, "file:税率飙到36%还不撤退？\n");
    // Ensure non-empty invalid UTF-8 never crashes or emits replacement char when CP_ACP is CP936.
    assert!(!decoded.contains('\u{FFFD}'));
}

#[test]
fn pbt_find_extension_ids_and_stale_sibling_regression() {
    let mut rng = Rng(205);
    let ext_alpha = b"abcdefghijklmnop";
    let bad_alpha = b"qrstuvwxyz0123456789";

    for _ in 0..80 {
        let tmp = TempDir::new("ext-ids");
        let root = tmp.path();
        let mut expected = BTreeSet::new();
        let num_profiles = rng.range(1, 3);
        let mut profiles = vec!["Default".to_string()];
        for i in 1..=num_profiles {
            profiles.push(format!("Profile {i}"));
        }
        for prof in profiles {
            let pref_name = *rng.pick(&["Preferences", "Secure Preferences"]);
            let pdir = root.join(&prof);
            fs::create_dir_all(&pdir).unwrap();
            let pref_file = pdir.join(pref_name);
            if rng.chance(20) {
                fs::write(&pref_file, "{corrupt json").unwrap();
                continue;
            }
            let mut ext_settings = serde_json::Map::new();
            for idx in 0..rng.range(1, 5) {
                let valid_id = rng.chance(70);
                let ext_id = if valid_id {
                    rng.str_from(32, 32, ext_alpha)
                } else {
                    rng.str_from(10, 35, bad_alpha)
                };
                let is_vcatch = rng.chance(50);
                let name = if is_vcatch { "vcatch" } else { "other-ext" };
                match *rng.pick(&["inline", "disk", "missing_disk"]) {
                    "inline" => {
                        ext_settings.insert(ext_id.clone(), json!({ "manifest": { "name": name } }));
                        if valid_id && is_vcatch {
                            expected.insert(ext_id);
                        }
                    }
                    "disk" => {
                        let edir = root.join("exts").join(format!("{prof}_{idx}_{}", &ext_id[..8]));
                        fs::create_dir_all(&edir).unwrap();
                        fs::write(edir.join("manifest.json"), json!({ "name": name }).to_string()).unwrap();
                        ext_settings.insert(ext_id.clone(), json!({ "path": edir.to_string_lossy() }));
                        if valid_id && is_vcatch {
                            expected.insert(ext_id);
                        }
                    }
                    _ => {
                        ext_settings.insert(
                            ext_id,
                            json!({ "path": root.join("missing").to_string_lossy() }),
                        );
                    }
                }
            }
            fs::write(
                &pref_file,
                json!({ "extensions": { "settings": ext_settings } }).to_string(),
            )
            .unwrap();
        }
        let got = find_extension_ids(root);
        let want: Vec<String> = expected.into_iter().collect();
        assert_eq!(got, want);
    }

    // Stale sibling extension path regression.
    let tmp = TempDir::new("ext-stale");
    let pdir = tmp.path().join("Default");
    fs::create_dir_all(&pdir).unwrap();
    let vcatch_id = "b".repeat(32);
    fs::write(
        pdir.join("Preferences"),
        json!({
            "extensions": {
                "settings": {
                    "a".repeat(32): { "path": tmp.path().join("deleted-unpacked-ext").to_string_lossy() },
                    vcatch_id.clone(): { "manifest": { "name": "vcatch" } },
                }
            }
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(find_extension_ids(tmp.path()), vec![vcatch_id]);

    // Native Messaging host argv detection (NO host.bat required!).
    assert!(is_host_mode(&["vcatch-host.exe".into(), "chrome-extension://abcdefghijklmnopabcdefghijklmnop/".into()]));
    assert!(is_host_mode(&["vcatch-host.exe".into(), "--host".into()]));
    assert!(!is_host_mode(&["vcatch-host.exe".into()]));
    assert!(!is_host_mode(&["vcatch-host.exe".into(), "--install-silent".into()]));
}

// ============================================================================
// Category 2: Smart Naming edge cases
// ============================================================================
#[test]
fn smartnaming_sanitization_rules_and_dedup() {
    assert_eq!(sanitize_segment("a<b>c:d\"e/f\\g|h?i*j\x01\x02. . ", 150), "a_b_c_d_e_f_g_h_i_j__");
    assert_eq!(sanitize_segment("CON", 150), "_CON");
    assert_eq!(sanitize_segment("nul.txt", 150), "_nul.txt");
    assert_eq!(sanitize_segment("com1", 150), "_com1");
    assert_eq!(sanitize_segment("lpt9.mp4", 150), "_lpt9.mp4");
    assert_eq!(sanitize_segment("   ...   ", 150), "video");
    let cjk = "测试标题".repeat(60);
    assert_eq!(sanitize_segment(&cjk, 150).chars().count(), 150);

    assert_eq!(
        sanitize_subdir("../../Windows\\System32/demo:dir"),
        PathBuf::from("Windows").join("System32").join("demo_dir")
    );
    assert_eq!(date_from_days(0), "1970-01-01");
    assert_eq!(date_from_days(20_089), "2025-01-01");

    let tmp = TempDir::new("naming");
    fs::write(tmp.path().join("demo.mp4"), b"1").unwrap();
    fs::write(tmp.path().join("demo (1).mp4"), b"2").unwrap();
    assert_eq!(
        deduplicate_path(tmp.path(), "demo.mp4"),
        tmp.path().join("demo (2).mp4")
    );

    let rules = vec![
        NamingRule {
            id: "bad-regex".into(),
            enabled: true,
            domain: "bilibili.com".into(),
            regex: Some("[unclosed".into()),
            template: "BAD".into(),
            subdir: None,
        },
        NamingRule {
            id: "bili".into(),
            enabled: true,
            domain: "bilibili.com".into(),
            regex: Some(r"BV1\w+".into()),
            template: "[{host}] {title} ({id}) {quality}".into(),
            subdir: Some("B站/../合集".into()),
        },
    ];
    let settings = Settings::default();
    let preview = smartnaming::preview_name(
        "https://www.bilibili.com/video/BV1xx411c7mD",
        "标题:测试?",
        Some("mp4"),
        Some("1080p"),
        &rules,
        &settings,
        tmp.path(),
    );
    assert_eq!(preview.matched_rule.as_deref(), Some("bili"));
    assert_eq!(preview.subdir, PathBuf::from("B站").join("合集").to_string_lossy());
    assert_eq!(preview.filename, "[www.bilibili.com] 标题_测试_ (BV1xx411c7mD) 1080p.mp4");

    // Empty title preserves %(title).150B placeholder for yt-dlp.
    let (_out, tpl) = resolve_download_target(
        "https://www.bilibili.com/video/BV1xx411c7mD",
        "",
        Some("best"),
        &rules,
        &settings,
    );
    assert!(tpl.unwrap().contains("%(title).150B"));
}

// ============================================================================
// Category 3: Atomic store + Native Messaging framing round-trip
// ============================================================================
#[test]
fn atomic_store_and_native_framing_round_trip() {
    let tmp = TempDir::new("store");
    let mut store = Store::load(tmp.path().to_path_buf());
    assert_eq!(store.settings.max_concurrent, 10);

    store.settings.merge_patch(&json!({ "max_concurrent": 99, "theme": "dark", "blocked_domains": [" Ads.Example.com "] }));
    assert_eq!(store.settings.max_concurrent, 20);
    assert_eq!(store.settings.blocked_domains, vec!["ads.example.com"]);
    store.settings.merge_patch(&json!({ "max_concurrent": -5 }));
    assert_eq!(store.settings.max_concurrent, 1);
    store.settings.merge_patch(&json!({ "max_concurrent": 10 }));
    store.save_settings().unwrap();

    let kept = tmp.path().join("ok.mp4");
    fs::write(&kept, b"video").unwrap();
    store
        .append_history(HistoryItem {
            path: tmp.path().join("gone.mp4").to_string_lossy().into_owned(),
            title: "gone".into(),
            ..Default::default()
        })
        .unwrap();
    store
        .append_history(HistoryItem {
            path: kept.to_string_lossy().into_owned(),
            title: "kept".into(),
            ..Default::default()
        })
        .unwrap();

    // Corrupt rules.json must fall back safely.
    fs::write(tmp.path().join("rules.json"), b"{bad").unwrap();
    let mut reloaded = Store::load(tmp.path().to_path_buf());
    assert_eq!(reloaded.settings.theme, "dark");
    assert!(reloaded.rules.is_empty());
    let missing = reloaded.prune_missing_history().unwrap();
    assert_eq!(missing.len(), 1);
    assert_eq!(reloaded.history.len(), 1);

    // No stray .tmp files left behind.
    let leftover: Vec<_> = fs::read_dir(tmp.path())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftover.is_empty());

    // 4-byte LE framing round-trip with Unicode.
    let mut wire = Vec::new();
    let m1 = json!({"reqId": "r1", "action": "ping", "note": "中文测试"});
    let m2 = json!({"reqId": "r2", "action": "get_state"});
    write_message(&mut wire, &m1).unwrap();
    write_message(&mut wire, &m2).unwrap();
    let mut cursor = Cursor::new(wire);
    assert_eq!(read_message(&mut cursor).unwrap(), Some(m1));
    assert_eq!(read_message(&mut cursor).unwrap(), Some(m2));
    assert_eq!(read_message(&mut cursor).unwrap(), None);
}

// ============================================================================
// Category 4: 10-concurrent queue scheduling, cancellation, and actions
// ============================================================================
struct ControlledRunner {
    gate: Arc<(Mutex<(usize, usize, bool)>, Condvar)>,
    out_dir: PathBuf,
}

impl TaskRunner for ControlledRunner {
    fn run(&self, spec: &TaskSpec, mut cb: TaskCallbacks<'_>) -> RunOutcome {
        {
            let (lock, cvar) = &*self.gate;
            let mut st = lock.lock().unwrap();
            st.0 += 1;
            if st.0 > st.1 {
                st.1 = st.0;
            }
            cvar.notify_all();
        }
        (cb.on_progress)(25);
        let start = Instant::now();
        loop {
            if (cb.is_cancelled)() {
                let (lock, cvar) = &*self.gate;
                let mut st = lock.lock().unwrap();
                st.0 -= 1;
                cvar.notify_all();
                return RunOutcome::Stopped;
            }
            {
                let (lock, _) = &*self.gate;
                if lock.lock().unwrap().2 {
                    break;
                }
            }
            if start.elapsed() > Duration::from_secs(5) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        (cb.on_progress)(95);
        let file = self.out_dir.join(format!("{}.mp4", spec.task_id));
        let _ = fs::write(&file, b"ok");
        {
            let (lock, cvar) = &*self.gate;
            let mut st = lock.lock().unwrap();
            st.0 -= 1;
            cvar.notify_all();
        }
        RunOutcome::Done {
            path: file.to_string_lossy().into_owned(),
        }
    }
}

#[test]
fn host_10_concurrent_queue_scheduling_and_all_actions() {
    let tmp = TempDir::new("host-queue");
    let store = Store::load(tmp.path().to_path_buf());
    let cap = CaptureWriter::default();
    let gate = Arc::new((Mutex::new((0usize, 0usize, false)), Condvar::new()));
    let runner = Arc::new(ControlledRunner {
        gate: gate.clone(),
        out_dir: tmp.path().to_path_buf(),
    });
    let app = HostApp::new(store, cap.shared(), runner);

    // Invalid URL rejected.
    app.handle_request(&json!({"reqId": "bad", "action": "download", "url": "javascript:alert(1)"}));
    assert!(cap.messages().iter().any(|m| m["reqId"] == "bad" && m["ok"] == false && m["message"] == "无效网页地址"));

    // Submit 13 tasks: first 10 downloading immediately, last 3 queued.
    for i in 1..=13 {
        app.handle_request(&json!({
            "reqId": format!("d{i}"),
            "action": "download",
            "taskId": format!("t{i}"),
            "url": format!("https://example.com/v/{i}"),
            "title": format!("Video {i}")
        }));
    }
    let msgs = cap.messages();
    for i in 1..=10 {
        let resp = msgs.iter().find(|m| m["reqId"] == format!("d{i}")).unwrap();
        assert_eq!(resp["state"], "downloading", "task {i} should start immediately");
    }
    for i in 11..=13 {
        let resp = msgs.iter().find(|m| m["reqId"] == format!("d{i}")).unwrap();
        assert_eq!(resp["state"], "queued", "task {i} should queue");
    }

    // Wait until all 10 active workers are inside ControlledRunner.
    {
        let (lock, cvar) = &*gate;
        let st = cvar
            .wait_timeout_while(lock.lock().unwrap(), Duration::from_secs(3), |s| s.0 < 10)
            .unwrap()
            .0;
        assert_eq!(st.0, 10);
        assert_eq!(st.1, 10);
    }

    // Cancel queued task t12 before releasing gate.
    app.handle_request(&json!({"reqId": "s12", "action": "stop", "taskId": "t12"}));
    assert!(cap.messages().iter().any(|m| m["reqId"] == "s12" && m["state"] == "stopped"));

    // Release gate so t1..t10 finish and t11, t13 drain automatically.
    {
        let (lock, cvar) = &*gate;
        lock.lock().unwrap().2 = true;
        cvar.notify_all();
    }

    let ok = cap.wait_for(Duration::from_secs(5), |msgs| {
        let done_count = (1..=13)
            .filter(|i| *i != 12)
            .filter(|i| {
                msgs.iter().any(|m| {
                    m["type"] == "event"
                        && m["event"] == "task_update"
                        && m["taskId"] == format!("t{i}")
                        && m["state"] == "done"
                })
            })
            .count();
        done_count == 12
    });
    assert!(ok, "expected 12 tasks to reach done");
    assert_eq!(gate.0.lock().unwrap().1, 10, "peak concurrency must not exceed 10");
    assert!(cap.messages().iter().any(|m| m["type"] == "event" && m["event"] == "history_update"));
    assert!(!cap.messages().iter().any(|m| {
        m["type"] == "event" && m["event"] == "task_update" && m["taskId"] == "t12" && m["state"] == "done"
    }));

    // Verify core management actions.
    app.handle_request(&json!({"reqId": "ping", "action": "ping"}));
    app.handle_request(&json!({"reqId": "state", "action": "get_state"}));
    app.handle_request(&json!({"reqId": "clr", "action": "clear_completed"}));
    app.handle_request(&json!({"reqId": "rules", "action": "update_rules", "rules": [{"id":"r1","enabled":true,"domain":"example.com","template":"{title}-{id}"}]}));
    app.handle_request(&json!({"reqId": "prev", "action": "preview_name", "url": "https://example.com/v/99", "title": "Hello", "ext": "mp4"}));
    let gone = tmp.path().join("nope.mp4");
    app.handle_request(&json!({"reqId": "ex", "action": "exists", "paths": [gone.to_string_lossy()]}));
    app.handle_request(&json!({"reqId": "op", "action": "open", "path": gone.to_string_lossy()}));
    let t1_file = tmp.path().join("t1.mp4");
    assert!(t1_file.exists());
    app.handle_request(&json!({"reqId": "del", "action": "delete", "path": t1_file.to_string_lossy()}));
    assert!(!t1_file.exists());
    app.handle_request(&json!({"reqId": "ch", "action": "clear_history"}));

    let msgs = cap.messages();
    assert!(msgs.iter().any(|m| m["reqId"] == "ping" && m["state"] == "ready" && m["max_concurrent"] == 10));
    assert!(msgs.iter().any(|m| m["reqId"] == "state" && m["history"].as_array().unwrap().len() == 12));
    assert!(msgs.iter().any(|m| m["reqId"] == "clr" && m["tasks"].as_array().unwrap().is_empty()));
    assert!(msgs.iter().any(|m| m["reqId"] == "prev" && m["filename"] == "Hello-99.mp4"));
    assert!(msgs.iter().any(|m| m["reqId"] == "ex" && m["missing"].as_array().unwrap().len() == 1));
    assert!(msgs.iter().any(|m| m["reqId"] == "op" && m["state"] == "missing"));
    assert!(msgs.iter().any(|m| m["reqId"] == "ch" && m["history"].as_array().unwrap().is_empty()));

    app.shutdown();
}

#[test]
fn host_update_settings_raises_concurrency_and_wakes_queue() {
    let tmp = TempDir::new("host-raise");
    let mut store = Store::load(tmp.path().to_path_buf());
    store.settings.max_concurrent = 1;
    let cap = CaptureWriter::default();
    let gate = Arc::new((Mutex::new((0usize, 0usize, false)), Condvar::new()));
    let app = HostApp::new(
        store,
        cap.shared(),
        Arc::new(ControlledRunner {
            gate: gate.clone(),
            out_dir: tmp.path().to_path_buf(),
        }),
    );
    app.handle_request(&json!({"reqId": "1", "action": "download", "taskId": "a", "url": "https://example.com/a"}));
    app.handle_request(&json!({"reqId": "2", "action": "download", "taskId": "b", "url": "https://example.com/b"}));
    assert_eq!(cap.messages().iter().find(|m| m["reqId"] == "2").unwrap()["state"], "queued");

    app.handle_request(&json!({"reqId": "up", "action": "update_settings", "settings": {"max_concurrent": 3, "download_dir": tmp.path().to_string_lossy()}}));
    {
        let msgs = cap.messages();
        let up_resp = msgs.iter().find(|m| m["reqId"] == "up").unwrap();
        assert_eq!(up_resp["downloads_dir"], tmp.path().to_string_lossy().as_ref());
        let up_evt = msgs.iter().find(|m| m["type"] == "event" && m["event"] == "settings_update").unwrap();
        assert_eq!(up_evt["downloads_dir"], tmp.path().to_string_lossy().as_ref());
    }
    {
        let (lock, cvar) = &*gate;
        let st = cvar
            .wait_timeout_while(lock.lock().unwrap(), Duration::from_secs(3), |s| s.0 < 2)
            .unwrap()
            .0;
        assert_eq!(st.0, 2, "raising max_concurrent should immediately start queued task");
    }
    {
        let (lock, cvar) = &*gate;
        lock.lock().unwrap().2 = true;
        cvar.notify_all();
    }
    app.shutdown();
}

// ============================================================================
// Category 5: Windows Job Object process-tree kill on stop
// ============================================================================
#[cfg(windows)]
#[test]
fn job_object_kills_entire_process_tree_on_stop() {
    struct TreeRunner {
        pid_file: PathBuf,
    }
    impl TaskRunner for TreeRunner {
        fn run(&self, spec: &TaskSpec, mut cb: TaskCallbacks<'_>) -> RunOutcome {
            let script = format!(
                "$c = Start-Process powershell.exe -ArgumentList '-NoProfile','-Command','Start-Sleep 60' -PassThru -WindowStyle Hidden; \
                 Set-Content -Path '{}' -Value \"$PID,$($c.Id)\"; \
                 Start-Sleep 60",
                self.pid_file.to_string_lossy().replace('\'', "''")
            );
            let args = vec![
                "powershell.exe".to_string(),
                "-NoProfile".to_string(),
                "-Command".to_string(),
                script,
            ];
            run_subprocess_with_job(&args, &spec.url, &mut cb)
        }
    }

    fn pid_alive(pid: u32) -> bool {
        let out = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .ok();
        match out {
            Some(o) => String::from_utf8_lossy(&o.stdout).contains(&pid.to_string()),
            None => false,
        }
    }

    let tmp = TempDir::new("job-kill");
    let pid_file = tmp.path().join("pids.txt");
    let store = Store::load(tmp.path().to_path_buf());
    let cap = CaptureWriter::default();
    let app = HostApp::new(
        store,
        cap.shared(),
        Arc::new(TreeRunner {
            pid_file: pid_file.clone(),
        }),
    );

    app.handle_request(&json!({
        "reqId": "tree",
        "action": "download",
        "taskId": "tree1",
        "url": "https://example.com/tree"
    }));

    // Wait until both parent and grandchild PIDs are recorded.
    let deadline = Instant::now() + Duration::from_secs(10);
    let (parent_pid, child_pid) = loop {
        if let Ok(text) = fs::read_to_string(&pid_file) {
            let parts: Vec<&str> = text.trim().split(',').collect();
            if parts.len() == 2 {
                if let (Ok(p), Ok(c)) = (parts[0].parse::<u32>(), parts[1].parse::<u32>()) {
                    break (p, c);
                }
            }
        }
        assert!(Instant::now() < deadline, "timed out waiting for spawned process tree PIDs");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(pid_alive(parent_pid));
    assert!(pid_alive(child_pid));

    app.handle_request(&json!({"reqId": "stop-tree", "action": "stop", "taskId": "tree1"}));
    assert!(cap.wait_for(Duration::from_secs(5), |msgs| {
        msgs.iter().any(|m| {
            m["type"] == "event" && m["event"] == "task_update" && m["taskId"] == "tree1" && m["state"] == "stopped"
        })
    }));

    let kill_deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < kill_deadline {
        if !pid_alive(parent_pid) && !pid_alive(child_pid) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!pid_alive(parent_pid), "parent pid {parent_pid} still alive");
    assert!(!pid_alive(child_pid), "child pid {child_pid} still alive");
    app.shutdown();
}

// ============================================================================
// Category 6: Persistent Native Messaging loop over in-memory streams
// ============================================================================
#[test]
fn persistent_native_messaging_loop_handles_multiple_requests() {
    let tmp = TempDir::new("nm-loop");
    let mut input = Vec::new();
    write_message(&mut input, &json!({"reqId": "1", "action": "ping"})).unwrap();
    write_message(&mut input, &json!({"reqId": "2", "action": "get_state"})).unwrap();
    let cap = CaptureWriter::default();
    let mut cursor = Cursor::new(input);
    run_host_io(
        &mut cursor,
        cap.shared(),
        Store::load(tmp.path().to_path_buf()),
        Arc::new(vcatch_host::host::YtDlpRunner),
    )
    .unwrap();
    let msgs = cap.messages();
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0]["reqId"], "1");
    assert_eq!(msgs[0]["state"], "ready");
    assert_eq!(msgs[1]["reqId"], "2");
    assert_eq!(msgs[1]["state"], "ready");
}

// ============================================================================
// Category 7: Bundle zstd pack + extract-once stub stripping + lookup order
// ============================================================================
#[test]
fn bundle_pack_and_extract_once_strips_trailer() {
    let tmp = TempDir::new("bundle");
    let stub_bytes = b"FAKE_STUB_EXE_CONTENT_2026".repeat(50);
    let stub_exe = tmp.path().join("vcatch-host-lite.exe");
    fs::write(&stub_exe, &stub_bytes).unwrap();

    let bin_dir = tmp.path().join("src_bin");
    fs::create_dir_all(&bin_dir).unwrap();
    fs::write(bin_dir.join("yt-dlp.exe"), b"YTDLP_BIN_DATA".repeat(20)).unwrap();
    fs::write(bin_dir.join("ffmpeg.exe"), b"FFMPEG_BIN_DATA".repeat(40)).unwrap();
    fs::write(bin_dir.join("ffprobe.exe"), b"FFPROBE_BIN_DATA".repeat(30)).unwrap();

    let plugins_dir = tmp.path().join("src_plugins");
    let ext_dir = plugins_dir.join("vcatch").join("yt_dlp_plugins").join("extractor");
    fs::create_dir_all(ext_dir.join("__pycache__")).unwrap();
    fs::write(ext_dir.join("bilibili_cdn.py"), b"# bili").unwrap();
    fs::write(ext_dir.join("mrds.py"), b"# mrds").unwrap();
    fs::write(ext_dir.join("__pycache__").join("mrds.cpython-312.pyc"), b"pyc").unwrap();

    let packed_exe = tmp.path().join("installer.exe");
    let pack = pack_bundle(&stub_exe, &packed_exe, &bin_dir, Some(&plugins_dir)).unwrap();
    assert_eq!(pack.stub_len, stub_bytes.len() as u64);
    assert_eq!(pack.file_count, 5); // 3 exes + 2 .py plugins (skipping .pyc)
    let footer = read_bundle_footer(&packed_exe).unwrap().expect("footer present");
    assert_eq!(footer.stub_len, stub_bytes.len() as u64);
    assert_eq!(footer.payload_len, pack.payload_len);

    // Install from packed exe -> extracts once & strips trailer from installed vcatch-host.exe!
    let target_dir = tmp.path().join("installed");
    let ext_id = "a".repeat(32);
    let res = installer::install_from_exe(
        &packed_exe,
        &InstallOptions {
            extension_ids: vec![ext_id.clone()],
            target_dir: target_dir.clone(),
            skip_registry: true,
            bin_dir: None,
            plugins_dir: None,
        },
    )
    .unwrap();
    assert!(res.extracted_bundle);
    assert_eq!(res.file_count, 5);
    assert_eq!(fs::read(&res.exe_path).unwrap(), stub_bytes);
    assert!(read_bundle_footer(&res.exe_path).unwrap().is_none());
    assert_eq!(
        fs::read(target_dir.join("bin").join("yt-dlp.exe")).unwrap(),
        b"YTDLP_BIN_DATA".repeat(20)
    );
    assert!(target_dir
        .join("yt-dlp-plugins/vcatch/yt_dlp_plugins/extractor/mrds.py")
        .is_file());
    assert!(!target_dir
        .join("yt-dlp-plugins/vcatch/yt_dlp_plugins/extractor/__pycache__")
        .exists());
    assert!(!target_dir.join("host.bat").exists());

    let manifest: Value = serde_json::from_slice(&fs::read(&res.manifest_path).unwrap()).unwrap();
    assert_eq!(manifest["name"], core::NAME);
    assert_eq!(manifest["path"], res.exe_path.to_string_lossy().as_ref());
    assert_eq!(manifest["allowed_origins"], json!([format!("chrome-extension://{ext_id}/")]));

    // Verify lookup order: install_dir/bin takes precedence over exe_dir/bin.
    let alt_exe_dir = tmp.path().join("alt_exe");
    fs::create_dir_all(alt_exe_dir.join("bin")).unwrap();
    fs::write(alt_exe_dir.join("bin").join("yt-dlp.exe"), b"ALT").unwrap();
    let found = discover_engines_with_roots(&target_dir, &alt_exe_dir);
    assert_eq!(
        PathBuf::from(found.yt_dlp.unwrap()),
        target_dir.join("bin").join("yt-dlp.exe")
    );
    assert!(bundle::BUNDLE_MAGIC == b"VCATCH_BUNDLE_V1");
}

#[test]
fn bundle_packs_shared_dlls_and_cleans_stale_dlls() {
    let tmp = TempDir::new("bundle-dll");
    let stub_exe = tmp.path().join("vcatch-host-lite.exe");
    fs::write(&stub_exe, b"STUB_V2_CONTENT").unwrap();

    let bin_dir = tmp.path().join("src_bin");
    fs::create_dir_all(&bin_dir).unwrap();
    fs::write(bin_dir.join("yt-dlp.exe"), b"YTDLP").unwrap();
    fs::write(bin_dir.join("ffmpeg.exe"), b"FFMPEG").unwrap();
    fs::write(bin_dir.join("ffprobe.exe"), b"FFPROBE").unwrap();
    fs::write(bin_dir.join("avcodec-63.dll"), b"AVCODEC_63_BYTES").unwrap();
    fs::write(bin_dir.join("avutil-61.dll"), b"AVUTIL_61_BYTES").unwrap();
    // Non-DLL sidecar must not be picked up by DLL glob.
    fs::write(bin_dir.join("notes.txt"), b"IGNORE_ME").unwrap();

    let packed_exe = tmp.path().join("installer-shared.exe");
    let pack = pack_bundle(&stub_exe, &packed_exe, &bin_dir, None).unwrap();
    assert_eq!(pack.file_count, 5); // 3 exes + 2 dlls

    let target_dir = tmp.path().join("installed");
    fs::create_dir_all(target_dir.join("bin")).unwrap();
    let stale_dll = target_dir.join("bin").join("avcodec-60.dll");
    fs::write(&stale_dll, b"OLD_STALE_DLL").unwrap();

    let stats = bundle::extract_stub_and_bundle(&packed_exe, &target_dir).unwrap();
    assert!(stats.extracted_bundle);
    assert_eq!(stats.file_count, 5);
    assert!(!stale_dll.exists(), "stale DLL must be removed on extract");
    assert_eq!(fs::read(target_dir.join("bin").join("avcodec-63.dll")).unwrap(), b"AVCODEC_63_BYTES");
    assert_eq!(fs::read(target_dir.join("bin").join("avutil-61.dll")).unwrap(), b"AVUTIL_61_BYTES");
    assert!(!target_dir.join("bin").join("notes.txt").exists());
    assert_eq!(fs::read(target_dir.join("vcatch-host.exe")).unwrap(), b"STUB_V2_CONTENT");
}

#[cfg(windows)]
#[test]
fn reinstall_succeeds_while_host_is_running() {
    use std::process::{Command, Stdio};

    let tmp = TempDir::new("reinstall-live");
    let install_dir = tmp.path().join("install");
    let stub_exe = PathBuf::from(env!("CARGO_BIN_EXE_vcatch-host"));
    let ext_id = "a".repeat(32);

    // 1. Initial install into install_dir.
    let first = installer::install_from_exe(
        &stub_exe,
        &InstallOptions {
            extension_ids: vec![ext_id.clone()],
            target_dir: install_dir.clone(),
            skip_registry: true,
            bin_dir: None,
            plugins_dir: None,
        },
    )
    .unwrap();

    // 2. Spawn installed vcatch-host.exe --host so Windows locks its image on disk.
    let mut running = Command::new(&first.exe_path)
        .arg("--host")
        .env("VCATCH_DATA_DIR", &install_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn running vcatch-host.exe");

    let mut stdin = running.stdin.take().unwrap();
    let mut stdout = running.stdout.take().unwrap();
    write_message(&mut stdin, &json!({"reqId": "alive", "action": "ping"})).unwrap();
    let ping1 = read_message(&mut stdout).unwrap().expect("ping response");
    assert_eq!(ping1["state"], "ready");
    assert!(running.try_wait().unwrap().is_none(), "host must still be running before reinstall");

    // 3. Reinstall from a packed installer directly onto the SAME locked install_dir.
    let pkg_bin = tmp.path().join("pkg_bin");
    fs::create_dir_all(&pkg_bin).unwrap();
    fs::write(pkg_bin.join("yt-dlp.exe"), b"YTDLP_REINSTALL").unwrap();
    fs::write(pkg_bin.join("ffmpeg.exe"), b"FFMPEG_REINSTALL").unwrap();
    fs::write(pkg_bin.join("ffprobe.exe"), b"FFPROBE_REINSTALL").unwrap();
    let packed = tmp.path().join("installer.exe");
    pack_bundle(&stub_exe, &packed, &pkg_bin, None).unwrap();

    let status = Command::new(&packed)
        .args([
            "--install-silent",
            "--extension-id",
            &ext_id,
            "--target-dir",
            &install_dir.to_string_lossy(),
            "--skip-registry",
        ])
        .env("VCATCH_DATA_DIR", &install_dir)
        .status()
        .expect("run reinstall");
    assert!(status.success(), "reinstall while host running must exit 0 (no os error 5)");

    // 4. Confirm the locked previous host process was cleanly terminated.
    let old_exit = running.wait().expect("wait old host");
    assert!(!old_exit.success() || old_exit.code() == Some(1));
    drop(stdin);
    drop(stdout);

    // 5. No leftover .tmp files and the newly installed host responds to ping.
    let leftover_tmp: Vec<_> = fs::read_dir(&install_dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftover_tmp.is_empty(), "leftover .tmp files found");

    let mut fresh = Command::new(&first.exe_path)
        .arg("--host")
        .env("VCATCH_DATA_DIR", &install_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn reinstalled host");
    let mut f_in = fresh.stdin.take().unwrap();
    let mut f_out = fresh.stdout.take().unwrap();
    write_message(&mut f_in, &json!({"reqId": "after", "action": "ping"})).unwrap();
    let ping2 = read_message(&mut f_out).unwrap().expect("ping after reinstall");
    assert_eq!(ping2["state"], "ready");
    drop(f_in);
    assert!(fresh.wait().unwrap().success());
}
