use crate::platform;
use crate::store;
use serde::Serialize;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static REPLACE_SEQ: AtomicU64 = AtomicU64::new(0);

pub const BUNDLE_MAGIC: &[u8; 16] = b"VCATCH_BUNDLE_V1";
const FOOTER_LEN: u64 = 32; // payload_len (u64) + stub_len (u64) + magic (16)
const REQUIRED_BINS: [&str; 3] = ["yt-dlp.exe", "ffmpeg.exe", "ffprobe.exe"];
const BUNDLE_ZSTD_LEVEL: i32 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BundleFooter {
    pub payload_offset: u64,
    pub payload_len: u64,
    pub stub_len: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct EnginePaths {
    pub yt_dlp: Option<String>,
    pub ffmpeg: Option<String>,
    pub ffprobe: Option<String>,
    pub ffmpeg_dir: Option<String>,
    pub plugins_dir: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PackStats {
    pub stub_len: u64,
    pub payload_len: u64,
    pub file_count: u32,
    pub total_len: u64,
}

#[derive(Debug, Clone)]
pub struct ExtractStats {
    pub extracted_bundle: bool,
    pub stub_len: u64,
    pub file_count: u32,
}

pub fn read_bundle_footer(exe_path: &Path) -> io::Result<Option<BundleFooter>> {
    let mut file = File::open(exe_path)?;
    let total_len = file.metadata()?.len();
    if total_len < FOOTER_LEN {
        return Ok(None);
    }
    file.seek(SeekFrom::End(-(FOOTER_LEN as i64)))?;
    let mut footer = [0u8; 32];
    file.read_exact(&mut footer)?;
    if &footer[16..32] != BUNDLE_MAGIC {
        return Ok(None);
    }
    let payload_len = u64::from_le_bytes(footer[0..8].try_into().expect("8 bytes"));
    let stub_len = u64::from_le_bytes(footer[8..16].try_into().expect("8 bytes"));
    let expected = stub_len
        .checked_add(payload_len)
        .and_then(|n| n.checked_add(FOOTER_LEN));
    if expected != Some(total_len) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "corrupt vcatch bundle footer lengths",
        ));
    }
    Ok(Some(BundleFooter {
        payload_offset: stub_len,
        payload_len,
        stub_len,
    }))
}

fn collect_plugin_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "__pycache__" {
            continue;
        }
        if path.is_dir() {
            collect_plugin_files(root, &path, out)?;
        } else if !name.ends_with(".pyc") {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
            let rel_posix = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            out.push((format!("yt-dlp-plugins/{rel_posix}"), path));
        }
    }
    Ok(())
}

pub fn pack_bundle(
    stub_exe: &Path,
    output_exe: &Path,
    bin_dir: &Path,
    plugins_dir: Option<&Path>,
) -> io::Result<PackStats> {
    let mut entries: Vec<(String, PathBuf)> = Vec::new();
    for bin_name in REQUIRED_BINS {
        let path = bin_dir.join(bin_name);
        let meta = fs::metadata(&path).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("missing required binary {}: {e}", path.display()),
            )
        })?;
        if meta.len() == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("empty required binary {}", path.display()),
            ));
        }
        entries.push((format!("bin/{bin_name}"), path));
    }
    let mut dlls: Vec<(String, PathBuf)> = Vec::new();
    for entry in fs::read_dir(bin_dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.to_ascii_lowercase().ends_with(".dll") {
            dlls.push((format!("bin/{name}"), path));
        }
    }
    dlls.sort_by(|a, b| a.0.cmp(&b.0));
    entries.extend(dlls);
    if let Some(pdir) = plugins_dir {
        if pdir.is_dir() {
            collect_plugin_files(pdir, pdir, &mut entries)?;
        }
    }

    let stub_len = match read_bundle_footer(stub_exe)? {
        Some(f) => f.stub_len,
        None => fs::metadata(stub_exe)?.len(),
    };

    if let Some(parent) = output_exe.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = output_exe.with_extension("pack.tmp");
    let res = (|| -> io::Result<PackStats> {
        let mut out = BufWriter::new(File::create(&tmp_path)?);
        let mut stub_reader = BufReader::new(File::open(stub_exe)?).take(stub_len);
        io::copy(&mut stub_reader, &mut out)?;
        out.flush()?;

        let mut raw_out = out
            .into_inner()
            .map_err(|e| io::Error::other(e.to_string()))?;
        let payload_start = raw_out.stream_position()?;

        let mut encoder = zstd::stream::Encoder::new(&mut raw_out, BUNDLE_ZSTD_LEVEL)?;
        let workers = std::thread::available_parallelism()
            .map(|n| n.get().clamp(1, 8) as u32)
            .unwrap_or(4);
        encoder.multithread(workers)?;
        encoder.long_distance_matching(true)?;
        let file_count = entries.len() as u32;
        encoder.write_all(&file_count.to_le_bytes())?;
        for (rel, path) in &entries {
            let rel_bytes = rel.as_bytes();
            let rel_len = rel_bytes.len() as u32;
            let mut src = BufReader::new(File::open(path)?);
            let file_len = src.get_ref().metadata()?.len();
            encoder.write_all(&rel_len.to_le_bytes())?;
            encoder.write_all(rel_bytes)?;
            encoder.write_all(&file_len.to_le_bytes())?;
            let copied = io::copy(&mut src, &mut encoder)?;
            if copied != file_len {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    format!("short read on {}", path.display()),
                ));
            }
        }
        encoder.finish()?;
        raw_out.flush()?;

        let payload_end = raw_out.stream_position()?;
        let payload_len = payload_end - payload_start;
        raw_out.write_all(&payload_len.to_le_bytes())?;
        raw_out.write_all(&stub_len.to_le_bytes())?;
        raw_out.write_all(BUNDLE_MAGIC)?;
        raw_out.sync_all()?;
        Ok(PackStats {
            stub_len,
            payload_len,
            file_count,
            total_len: payload_end + FOOTER_LEN,
        })
    })();
    match res {
        Ok(stats) => {
            fs::rename(&tmp_path, output_exe)?;
            Ok(stats)
        }
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            Err(err)
        }
    }
}

fn safe_join_rel(base: &Path, rel_posix: &str) -> io::Result<PathBuf> {
    let rel = Path::new(rel_posix);
    let mut out = base.to_path_buf();
    let mut pushed = false;
    for comp in rel.components() {
        match comp {
            Component::Normal(s) => {
                out.push(s);
                pushed = true;
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unsafe archive path: {rel_posix}"),
                ));
            }
        }
    }
    if !pushed {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "empty archive path",
        ));
    }
    Ok(out)
}

fn cleanup_old_files(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && entry.file_name().to_string_lossy().contains(".old.") {
            let _ = fs::remove_file(&path);
        }
    }
}

fn replace_file_safely(tmp_path: &Path, dest: &Path) -> io::Result<()> {
    for attempt in 0..5 {
        match fs::rename(tmp_path, dest) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied && attempt < 4 => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                // Windows allows renaming a running EXE/DLL aside even when overwriting fails.
                let seq = REPLACE_SEQ.fetch_add(1, Ordering::Relaxed);
                let name = dest
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "file".to_string());
                let old_path = dest.with_file_name(format!("{name}.old.{}.{seq}", std::process::id()));
                if fs::rename(dest, &old_path).is_ok() {
                    if let Err(err) = fs::rename(tmp_path, dest) {
                        let _ = fs::rename(&old_path, dest);
                        let _ = fs::remove_file(tmp_path);
                        return Err(err);
                    }
                    let _ = fs::remove_file(&old_path);
                    return Ok(());
                }
                let _ = fs::remove_file(tmp_path);
                return Err(e);
            }
            Err(e) => {
                let _ = fs::remove_file(tmp_path);
                return Err(e);
            }
        }
    }
    let _ = fs::remove_file(tmp_path);
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("failed to replace {}", dest.display()),
    ))
}

pub fn extract_stub_and_bundle(self_exe: &Path, target_dir: &Path) -> io::Result<ExtractStats> {
    fs::create_dir_all(target_dir)?;
    // Stop persistent host/engine processes running out of target_dir so Windows releases file locks.
    let _ = platform::terminate_running_hosts_in_dir(target_dir);
    let target_bin = target_dir.join("bin");
    cleanup_old_files(target_dir);
    cleanup_old_files(&target_bin);

    let target_exe = target_dir.join("vcatch-host.exe");
    let footer = read_bundle_footer(self_exe)?;
    let same_file = self_exe
        .canonicalize()
        .ok()
        .zip(target_exe.canonicalize().ok())
        .map(|(a, b)| a == b)
        .unwrap_or(false);

    let Some(footer) = footer else {
        let len = fs::metadata(self_exe)?.len();
        if !same_file {
            let tmp_exe = target_dir.join(format!(".vcatch-host.{}.tmp", std::process::id()));
            fs::copy(self_exe, &tmp_exe)?;
            replace_file_safely(&tmp_exe, &target_exe)?;
        }
        return Ok(ExtractStats {
            extracted_bundle: false,
            stub_len: len,
            file_count: 0,
        });
    };

    // 1. Clean stale bin/*.dll so upgrades never mix mismatched shared FFmpeg DLLs.
    if target_bin.is_dir() {
        for entry in fs::read_dir(&target_bin)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_file()
                && entry
                    .file_name()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .ends_with(".dll")
            {
                if let Err(e) = fs::remove_file(&path) {
                    if e.kind() == io::ErrorKind::PermissionDenied {
                        let seq = REPLACE_SEQ.fetch_add(1, Ordering::Relaxed);
                        let name = entry.file_name().to_string_lossy().into_owned();
                        let _ = fs::rename(
                            &path,
                            path.with_file_name(format!("{name}.old.{}.{seq}", std::process::id())),
                        );
                    }
                }
            }
        }
    }

    // 2. Extract payload once into target_dir using atomic temp + safe replace.
    let mut pkg = File::open(self_exe)?;
    pkg.seek(SeekFrom::Start(footer.payload_offset))?;
    let bounded = BufReader::new(pkg).take(footer.payload_len);
    let mut decoder = zstd::stream::Decoder::new(bounded)?;
    let mut count_buf = [0u8; 4];
    decoder.read_exact(&mut count_buf)?;
    let file_count = u32::from_le_bytes(count_buf);
    for _ in 0..file_count {
        let mut u32_buf = [0u8; 4];
        decoder.read_exact(&mut u32_buf)?;
        let rel_len = u32::from_le_bytes(u32_buf) as usize;
        if rel_len > 4096 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "archive path too long",
            ));
        }
        let mut rel_bytes = vec![0u8; rel_len];
        decoder.read_exact(&mut rel_bytes)?;
        let rel_str = String::from_utf8(rel_bytes)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let dest = safe_join_rel(target_dir, &rel_str)?;
        let mut u64_buf = [0u8; 8];
        decoder.read_exact(&mut u64_buf)?;
        let file_len = u64::from_le_bytes(u64_buf);
        let parent = dest.parent().unwrap_or(target_dir);
        fs::create_dir_all(parent)?;
        let seq = REPLACE_SEQ.fetch_add(1, Ordering::Relaxed);
        let fname = dest
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "entry".to_string());
        let tmp_dest = parent.join(format!(".{fname}.{}.{seq}.tmp", std::process::id()));
        let mut out = BufWriter::new(File::create(&tmp_dest)?);
        let copied = io::copy(&mut decoder.by_ref().take(file_len), &mut out)?;
        out.flush()?;
        drop(out);
        if copied != file_len {
            let _ = fs::remove_file(&tmp_dest);
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("truncated archive entry: {rel_str}"),
            ));
        }
        replace_file_safely(&tmp_dest, &dest)?;
    }

    // 3. Write ONLY the pure ~2MB stub (0..stub_len) to target_dir/vcatch-host.exe.
    let tmp_exe = target_dir.join(format!(".vcatch-host.{}.stub.tmp", std::process::id()));
    let mut stub_in = BufReader::new(File::open(self_exe)?).take(footer.stub_len);
    let mut stub_out = BufWriter::new(File::create(&tmp_exe)?);
    let copied = io::copy(&mut stub_in, &mut stub_out)?;
    stub_out.flush()?;
    drop(stub_out);
    if copied != footer.stub_len {
        let _ = fs::remove_file(&tmp_exe);
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "failed to extract host stub",
        ));
    }
    replace_file_safely(&tmp_exe, &target_exe)?;

    Ok(ExtractStats {
        extracted_bundle: true,
        stub_len: footer.stub_len,
        file_count,
    })
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let cand = dir.join(name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

fn find_engine_exe(name: &str, install_dir: &Path, exe_dir: &Path) -> Option<PathBuf> {
    let candidates = [
        install_dir.join("bin").join(name),
        exe_dir.join("bin").join(name),
        exe_dir.join(name),
    ];
    for cand in candidates {
        if cand.is_file() {
            return Some(cand);
        }
    }
    find_in_path(name)
}

pub fn discover_engines() -> EnginePaths {
    let install_dir = store::data_dir();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    discover_engines_with_roots(&install_dir, &exe_dir)
}

pub fn discover_engines_with_roots(install_dir: &Path, exe_dir: &Path) -> EnginePaths {
    let yt_dlp = find_engine_exe("yt-dlp.exe", install_dir, exe_dir);
    let ffmpeg = find_engine_exe("ffmpeg.exe", install_dir, exe_dir);
    let ffprobe = find_engine_exe("ffprobe.exe", install_dir, exe_dir);
    let ffmpeg_dir = ffmpeg
        .as_ref()
        .and_then(|p| p.parent().map(|d| d.to_string_lossy().into_owned()));
    let plugins_dir = [
        install_dir.join("yt-dlp-plugins"),
        exe_dir.join("yt-dlp-plugins"),
        exe_dir.join("..").join("yt-dlp-plugins"),
    ]
    .into_iter()
    .find(|p| p.is_dir())
    .map(|p| p.to_string_lossy().into_owned());

    EnginePaths {
        yt_dlp: yt_dlp.map(|p| p.to_string_lossy().into_owned()),
        ffmpeg: ffmpeg.map(|p| p.to_string_lossy().into_owned()),
        ffprobe: ffprobe.map(|p| p.to_string_lossy().into_owned()),
        ffmpeg_dir,
        plugins_dir,
    }
}
