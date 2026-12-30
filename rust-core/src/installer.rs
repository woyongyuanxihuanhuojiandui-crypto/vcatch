use crate::bundle;
use crate::core::{self, NAME};
use crate::platform;
use crate::store;
use serde_json::json;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct InstallOptions {
    pub extension_ids: Vec<String>,
    pub target_dir: PathBuf,
    pub skip_registry: bool,
    pub bin_dir: Option<PathBuf>,
    pub plugins_dir: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct InstallResult {
    pub exe_path: PathBuf,
    pub manifest_path: PathBuf,
    pub extracted_bundle: bool,
    pub stub_len: u64,
    pub file_count: u32,
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == "__pycache__" {
            continue;
        }
        let s = entry.path();
        let d = dst.join(&name);
        if s.is_dir() {
            copy_dir_recursive(&s, &d)?;
        } else if !name.to_string_lossy().ends_with(".pyc") {
            fs::copy(&s, &d)?;
        }
    }
    Ok(())
}

pub fn write_host_manifest(target_dir: &Path, exe_path: &Path, extension_ids: &[String]) -> io::Result<PathBuf> {
    fs::create_dir_all(target_dir)?;
    let origins: Vec<String> = extension_ids
        .iter()
        .map(|id| format!("chrome-extension://{id}/"))
        .collect();
    let manifest = json!({
        "name": NAME,
        "description": "vcatch host",
        "path": exe_path.to_string_lossy(),
        "type": "stdio",
        "allowed_origins": origins,
    });
    let manifest_path = target_dir.join("host.json");
    store::atomic_write_json(&manifest_path, &manifest)?;
    Ok(manifest_path)
}

fn copy_bin_dir(src_bin: &Path, dst_bin: &Path) -> io::Result<()> {
    fs::create_dir_all(dst_bin)?;
    for name in ["yt-dlp.exe", "ffmpeg.exe", "ffprobe.exe"] {
        let src = src_bin.join(name);
        if src.is_file() {
            fs::copy(&src, dst_bin.join(name))?;
        }
    }
    for entry in fs::read_dir(src_bin)? {
        let entry = entry?;
        let src = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if src.is_file() && name.to_ascii_lowercase().ends_with(".dll") {
            fs::copy(&src, dst_bin.join(&name))?;
        }
    }
    Ok(())
}

pub fn install_from_exe(self_exe: &Path, opts: &InstallOptions) -> io::Result<InstallResult> {
    if opts.extension_ids.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "at least one valid extension ID is required",
        ));
    }
    for id in &opts.extension_ids {
        if !core::is_valid_extension_id(id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid extension id: {id}"),
            ));
        }
    }
    let stats = bundle::extract_stub_and_bundle(self_exe, &opts.target_dir)?;
    let exe_path = opts.target_dir.join("vcatch-host.exe");

    let dst_bin = opts.target_dir.join("bin");
    if let Some(ref bdir) = opts.bin_dir {
        if bdir.is_dir() && bdir.canonicalize().ok() != dst_bin.canonicalize().ok() {
            copy_bin_dir(bdir, &dst_bin)?;
        }
    } else if !stats.extracted_bundle {
        if let Some(sibling_bin) = self_exe.parent().map(|p| p.join("bin")) {
            if sibling_bin.is_dir() && sibling_bin.canonicalize().ok() != dst_bin.canonicalize().ok() {
                copy_bin_dir(&sibling_bin, &dst_bin)?;
            }
        }
    }
    if let Some(ref pdir) = opts.plugins_dir {
        if pdir.is_dir() {
            copy_dir_recursive(pdir, &opts.target_dir.join("yt-dlp-plugins"))?;
        }
    } else if !stats.extracted_bundle {
        if let Some(exe_dir) = self_exe.parent() {
            let dst_plugins = opts.target_dir.join("yt-dlp-plugins");
            let found = [
                exe_dir.join("yt-dlp-plugins"),
                exe_dir.join("..").join("yt-dlp-plugins"),
            ]
            .into_iter()
            .find(|p| p.is_dir());
            if let Some(src_plugins) = found {
                if src_plugins.canonicalize().ok() != dst_plugins.canonicalize().ok() {
                    copy_dir_recursive(&src_plugins, &dst_plugins)?;
                }
            }
        }
    }

    let manifest_path = write_host_manifest(&opts.target_dir, &exe_path, &opts.extension_ids)?;
    if !opts.skip_registry {
        platform::register_native_host(NAME, &manifest_path)?;
    }

    Ok(InstallResult {
        exe_path,
        manifest_path,
        extracted_bundle: stats.extracted_bundle,
        stub_len: stats.stub_len,
        file_count: stats.file_count,
    })
}

pub fn install_interactive() -> io::Result<()> {
    let self_exe = std::env::current_exe()?;
    let extension_ids = match core::extract_id_from_exe_name(&self_exe) {
        Some(id) => vec![id],
        None => core::find_all_extension_ids(),
    };
    if extension_ids.is_empty() {
        platform::msg_error(
            "vcatch 安装",
            "未检测到 vcatch。请先在 Chrome / Edge / Brave 中加载扩展，再重新运行安装程序。",
        );
        return Ok(());
    }
    if !platform::msg_ask_yes_no("vcatch 安装", "是否安装 vcatch 桥接组件？") {
        return Ok(());
    }
    let target_dir = store::data_dir();
    let opts = InstallOptions {
        extension_ids,
        target_dir,
        skip_registry: false,
        bin_dir: None,
        plugins_dir: None,
    };
    match install_from_exe(&self_exe, &opts) {
        Ok(res) => {
            let mode = if res.extracted_bundle {
                format!("已解压离线组件（{} 个文件）", res.file_count)
            } else {
                "轻量模式（将使用本地 bin/ 或系统 PATH 中的 yt-dlp / ffmpeg）".to_string()
            };
            platform::msg_info(
                "vcatch 安装",
                &format!("安装完成（{mode}）。\n请回到 vcatch 侧栏并点击重新检测。"),
            );
            Ok(())
        }
        Err(err) => {
            platform::msg_error("vcatch 安装失败", &err.to_string());
            Err(err)
        }
    }
}

pub fn uninstall() -> io::Result<()> {
    platform::unregister_native_host(NAME)
}
