#![windows_subsystem = "windows"]

// The scheduler creates a console before PowerShell processes -WindowStyle.
// Keep this GUI host separate from JACK.exe so setup can replace the tray
// while the task is waiting for the update script to finish.
use std::{
    io,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Command, ExitCode, Stdio},
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

fn powershell() -> io::Result<Command> {
    let windows = std::env::var_os("SystemRoot").ok_or(io::ErrorKind::NotFound)?;
    let mut child = Command::new(
        PathBuf::from(windows).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
    );
    child
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden"]);
    Ok(child)
}

fn run() -> io::Result<bool> {
    let script = std::env::current_exe()?.with_file_name("Update-JACK.ps1");
    Ok(powershell()?
        .args(["-ExecutionPolicy", "Bypass", "-File"])
        .arg(script)
        .args(["-Action", "Run"])
        .status()?
        .success())
}

fn main() -> ExitCode {
    if matches!(run(), Ok(true)) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[test]
fn scheduled_powershell_has_no_visible_console() {
    let code = r#"
        $ErrorActionPreference = 'Stop'
        Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices;
        public static class ConsoleWindow {
            [DllImport("kernel32.dll")] public static extern IntPtr GetConsoleWindow();
            [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
        }'
        if ([ConsoleWindow]::IsWindowVisible([ConsoleWindow]::GetConsoleWindow())) { exit 1 }
        exit 0
    "#;
    assert!(
        powershell()
            .unwrap()
            .args(["-Command", code])
            .status()
            .unwrap()
            .success()
    );
}
