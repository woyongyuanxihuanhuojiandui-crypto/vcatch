use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::ptr;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_ACP, MB_ERR_INVALID_CHARS};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
    CREATE_NO_WINDOW, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_YESNO, MessageBoxW,
    SW_SHOWNORMAL,
};

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub struct ProcessJob {
    handle: HANDLE,
}

// Job Object handles are kernel-synchronized and valid across threads.
unsafe impl Send for ProcessJob {}
unsafe impl Sync for ProcessJob {}

impl ProcessJob {
    pub fn new() -> io::Result<Self> {
        let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            let err = io::Error::last_os_error();
            unsafe { CloseHandle(handle) };
            return Err(err);
        }
        Ok(Self { handle })
    }

    pub fn assign(&self, child: &Child) -> io::Result<()> {
        let ok = unsafe { AssignProcessToJobObject(self.handle, child.as_raw_handle() as HANDLE) };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub fn terminate(&self, exit_code: u32) -> io::Result<()> {
        let ok = unsafe { TerminateJobObject(self.handle, exit_code) };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

impl Drop for ProcessJob {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { CloseHandle(self.handle) };
            self.handle = ptr::null_mut();
        }
    }
}

pub fn downloads_dir() -> io::Result<PathBuf> {
    let mut out: *mut u16 = ptr::null_mut();
    let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_Downloads, 0, ptr::null_mut(), &mut out) };
    if hr != 0 || out.is_null() {
        return Err(io::Error::from_raw_os_error(hr));
    }
    let len = unsafe {
        let mut n = 0usize;
        while *out.add(n) != 0 {
            n += 1;
        }
        n
    };
    let slice = unsafe { std::slice::from_raw_parts(out, len) };
    let path = PathBuf::from(String::from_utf16_lossy(slice));
    unsafe { CoTaskMemFree(out as *const _) };
    Ok(path)
}

pub fn apply_no_window(cmd: &mut Command) {
    cmd.creation_flags(CREATE_NO_WINDOW);
}

/// Decodes subprocess stdout/stderr bytes: strict UTF-8 first, then Windows ANSI (e.g. CP936/GBK).
pub fn decode_subprocess_line(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    let Ok(src_len) = i32::try_from(bytes.len()) else {
        return String::from_utf8_lossy(bytes).into_owned();
    };
    for flags in [MB_ERR_INVALID_CHARS, 0] {
        let needed = unsafe {
            MultiByteToWideChar(CP_ACP, flags, bytes.as_ptr(), src_len, ptr::null_mut(), 0)
        };
        if needed > 0 {
            let mut wide = vec![0u16; needed as usize];
            let written = unsafe {
                MultiByteToWideChar(
                    CP_ACP,
                    flags,
                    bytes.as_ptr(),
                    src_len,
                    wide.as_mut_ptr(),
                    needed,
                )
            };
            if written > 0 {
                wide.truncate(written as usize);
                return String::from_utf16_lossy(&wide);
            }
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn normalize_win_path(p: &str) -> String {
    let stripped = p.strip_prefix(r"\\?\").unwrap_or(p);
    stripped.replace('/', "\\").to_ascii_lowercase()
}

fn target_dir_prefixes(target_dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for cand in [Some(target_dir.to_path_buf()), std::fs::canonicalize(target_dir).ok()]
        .into_iter()
        .flatten()
    {
        let mut s = normalize_win_path(&cand.to_string_lossy());
        while s.ends_with('\\') {
            s.pop();
        }
        if !s.is_empty() {
            s.push('\\');
            if !out.contains(&s) {
                out.push(s);
            }
        }
    }
    out
}

/// Terminates running processes whose image lives under `target_dir`, skipping the current process.
pub fn terminate_running_hosts_in_dir(target_dir: &Path) -> io::Result<usize> {
    let prefixes = target_dir_prefixes(target_dir);
    if prefixes.is_empty() {
        return Ok(0);
    }
    let self_pid = std::process::id();
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }

    let mut killed = 0usize;
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut ok = unsafe { Process32FirstW(snap, &mut entry) };
    while ok != 0 {
        let pid = entry.th32ProcessID;
        if pid != 0 && pid != self_pid {
            let handle = unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
                    0,
                    pid,
                )
            };
            if !handle.is_null() {
                let mut buf = vec![0u16; 1024];
                let mut size = buf.len() as u32;
                let got = unsafe {
                    QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size)
                };
                if got != 0 && size > 0 {
                    let img = normalize_win_path(&String::from_utf16_lossy(&buf[..size as usize]));
                    if prefixes.iter().any(|pref| img.starts_with(pref)) {
                        if unsafe { TerminateProcess(handle, 1) } != 0 {
                            unsafe { WaitForSingleObject(handle, 3000) };
                            killed += 1;
                        }
                    }
                }
                unsafe { CloseHandle(handle) };
            }
        }
        ok = unsafe { Process32NextW(snap, &mut entry) };
    }
    unsafe { CloseHandle(snap) };
    Ok(killed)
}

pub fn open_path(path: &Path) -> io::Result<()> {
    let verb = to_wide_null("open");
    let target = to_wide_null(&path.to_string_lossy());
    let ret = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (ret as isize) <= 32 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn show_in_explorer(path: &Path) -> io::Result<()> {
    let cleaned = path.to_string_lossy().trim_matches('"').to_string();
    // explorer.exe requires no space between /select, and the quoted path.
    Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{cleaned}\""))
        .spawn()?;
    Ok(())
}

fn host_reg_subkey(name: &str) -> Vec<u16> {
    to_wide_null(&format!(r"Software\Google\Chrome\NativeMessagingHosts\{name}"))
}

pub fn register_native_host(name: &str, manifest_path: &Path) -> io::Result<()> {
    let subkey = host_reg_subkey(name);
    let mut hkey: HKEY = ptr::null_mut();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            ptr::null_mut(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            ptr::null(),
            &mut hkey,
            ptr::null_mut(),
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let value = to_wide_null(&manifest_path.to_string_lossy());
    let set_status = unsafe {
        RegSetValueExW(
            hkey,
            ptr::null(),
            0,
            REG_SZ,
            value.as_ptr() as *const u8,
            (value.len() * 2) as u32,
        )
    };
    unsafe { RegCloseKey(hkey) };
    if set_status != 0 {
        return Err(io::Error::from_raw_os_error(set_status as i32));
    }
    Ok(())
}

pub fn unregister_native_host(name: &str) -> io::Result<()> {
    let subkey = host_reg_subkey(name);
    let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, subkey.as_ptr()) };
    if status == 0 || status == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

pub fn msg_info(title: &str, body: &str) {
    let t = to_wide_null(title);
    let b = to_wide_null(body);
    unsafe { MessageBoxW(ptr::null_mut(), b.as_ptr(), t.as_ptr(), MB_OK | MB_ICONINFORMATION) };
}

pub fn msg_error(title: &str, body: &str) {
    let t = to_wide_null(title);
    let b = to_wide_null(body);
    unsafe { MessageBoxW(ptr::null_mut(), b.as_ptr(), t.as_ptr(), MB_OK | MB_ICONERROR) };
}

pub fn msg_ask_yes_no(title: &str, body: &str) -> bool {
    let t = to_wide_null(title);
    let b = to_wide_null(body);
    unsafe {
        MessageBoxW(ptr::null_mut(), b.as_ptr(), t.as_ptr(), MB_YESNO | MB_ICONQUESTION) == IDYES
    }
}
