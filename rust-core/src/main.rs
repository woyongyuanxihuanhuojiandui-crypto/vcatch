use std::path::PathBuf;
use std::process::ExitCode;
use vcatch_host::{bundle, core, host, installer, store};

fn print_usage() {
    eprintln!(
        "vcatch-host {}
Usage:
  vcatch-host.exe                       Interactive GUI install
  vcatch-host.exe --host                Run Chrome Native Messaging host (also auto-detected on chrome-extension://)
  vcatch-host.exe --install             Interactive GUI install
  vcatch-host.exe --install-silent --extension-id <id> [--target-dir <dir>] [--skip-registry] [--bin-dir <dir>] [--plugins-dir <dir>]
  vcatch-host.exe --uninstall           Remove Chrome Native Messaging registry entry
  vcatch-host.exe --pack --output <out.exe> --bin-dir <dir> [--plugins-dir <dir>] [--stub <stub.exe>]",
        core::VERSION
    );
}

fn take_arg(args: &[String], i: &mut usize, flag: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| format!("missing value for {flag}"))
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    if core::is_host_mode(&args) {
        return host::run_stdio_host().map_err(|e| e.to_string());
    }
    if args.len() == 1 || args.get(1).map(String::as_str) == Some("--install") {
        return installer::install_interactive().map_err(|e| e.to_string());
    }
    match args[1].as_str() {
        "--uninstall" => installer::uninstall().map_err(|e| e.to_string()),
        "--install-silent" => {
            let mut extension_ids = Vec::new();
            let mut target_dir = store::data_dir();
            let mut skip_registry = false;
            let mut bin_dir = None;
            let mut plugins_dir = None;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--extension-id" => extension_ids.push(take_arg(&args, &mut i, "--extension-id")?),
                    "--target-dir" => target_dir = PathBuf::from(take_arg(&args, &mut i, "--target-dir")?),
                    "--skip-registry" => skip_registry = true,
                    "--bin-dir" => bin_dir = Some(PathBuf::from(take_arg(&args, &mut i, "--bin-dir")?)),
                    "--plugins-dir" => plugins_dir = Some(PathBuf::from(take_arg(&args, &mut i, "--plugins-dir")?)),
                    other => return Err(format!("unknown flag: {other}")),
                }
                i += 1;
            }
            let self_exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let res = installer::install_from_exe(
                &self_exe,
                &installer::InstallOptions {
                    extension_ids,
                    target_dir,
                    skip_registry,
                    bin_dir,
                    plugins_dir,
                },
            )
            .map_err(|e| e.to_string())?;
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "exe_path": res.exe_path,
                    "manifest_path": res.manifest_path,
                    "extracted_bundle": res.extracted_bundle,
                    "stub_len": res.stub_len,
                    "file_count": res.file_count,
                })
            );
            Ok(())
        }
        "--pack" => {
            let mut output = None;
            let mut bin_dir = None;
            let mut plugins_dir = None;
            let mut stub_exe = None;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--output" => output = Some(PathBuf::from(take_arg(&args, &mut i, "--output")?)),
                    "--bin-dir" => bin_dir = Some(PathBuf::from(take_arg(&args, &mut i, "--bin-dir")?)),
                    "--plugins-dir" => plugins_dir = Some(PathBuf::from(take_arg(&args, &mut i, "--plugins-dir")?)),
                    "--stub" => stub_exe = Some(PathBuf::from(take_arg(&args, &mut i, "--stub")?)),
                    other => return Err(format!("unknown flag: {other}")),
                }
                i += 1;
            }
            let output = output.ok_or_else(|| "missing --output".to_string())?;
            let bin_dir = bin_dir.ok_or_else(|| "missing --bin-dir".to_string())?;
            let stub = match stub_exe {
                Some(p) => p,
                None => std::env::current_exe().map_err(|e| e.to_string())?,
            };
            let stats = bundle::pack_bundle(&stub, &output, &bin_dir, plugins_dir.as_deref())
                .map_err(|e| e.to_string())?;
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "output": output,
                    "stub_len": stats.stub_len,
                    "payload_len": stats.payload_len,
                    "file_count": stats.file_count,
                    "total_len": stats.total_len,
                })
            );
            Ok(())
        }
        "--help" | "-h" => {
            print_usage();
            Ok(())
        }
        other => Err(format!("unknown command: {other}")),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("error: {msg}");
            print_usage();
            ExitCode::from(2)
        }
    }
}
