//! Live process identity; no name guessing.

use windows::{
    Win32::{
        Foundation::*, Storage::Packaging::Appx::GetApplicationUserModelId, System::Threading::*,
    },
    core::PWSTR,
};

struct Process(HANDLE);
impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
pub fn process_identity(pid: u32) -> windows::core::Result<(String, String)> {
    let process = Process(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)? });
    let path = executable_path(&process)?;
    identity_from_process(&process, path)
}

fn executable_path(process: &Process) -> windows::core::Result<String> {
    let mut path = vec![0u16; 32768];
    let mut length = path.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut length,
        )?;
    }
    Ok(String::from_utf16_lossy(&path[..length as usize]))
}

fn identity_from_process(
    process: &Process,
    path: String,
) -> windows::core::Result<(String, String)> {
    let mut app_id = vec![0u16; 1024];
    let mut app_len = app_id.len() as u32;
    let status = unsafe {
        GetApplicationUserModelId(process.0, &mut app_len, Some(PWSTR(app_id.as_mut_ptr())))
    };
    let aumid = if status == ERROR_SUCCESS && app_len > 1 {
        Some(String::from_utf16_lossy(&app_id[..(app_len as usize - 1)]))
    } else {
        None
    };
    let stable = aumid
        .map(|id| format!("aumid:{id}"))
        .unwrap_or_else(|| format!("path:{}", path.to_lowercase()));
    Ok((stable, path))
}
