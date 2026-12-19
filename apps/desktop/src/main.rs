#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() -> anyhow::Result<()> {
    let path = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    let result = desktop_ui::run(path);
    #[cfg(windows)]
    if let Err(error) = &result {
        show_error(error);
    }
    result
}

#[cfg(windows)]
fn show_error(error: &anyhow::Error) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows_sys::core::w;

    let message: Vec<u16> = format!("OpenDesign 无法正常运行：{error}")
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: both strings are NUL-terminated and live until the modal dialog returns.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            w!("OpenDesign"),
            MB_OK | MB_ICONERROR,
        );
    }
}
