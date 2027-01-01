// What `ghostex prompt-editor <file>` does on Windows once Notepad is picked, without the rest of Ghostex
mod platform { #[path = "../process.rs"] pub mod process; }
mod windows_notepad;
use base64::Engine;
fn script(command: &str, file_path: &str) -> String {
    format!(
        "$gxStart = (Get-Date).AddMilliseconds(-50)\n\
         & {command} '{}'\n\
         $gxCode = $LASTEXITCODE\n\
         Get-CimInstance Win32_Process -Filter \"ParentProcessId=$PID\" -ErrorAction SilentlyContinue | \
         Where-Object {{ $_.CreationDate -ge $gxStart -and $_.Name -ne 'conhost.exe' }} | \
         ForEach-Object {{ Wait-Process -Id $_.ProcessId -ErrorAction SilentlyContinue }}\n\
         exit $gxCode",
        file_path.replace('\'', "''")
    )
}
fn main() {
    let file = std::env::args().nth(2).expect("prompt-editor <file>");
    // a Notepad whose start ends at once, as older ones may
    let quick = std::env::var_os("QUICK").is_some();
    let shell = std::env::var("SHELL_EXE").unwrap_or("powershell.exe".into());
    let encoded = base64::engine::general_purpose::STANDARD.encode(if quick { format!("Start-Process notepad.exe -ArgumentList '\"{file}\"'") } else { script(&std::env::var("EDITOR_CMD").unwrap_or("notepad.exe".into()), &file) }.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>());
    let args: Vec<String> = [shell.as_str(), "-NoLogo", "-NonInteractive", "-EncodedCommand", &encoded].map(String::from).to_vec();
    use windows_notepad::Ended;
    match windows_notepad::run(&args, std::path::Path::new("."), std::path::Path::new(&file)).unwrap() {
        Ended::With(status) => std::process::exit(status.code().unwrap_or(0)),
        Ended::OpenAgain => { let s = std::process::Command::new(std::env::current_exe().unwrap()).args(["prompt-editor", &file]).status().unwrap(); std::process::exit(s.code().unwrap_or(0)) }
        Ended::NotSaved => { eprintln!("NOT SAVED"); std::process::exit(1) }
    }
}
