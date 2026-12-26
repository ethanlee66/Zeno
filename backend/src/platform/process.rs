//! Process isolation, process-group / Windows Job Object tracking, non-reaping exit checks, and signal cleanup.
use crate::util::Result;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[cfg(unix)]
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
#[cfg(windows)]
use std::os::windows::{io::AsRawHandle as _, process::CommandExt as _};

static CANCELLED: AtomicBool = AtomicBool::new(false);
static CLEANUP_FILES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

pub fn cancelled() -> bool { CANCELLED.load(Ordering::Relaxed) }

pub fn register_cleanup_file(path: &Path) {
    let mut files = CLEANUP_FILES.lock().unwrap_or_else(|e| e.into_inner());
    if !files.iter().any(|p| p == path) {
        files.push(path.to_path_buf());
    }
}

pub fn unregister_cleanup_file(path: &Path) {
    CLEANUP_FILES.lock().unwrap_or_else(|e| e.into_inner()).retain(|p| p != path);
}

fn remove_cleanup_files() {
    for path in CLEANUP_FILES.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        let _ = fs::remove_file(path);
    }
}

pub fn configure_child(cmd: &mut Command) {
    #[cfg(unix)]
    {
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
}

/// Spawn a background worker that must outlive the tracked child that started it. On Windows a tracked child's Job
/// (KILL_ON_JOB_CLOSE, terminated on exit) would otherwise take the worker down too, so it breaks away from the Job;
/// if an outer Job forbids breakaway, CreateProcess fails and we retry inside the Job (previous behaviour).
pub fn spawn_detached(cmd: &mut Command) -> std::io::Result<Child> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
        };
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB);
        cmd.spawn().or_else(|_| {
            cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
            cmd.spawn()
        })
    }
    #[cfg(not(windows))]
    {
        configure_child(cmd);
        cmd.spawn()
    }
}

pub fn exit_code(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        status.code().unwrap_or_else(|| -status.signal().unwrap_or(1))
    }
    #[cfg(not(unix))]
    {
        status.code().unwrap_or(1)
    }
}

/// Non-blocking exit check that does NOT reap `child` (so its PID / group cannot be recycled before cleanup).
pub fn child_has_exited(child: &Child) -> bool {
    #[cfg(unix)]
    {
        loop {
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            let rc = unsafe {
                libc::waitid(
                    libc::P_PID,
                    child.id() as libc::id_t,
                    &mut info,
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                )
            };
            if rc == 0 {
                return unsafe { info.si_pid() } != 0;
            }
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return true;
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Foundation::{HANDLE, WAIT_OBJECT_0},
            System::Threading::WaitForSingleObject,
        };
        unsafe { WaitForSingleObject(child.as_raw_handle() as HANDLE, 0) == WAIT_OBJECT_0 }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = child;
        false
    }
}

pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        if pid > i32::MAX as u32 {
            return false;
        }
        let rc = unsafe { libc::kill(pid as i32, 0) };
        rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, STILL_ACTIVE},
            System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        };
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut code: u32 = 0;
            let ok = GetExitCodeProcess(handle, &mut code) != 0;
            CloseHandle(handle);
            ok && code == STILL_ACTIVE as u32
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        false
    }
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::time::Duration;

    static CHILDREN: Mutex<Vec<i32>> = Mutex::new(Vec::new());

    pub struct ChildGroup {
        pgid: i32,
        armed: bool,
    }

    impl ChildGroup {
        pub fn track_child(child: &Child) -> Self {
            let pgid = child.id() as i32;
            CHILDREN.lock().unwrap_or_else(|e| e.into_inner()).push(pgid);
            Self { pgid, armed: true }
        }
        pub fn terminate_graceful(&self) {
            if self.armed {
                unsafe {
                    libc::kill(-self.pgid, libc::SIGTERM);
                }
            }
        }
        pub fn kill_force(&self) {
            if self.armed {
                unsafe {
                    libc::kill(-self.pgid, libc::SIGKILL);
                }
            }
        }
        pub fn disarm(&mut self) {
            self.armed = false;
        }
    }

    impl Drop for ChildGroup {
        fn drop(&mut self) {
            self.kill_force();
            CHILDREN.lock().unwrap_or_else(|e| e.into_inner()).retain(|pid| *pid != self.pgid);
        }
    }

    pub fn terminate_pid_tree(pid: u32) {
        if pid == 0 || pid > i32::MAX as u32 {
            return;
        }
        let pg = pid as i32;
        unsafe {
            let _ = libc::kill(-pg, libc::SIGTERM);
            let _ = libc::kill(pg, libc::SIGTERM);
        }
    }

    pub fn install_signal_cleanup() -> Result<()> {
        let mut signals =
            signal_hook::iterator::Signals::new([libc::SIGTERM, libc::SIGINT]).map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            if let Some(signal) = signals.forever().next() {
                CANCELLED.store(true, Ordering::Relaxed);
                remove_cleanup_files();
                for sig in [libc::SIGTERM, libc::SIGKILL] {
                    for pid in CHILDREN.lock().unwrap_or_else(|e| e.into_inner()).iter() {
                        unsafe {
                            libc::kill(-*pid, sig);
                        }
                    }
                    if sig == libc::SIGTERM {
                        std::thread::sleep(Duration::from_secs(2));
                    }
                }
                std::process::exit(128 + signal);
            }
        });
        Ok(())
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::c_void;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::{
            Console::{CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT, CTRL_C_EVENT, CTRL_SHUTDOWN_EVENT, SetConsoleCtrlHandler},
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject, TerminateJobObject,
            },
            Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess},
        },
    };

    /// Active Job Object handles guarded by a mutex so `Drop::CloseHandle` and `ctrl_handler::TerminateJobObject`
    /// never race on a closed handle.
    static ACTIVE_JOBS: Mutex<Vec<usize>> = Mutex::new(Vec::new());

    pub struct ChildGroup {
        job: usize,
        fallback_pid: u32,
        armed: bool,
    }

    fn terminate_pid_fallback(pid: u32) {
        if pid == 0 {
            return;
        }
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !h.is_null() {
                let _ = TerminateProcess(h, 1);
                CloseHandle(h);
            }
        }
    }

    impl ChildGroup {
        pub fn track_child(child: &Child) -> Self {
            let pid = child.id();
            unsafe {
                let job: HANDLE = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return Self { job: 0, fallback_pid: pid, armed: true };
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags =
                    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
                let _ = SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast::<c_void>(),
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                let proc_handle = child.as_raw_handle() as HANDLE;
                if AssignProcessToJobObject(job, proc_handle) == 0 {
                    CloseHandle(job);
                    return Self { job: 0, fallback_pid: pid, armed: true };
                }
                let key = job as usize;
                ACTIVE_JOBS.lock().unwrap_or_else(|e| e.into_inner()).push(key);
                Self { job: key, fallback_pid: 0, armed: true }
            }
        }

        pub fn terminate_graceful(&self) {
            self.kill_force();
        }

        pub fn kill_force(&self) {
            if !self.armed {
                return;
            }
            if self.job != 0 {
                let _guard = ACTIVE_JOBS.lock().unwrap_or_else(|e| e.into_inner());
                unsafe {
                    let _ = TerminateJobObject(self.job as HANDLE, 1);
                }
            } else {
                terminate_pid_fallback(self.fallback_pid);
            }
        }

        pub fn disarm(&mut self) {
            self.armed = false;
        }
    }

    impl Drop for ChildGroup {
        fn drop(&mut self) {
            if self.job != 0 {
                // Serialize removal + optional terminate + CloseHandle under ACTIVE_JOBS so ctrl_handler never sees a closed handle.
                let mut jobs = ACTIVE_JOBS.lock().unwrap_or_else(|e| e.into_inner());
                jobs.retain(|h| *h != self.job);
                unsafe {
                    if self.armed {
                        let _ = TerminateJobObject(self.job as HANDLE, 1);
                    }
                    CloseHandle(self.job as HANDLE);
                }
            } else if self.armed {
                terminate_pid_fallback(self.fallback_pid);
            }
        }
    }

    unsafe extern "system" fn ctrl_handler(ctrl_type: u32) -> i32 {
        if matches!(ctrl_type, CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT | CTRL_SHUTDOWN_EVENT) {
            CANCELLED.store(true, Ordering::Relaxed);
            remove_cleanup_files();
            let jobs = ACTIVE_JOBS.lock().unwrap_or_else(|e| e.into_inner());
            for handle in jobs.iter() {
                unsafe {
                    let _ = TerminateJobObject(*handle as HANDLE, 1);
                }
            }
        }
        0
    }

    pub fn terminate_pid_tree(pid: u32) {
        terminate_pid_fallback(pid);
    }

    pub fn install_signal_cleanup() -> Result<()> {
        let ok = unsafe { SetConsoleCtrlHandler(Some(ctrl_handler), 1) };
        if ok == 0 {
            return Err(format!("SetConsoleCtrlHandler failed: {}", std::io::Error::last_os_error()));
        }
        Ok(())
    }
}

#[cfg(not(any(unix, windows)))]
mod imp {
    use super::*;
    pub struct ChildGroup;
    impl ChildGroup {
        pub fn track_child(_child: &Child) -> Self { Self }
        pub fn terminate_graceful(&self) {}
        pub fn kill_force(&self) {}
        pub fn disarm(&mut self) {}
    }
    pub fn terminate_pid_tree(_pid: u32) {}
    pub fn install_signal_cleanup() -> Result<()> { Ok(()) }
}

pub use imp::{ChildGroup, install_signal_cleanup, terminate_pid_tree};
