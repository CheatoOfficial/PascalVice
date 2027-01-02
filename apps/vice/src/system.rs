//! The Windows calls the standard library has no words for.

use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    DICS_FLAG_GLOBAL, DIGCF_PRESENT, DIREG_DRV, GUID_DEVCLASS_DISPLAY, SP_DEVINFO_DATA,
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
    SetupDiOpenDevRegKey,
};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT};
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Registry::{
    HKEY, KEY_QUERY_VALUE, RRF_RT_REG_QWORD, RRF_RT_REG_SZ, RegCloseKey, RegGetValueW,
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW, ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowRect, GetWindowThreadProcessId, IDOK, IDYES, IsWindowVisible,
    MESSAGEBOX_STYLE, MessageBoxW, SW_HIDE, SW_SHOWNORMAL,
};
use windows_sys::core::{BOOL, PCWSTR, w};

/// Text as Windows takes it.
pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// A message box; whether it was answered with Yes or OK.
pub fn say(owner: HWND, text: &str, kind: MESSAGEBOX_STYLE) -> bool {
    // SAFETY: both texts end with a zero and outlive the call.
    let answer = unsafe { MessageBoxW(owner, wide(text).as_ptr(), w!("PascalVice"), kind) };
    answer == IDYES || answer == IDOK
}

/// Opens a folder or a web page the way a double-click does.
pub fn open(target: impl AsRef<OsStr>) {
    // SAFETY: the texts end with a zero and outlive the call.
    unsafe {
        ShellExecuteW(
            null_mut(),
            w!("open"),
            wide(target).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
}

/// The bytes free for us on the drive of a folder.
pub fn free_space(folder: &Path) -> Option<u64> {
    let mut free = 0;
    // SAFETY: the path ends with a zero, and `free` outlives the call.
    let known =
        unsafe { GetDiskFreeSpaceExW(wide(folder).as_ptr(), &mut free, null_mut(), null_mut()) };
    (known != 0).then_some(free)
}

/// Lets the player pick a file named `name`.
pub fn pick(owner: HWND, title: &str, name: &str, start: &Path) -> Option<PathBuf> {
    let filter: Vec<u16> = format!("{name}\0{name}\0\0").encode_utf16().collect();
    let (title, start) = (wide(title), wide(start));
    let mut file = [0u16; 2048];
    let mut ask = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        lpstrInitialDir: start.as_ptr(),
        lpstrTitle: title.as_ptr(),
        Flags: OFN_FILEMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: every text ends with a zero and, like `file`, outlives the call.
    let picked = unsafe { GetOpenFileNameW(&mut ask) } != 0;
    let end = file.iter().position(|&c| c == 0).unwrap_or(0);
    (picked && end > 0).then(|| std::ffi::OsString::from_wide(&file[..end]).into())
}

/// The graphics card with the most memory of those in the PC: its name with
/// its driver's version, and the memory in GiB.
pub fn card() -> Option<(String, f64)> {
    let mut device = SP_DEVINFO_DATA {
        cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
        ..Default::default()
    };
    let mut best: Option<(String, f64)> = None;
    // SAFETY: `device` says its size and outlives the calls; the list and
    // each key are ours, and closed after their last use. Windows refuses a
    // list or a key it could not open.
    unsafe {
        let all = SetupDiGetClassDevsW(&GUID_DEVCLASS_DISPLAY, null(), null_mut(), DIGCF_PRESENT);
        let mut n = 0;
        while SetupDiEnumDeviceInfo(all, n, &mut device) != 0 {
            n += 1;
            let key = SetupDiOpenDevRegKey(
                all,
                &device,
                DICS_FLAG_GLOBAL,
                0,
                DIREG_DRV,
                KEY_QUERY_VALUE,
            );
            let memory = number(key, w!("HardwareInformation.qwMemorySize"));
            if let Some(memory) = memory.map(|bytes| bytes as f64 / (1u64 << 30) as f64)
                && best.as_ref().is_none_or(|(_, most)| memory > *most)
            {
                let name = words(key, w!("DriverDesc"));
                best = Some((
                    format!("{name} {}", words(key, w!("DriverVersion"))),
                    memory,
                ));
            }
            RegCloseKey(key);
        }
        SetupDiDestroyDeviceInfoList(all);
    }
    best
}

/// The processor's name as Windows gives it; `None` if it does not.
pub fn cpu() -> Option<String> {
    use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    // SAFETY: both names end with a zero; `words` sizes its own buffer.
    let name = unsafe {
        let mut key: HKEY = null_mut();
        let path = w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0");
        if windows_sys::Win32::System::Registry::RegOpenKeyExW(HKEY_LOCAL_MACHINE, path, 0, KEY_QUERY_VALUE, &mut key) != 0 {
            return None;
        }
        let name = words(key, w!("ProcessorNameString"));
        RegCloseKey(key);
        name
    };
    Some(name.trim().to_owned()).filter(|n| !n.is_empty())
}

/// Installed physical memory in GiB, rounded down; `None` if Windows will not say.
pub fn ram_gib() -> Option<u64> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status` is initialized with its size and outlives the call.
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then_some(status.ullTotalPhys >> 30)
}

/// A number in the registry.
///
/// # Safety
/// `name` must end with a zero.
unsafe fn number(key: HKEY, name: PCWSTR) -> Option<u64> {
    let mut value = 0u64;
    let mut size = size_of::<u64>() as u32;
    let to = (&raw mut value).cast();
    // SAFETY: `value` is as large as said and outlives the call.
    let answer = unsafe {
        RegGetValueW(
            key,
            null(),
            name,
            RRF_RT_REG_QWORD,
            null_mut(),
            to,
            &mut size,
        )
    };
    (answer == 0).then_some(value)
}

/// A text in the registry; empty if it is not there.
///
/// # Safety
/// `name` must end with a zero.
unsafe fn words(key: HKEY, name: PCWSTR) -> String {
    let mut text = [0u16; 256];
    let mut size = size_of_val(&text) as u32;
    let to = text.as_mut_ptr().cast();
    // SAFETY: `text` is as large as said and outlives the call.
    let answer =
        unsafe { RegGetValueW(key, null(), name, RRF_RT_REG_SZ, null_mut(), to, &mut size) };
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(if answer == 0 { &text[..end] } else { &[] })
}

/// Runs a program with administrator rights, which Windows asks the player
/// for, and returns its exit code; `None` if they were not given.
pub fn as_administrator(owner: HWND, program: &Path, argument: &str) -> Option<u32> {
    let folder = wide(program.parent()?);
    let (program, argument) = (wide(program), wide(argument));
    let mut run = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        hwnd: owner,
        lpVerb: w!("runas"),
        lpFile: program.as_ptr(),
        lpParameters: argument.as_ptr(),
        lpDirectory: folder.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };
    let mut code = 0;
    // SAFETY: the texts outlive the calls; the process handle is ours to close.
    unsafe {
        if ShellExecuteExW(&mut run) == 0 || run.hProcess.is_null() {
            return None;
        }
        WaitForSingleObject(run.hProcess, INFINITE);
        let known = GetExitCodeProcess(run.hProcess, &mut code) != 0;
        CloseHandle(run.hProcess);
        known.then_some(code)
    }
}

/// Whether a process shows a window of its own.
pub fn shows_a_window(process: u32) -> bool {
    struct Search {
        process: u32,
        found: bool,
    }
    unsafe extern "system" fn look(window: HWND, search: LPARAM) -> BOOL {
        // SAFETY: `search` is the `Search` below, which nobody else holds
        // while the windows are listed.
        let search = unsafe { &mut *(search as *mut Search) };
        let (mut owner, mut place) = (0, RECT::default());
        // SAFETY: both results outlive the calls.
        let large = unsafe {
            GetWindowThreadProcessId(window, &mut owner);
            owner == search.process
                && IsWindowVisible(window) != 0
                && GetWindowRect(window, &mut place) != 0
                && place.right - place.left >= 200
        };
        search.found |= large;
        BOOL::from(!search.found)
    }
    let mut search = Search {
        process,
        found: false,
    };
    // SAFETY: `look` has the form asked for, and `search` outlives the call.
    unsafe { EnumWindows(Some(look), &raw mut search as LPARAM) };
    search.found
}

/// Processes that end together, at the latest with the launcher.
pub struct Together(HANDLE);

// SAFETY: a job's handle may be used from any thread.
unsafe impl Send for Together {}
// SAFETY: as above; every call on it is one Windows call.
unsafe impl Sync for Together {}

impl Together {
    pub fn new() -> Self {
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `limits` has the size said and outlives the call.
        unsafe {
            let job = CreateJobObjectW(null(), null());
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            Self(job)
        }
    }

    pub fn add(&self, child: &Child) {
        // SAFETY: the child's handle is open as long as `child` is.
        unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle()) };
    }

    pub fn end(&self) {
        // SAFETY: ends only what was added.
        unsafe { TerminateJobObject(self.0, 1) };
    }
}

impl Drop for Together {
    fn drop(&mut self) {
        // SAFETY: the handle is ours.
        unsafe { CloseHandle(self.0) };
    }
}

/// The main screen's refresh rate, in times a second; 60 if Windows does not
/// say.
pub fn refresh() -> u32 {
    use windows_sys::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: `mode` says how large it is and outlives the call.
    let ok = unsafe { EnumDisplaySettingsW(null(), ENUM_CURRENT_SETTINGS, &mut mode) } != 0;
    if ok && mode.dmDisplayFrequency > 1 { mode.dmDisplayFrequency } else { 60 }
}

/// Folders a copy of the game is often in, looked into first and deepest.
fn usual_places(drive: &Path) -> Vec<(PathBuf, usize)> {
    [
        (r"Program Files (x86)\Steam\steamapps\common", 2),
        (r"Program Files\Steam\steamapps\common", 2),
        (r"SteamLibrary\steamapps\common", 2),
        (r"Steam\steamapps\common", 2),
        (r"XboxGames", 3),
        (r"Xbox Games", 3),
        (r"Program Files\Epic Games", 2),
        (r"Epic Games", 2),
        (r"Program Files\Rockstar Games", 2),
        (r"Rockstar Games", 2),
        (r"Games", 3),
    ]
    .into_iter()
    .map(|(p, depth)| (drive.join(p), depth))
    .collect()
}

/// Folders not worth looking into for a game.
fn not_there(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.starts_with('$')
        || name.starts_with('.')
        || [
            "windows",
            "programdata",
            "system volume information",
            "recovery",
            "appdata",
            "node_modules",
            "windowsapps",
            "msocache",
            "perflogs",
            "intel",
            "amd",
            "nvidia",
        ]
        .contains(&name.as_str())
}

/// Looks for the game's program (`name`) on this PC's own drives: first in
/// the folders where launchers put games, then anywhere a few folders deep.
/// Gives up after `budget` folders.
pub fn find_game(name: &str, budget: usize) -> Option<PathBuf> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    // SAFETY: no arguments; a bit for each drive letter.
    let drives = unsafe { GetLogicalDrives() };
    let roots: Vec<PathBuf> = (0..26)
        .filter(|i| drives & (1 << i) != 0)
        .map(|i| PathBuf::from(format!("{}:\\", char::from(b'A' + i as u8))))
        // SAFETY: the name ends with a zero. 3: a fixed drive.
        .filter(|root| unsafe { GetDriveTypeW(wide(root).as_ptr()) } == 3)
        .collect();
    let mut looked = 0;
    let search = |start: &Path, depth: usize, looked: &mut usize| -> Option<PathBuf> {
        let mut now = vec![start.to_path_buf()];
        for _ in 0..=depth {
            let mut next = Vec::new();
            for folder in now {
                // The program with the game's data beside it: a lone copy
                // of the program is not a game.
                if folder.join(name).is_file() && folder.join("common.rpf").is_file() {
                    return Some(folder);
                }
                *looked += 1;
                if *looked > budget {
                    return None;
                }
                let Ok(entries) = std::fs::read_dir(&folder) else { continue };
                for entry in entries.flatten() {
                    let ok = entry.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink());
                    if ok && !not_there(&entry.file_name().to_string_lossy()) {
                        next.push(entry.path());
                    }
                }
            }
            now = next;
        }
        None
    };
    for root in &roots {
        for (place, depth) in usual_places(root) {
            if place.is_dir()
                && let Some(found) = search(&place, depth, &mut looked)
            {
                return Some(found);
            }
        }
    }
    for root in &roots {
        if let Some(found) = search(root, 3, &mut looked) {
            return Some(found);
        }
    }
    None
}
