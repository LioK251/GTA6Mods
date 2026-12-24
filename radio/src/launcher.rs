use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use gta6_common::ini::Ini;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CreateProcessW, DETACHED_PROCESS,
    PROCESS_INFORMATION, STARTF_USESHOWWINDOW, STARTUPINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWMINNOACTIVE;
use windows::core::{PCWSTR, PWSTR};

use crate::i18n::Service;

/// Finds all running PIDs belonging to a given service AND all of their child processes
/// (critical for Tauri / WebView2 apps like LazyTune whose audio runs in child `msedgewebview2.exe`).
pub fn find_service_process_tree(service: Service) -> Vec<u32> {
    let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return Vec::new();
    };

    let mut roots: HashSet<u32> = HashSet::new();
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();

    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    if unsafe { Process32FirstW(snap, &mut entry) }.is_ok() {
        loop {
            let pid = entry.th32ProcessID;
            let ppid = entry.th32ParentProcessID;
            children.entry(ppid).or_default().push(pid);

            let end = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]).to_ascii_lowercase();
            let matched = match service {
                Service::Local => false,
                Service::Spotify => name == "spotify.exe",
                Service::YouTubeMusic => name.contains("lazytune") && name.ends_with(".exe"),
            };
            if matched {
                roots.insert(pid);
            }
            if unsafe { Process32NextW(snap, &mut entry) }.is_err() {
                break;
            }
        }
    }
    let _ = unsafe { CloseHandle(snap) };

    if roots.is_empty() {
        return Vec::new();
    }

    // Capture one whole tree, never a random Spotify renderer or unrelated sibling.
    let mut top = roots.clone();
    for pid in &roots {
        if let Some(kids) = children.get(pid) {
            for kid in kids {
                top.remove(kid);
            }
        }
    }
    top.into_iter()
        .map(|root| {
            let mut tree = vec![root];
            let mut seen = HashSet::from([root]);
            let mut i = 0;
            while i < tree.len() {
                if let Some(kids) = children.get(&tree[i]) {
                    tree.extend(kids.iter().copied().filter(|id| seen.insert(*id)));
                }
                i += 1;
            }
            tree
        })
        .max_by_key(|tree| (tree.len(), tree[0]))
        .unwrap_or_default()
}

/// Resolves executable path for Spotify Desktop or LazyTune from INI or standard locations.
pub fn resolve_executable(service: Service, ini: &Ini) -> Option<PathBuf> {
    let key = match service {
        Service::Local => return None,
        Service::Spotify => "SpotifyPath",
        Service::YouTubeMusic => "LazyTunePath",
    };
    if let Some(custom) = ini.get("Apps", key) {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            return (p.is_absolute()
                && p.is_file()
                && p.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")))
            .then_some(p);
        }
    }

    match service {
        Service::Local => None,
        Service::Spotify => {
            let candidates = [
                std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Spotify\\Spotify.exe")),
                std::env::var_os("LOCALAPPDATA")
                    .map(|a| PathBuf::from(a).join("Microsoft\\WindowsApps\\Spotify.exe")),
            ];
            candidates.into_iter().flatten().find(|p| p.is_file())
        }
        Service::YouTubeMusic => {
            let mut dirs = Vec::new();
            if let Some(local) = std::env::var_os("LOCALAPPDATA") {
                dirs.push(PathBuf::from(&local).join("Programs\\LazyTune"));
                dirs.push(PathBuf::from(&local).join("LazyTune"));
            }
            let mut found: Vec<PathBuf> = Vec::new();
            for dir in dirs {
                if let Ok(rd) = std::fs::read_dir(&dir) {
                    for entry in rd.flatten() {
                        let path = entry.path();
                        if path.is_file()
                            && let Some(name) = path.file_name().and_then(|n| n.to_str())
                        {
                            let lower = name.to_ascii_lowercase();
                            if lower.contains("lazytune") && lower.ends_with(".exe") {
                                found.push(path);
                            }
                        }
                    }
                }
            }
            found.sort();
            found.pop()
        }
    }
}

/// Launches the player minimized without activating its window so GTA 6 keeps focus.
pub fn launch_background(service: Service, ini: &Ini) -> bool {
    let Some(exe) = resolve_executable(service, ini) else {
        return false;
    };
    launch_minimized_no_focus(&exe, service)
}

fn launch_minimized_no_focus(exe: &Path, service: Service) -> bool {
    let exe_str = exe.as_os_str().to_string_lossy();
    let cmd_str = match service {
        Service::Local => return false,
        Service::Spotify => format!("\"{exe_str}\" --minimized"),
        Service::YouTubeMusic => format!("\"{exe_str}\""),
    };
    let mut cmd_wide: Vec<u16> = OsStr::new(&cmd_str).encode_wide().chain(Some(0)).collect();
    let dir_wide: Option<Vec<u16>> = exe
        .parent()
        .map(|d| d.as_os_str().encode_wide().chain(Some(0)).collect());

    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESHOWWINDOW,
        wShowWindow: SW_SHOWMINNOACTIVE.0 as u16,
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();

    // First try breaking away from VODKA's Job Object so the launched player never keeps
    // VODKA's session lock alive after GTA 6 exits; fall back if breakaway is disallowed.
    let flags_breakaway = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB;
    let flags_fallback = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    let mut try_spawn = |flags| unsafe {
        CreateProcessW(
            PCWSTR::null(),
            Some(PWSTR(cmd_wide.as_mut_ptr())),
            None,
            None,
            false,
            flags,
            None,
            dir_wide
                .as_ref()
                .map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
            &si,
            &mut pi,
        )
    };
    let ok = try_spawn(flags_breakaway).or_else(|_| try_spawn(flags_fallback));
    if ok.is_ok() {
        unsafe {
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
        }
        true
    } else {
        false
    }
}
