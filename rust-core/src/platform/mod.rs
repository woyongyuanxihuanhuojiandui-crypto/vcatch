#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::*;

#[cfg(not(windows))]
mod stub {
    use std::io;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command};

    pub struct ProcessJob;
    impl ProcessJob {
        pub fn new() -> io::Result<Self> {
            Ok(Self)
        }
        pub fn assign(&self, _child: &Child) -> io::Result<()> {
            Ok(())
        }
        pub fn terminate(&self, _exit_code: u32) -> io::Result<()> {
            Ok(())
        }
    }

    pub fn downloads_dir() -> io::Result<PathBuf> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "unsupported platform"))
    }
    pub fn apply_no_window(_cmd: &mut Command) {}
    pub fn decode_subprocess_line(bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).into_owned()
    }
    pub fn terminate_running_hosts_in_dir(_target_dir: &Path) -> io::Result<usize> {
        Ok(0)
    }
    pub fn open_path(_path: &Path) -> io::Result<()> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "unsupported platform"))
    }
    pub fn show_in_explorer(_path: &Path) -> io::Result<()> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "unsupported platform"))
    }
    pub fn register_native_host(_name: &str, _manifest_path: &Path) -> io::Result<()> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "unsupported platform"))
    }
    pub fn unregister_native_host(_name: &str) -> io::Result<()> {
        Ok(())
    }
    pub fn msg_info(_title: &str, _body: &str) {}
    pub fn msg_error(_title: &str, _body: &str) {}
    pub fn msg_ask_yes_no(_title: &str, _body: &str) -> bool {
        false
    }
}

#[cfg(not(windows))]
pub use stub::*;
