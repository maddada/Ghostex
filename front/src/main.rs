#![windows_subsystem = "windows"]
// Stand-in for Ghostex's window. Ctrl+G: machine_editor_front.rs (the app's file, unchanged) watches, and a second,
// background process starts `ghostex prompt-editor <file>`, as gxserver's terminal does. Ctrl+N: the same without the watch
mod machine_editor_front;
mod support_logs {
    pub enum GpuiSupportLog { HostLifecycle }
    pub fn append_always(_: GpuiSupportLog, name: &str, value: serde_json::Value) {
        use std::io::Write;
        let mut log = std::fs::OpenOptions::new().create(true).append(true).open(r"C:\look\front.log").unwrap();
        writeln!(log, "{name} {value}").unwrap();
    }
}
use std::os::windows::process::CommandExt;
use windows_sys::Win32::{Foundation::*, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};
const GO: &str = r"C:\look\go.txt";
fn broker() -> ! {
    loop {
        std::thread::sleep(std::time::Duration::from_millis(50));
        if let Ok(file) = std::fs::read_to_string(GO) && !file.trim().is_empty() && std::fs::remove_file(GO).is_ok() {
            let editor = if file.contains("classic") { "charmap.exe" } else { "notepad.exe" };
            let _ = std::process::Command::new(r"C:\harness\release\ghostex.exe").args(["prompt-editor", file.trim()]).env("EDITOR_CMD", editor).creation_flags(0x0800_0000).spawn();
        }
    }
}
unsafe extern "system" fn on(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == WM_CHAR && (w == 7 || w == 14) {
        // as the rule is for a person at the computer: no other program may take the front from here on
        if std::path::Path::new(r"C:\look\lock-on").exists() {
            let locked = unsafe { LockSetForegroundWindow(LSFW_LOCK) };
            std::fs::write(r"C:\look\locked.txt", format!("locked {locked}")).unwrap();
        }
        if w == 7 { machine_editor_front::MachineEditorWatch::start_at_key(); }
        let _ = std::fs::copy(r"C:\look\next.txt", GO);
        return 0;
    }
    if message == WM_DESTROY { std::process::exit(0) }
    unsafe { DefWindowProcW(window, message, w, l) }
}
fn main() {
    if std::env::args().nth(1).as_deref() == Some("broker") { broker() }
    if std::env::args().nth(1).as_deref() == Some("none") { return }
    // what Windows does for a person: nobody else may take the front for 200 s after a key. GitHub's machine may have it off
    let lock = || unsafe { let mut ms = 0u32; SystemParametersInfoW(SPI_GETFOREGROUNDLOCKTIMEOUT, 0, &mut ms as *mut u32 as _, 0); ms };
    let before = lock();
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (class, title) = (wide("RyeHost"), wide("RYE host"));
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let mut c: WNDCLASSW = std::mem::zeroed();
        c.lpfnWndProc = Some(on); c.hInstance = instance; c.lpszClassName = class.as_ptr(); c.hbrBackground = 17 as _;
        RegisterClassW(&c);
        CreateWindowExW(0, class.as_ptr(), title.as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_MAXIMIZE, 0, 0, 1024, 700, std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null());
        let set = SystemParametersInfoW(SPI_SETFOREGROUNDLOCKTIMEOUT, 0, 200_000usize as _, SPIF_SENDCHANGE);
        std::fs::write(r"C:\look\lock.txt", format!("front lock: was {before} ms, set {set}, now {} ms", lock())).unwrap();
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 { TranslateMessage(&m); DispatchMessageW(&m); }
    }
}
