//! Starts a program that keeps running (gxserver, an ssh connection, the Easy Connect helper, the code editor's server) without handing it what other parts of this app have open.
//!
//! CDXC:BrowserPane 2026-12-29 WHY:
//! On Windows a web page stayed white or dark until Ghostex was restarted, mostly at the first start after an installation or an update. Chromium makes the pipe to its graphics process inheritable while it launches it, and `std::process::Command` hands a child every inheritable handle, so a program started in that moment keeps a copy for as long as it runs. The connections to other computers were caught with it: Windows checks the new browser helper before it lets it start, which stretches that moment over the start of the connections (9 of 10 starts, none of 11 with a helper Windows already knew). Chromium learns only from that pipe closing that its graphics process ended: with a copy open elsewhere it waits for the dead one and starts no new one, and no page draws again. It came back 0.1 s after the connections were closed.
//! WHY not `CommandExt::inherit_handles(false)`: the child then gets no usable standard streams, and gxserver's launch log and ssh's errors are read from them.
//! WHY only programs that keep running: a short one lets go when it ends, and its output is read to the end. Rust's own starts wait for each other so that none gets another's pipes; these starts can't join that wait, so a program started in the same moment the usual way can still get a pipe of theirs, and the end of the output then comes only when that program ends too. So nobody waits for that end without a limit (`leave_reader_after`).
//! On macOS and Linux Rust opens everything closed to children, so there this is a usual start.

use std::fs::File;
#[cfg(not(windows))]
use std::io;
use std::process::Command;
use std::thread::{sleep, JoinHandle};
use std::time::{Duration, Instant};

/// Where one standard stream of the program leads.
pub enum Stream {
    Nowhere,
    /// To this app, through the child's `stdin`, `stdout` or `stderr`.
    Piped,
    File(File),
}

/// How a program that keeps running is started. What `command` says about streams, creation flags
/// or a cleared environment doesn't count. On Windows its program must be the full path of an
/// `.exe`, whose ending may be left out: a script (`.cmd`, `.bat`) or a bare name doesn't start.
pub struct LastingProgram {
    pub stdin: Stream,
    pub stdout: Stream,
    pub stderr: Stream,
    /// Windows: it leads its own Ctrl+C group.
    pub own_ctrl_c_group: bool,
}

/// Waits up to `most` for the thread that reads an ended program's output, then leaves it: a program
/// started in the same moment may still hold the other end of the pipe (see the top of this file).
pub fn leave_reader_after<T>(reader: JoinHandle<T>, most: Duration) {
    let deadline = Instant::now() + most;
    while !reader.is_finished() {
        if Instant::now() >= deadline {
            return;
        }
        sleep(Duration::from_millis(10));
    }
    let _ = reader.join();
}

#[cfg(not(windows))]
pub use std::process::Child as LastingChild;

#[cfg(not(windows))]
impl LastingProgram {
    pub fn spawn(self, command: &mut Command) -> io::Result<LastingChild> {
        use std::process::Stdio;
        let stdio = |stream| match stream {
            Stream::Nowhere => Stdio::null(),
            Stream::Piped => Stdio::piped(),
            Stream::File(file) => Stdio::from(file),
        };
        command
            .stdin(stdio(self.stdin))
            .stdout(stdio(self.stdout))
            .stderr(stdio(self.stderr))
            .spawn()
    }
}

#[cfg(windows)]
pub use windows::LastingChild;

#[cfg(windows)]
mod windows {
    use std::collections::BTreeMap;
    use std::ffi::{OsStr, OsString};
    use std::io::{PipeReader, PipeWriter};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    use std::os::windows::process::ExitStatusExt;
    use std::path::Path;
    use std::process::ExitStatus;
    use std::{io, ptr};

    use windows_sys::Win32::Foundation::{
        SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
        InitializeProcThreadAttributeList, TerminateProcess, UpdateProcThreadAttribute,
        WaitForSingleObject, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
        CREATE_UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO_PRESENT, INFINITE, PROCESS_INFORMATION,
        PROC_THREAD_ATTRIBUTE_HANDLE_LIST, STARTF_USESTDHANDLES, STARTUPINFOEXW,
    };

    use super::{Command, File, LastingProgram, Stream};

    /// The started program, used like a `std::process::Child`, which can't be made from outside.
    /// Its streams are plain pipes: std's `ChildStdin` and its siblings only take pipes opened for
    /// overlapped reads and writes.
    pub struct LastingChild {
        process: OwnedHandle,
        pid: u32,
        pub stdin: Option<PipeWriter>,
        pub stdout: Option<PipeReader>,
        pub stderr: Option<PipeReader>,
    }

    impl AsRawHandle for LastingChild {
        fn as_raw_handle(&self) -> RawHandle {
            self.process.as_raw_handle()
        }
    }

    impl LastingChild {
        pub fn id(&self) -> u32 {
            self.pid
        }

        pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            self.ended_within(0)
        }

        pub fn wait(&mut self) -> io::Result<ExitStatus> {
            drop(self.stdin.take());
            self.ended_within(INFINITE)?
                .ok_or_else(|| io::ErrorKind::TimedOut.into())
        }

        pub fn kill(&mut self) -> io::Result<()> {
            // SAFETY: the process handle is open as long as `self` is.
            if unsafe { TerminateProcess(self.process.as_raw_handle() as HANDLE, 1) } != 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            // One that ended already can't be ended again.
            match self.try_wait() {
                Ok(Some(_)) => Ok(()),
                _ => Err(error),
            }
        }

        fn ended_within(&self, milliseconds: u32) -> io::Result<Option<ExitStatus>> {
            let process = self.process.as_raw_handle() as HANDLE;
            let mut code = 0;
            // SAFETY: the process handle is open as long as `self` is.
            unsafe {
                match WaitForSingleObject(process, milliseconds) {
                    WAIT_OBJECT_0 => {}
                    WAIT_TIMEOUT => return Ok(None),
                    _ => return Err(io::Error::last_os_error()),
                }
                if GetExitCodeProcess(process, &mut code) == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(Some(ExitStatus::from_raw(code)))
        }
    }

    impl LastingProgram {
        pub fn spawn(self, command: &mut Command) -> io::Result<LastingChild> {
            let program = with_exe(command.get_program());
            if !Path::new(&program).is_absolute() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "a program that keeps running is started by its full path",
                ));
            }
            let application = wide(&program)?;
            let mut command_line = command_line(&program, command)?;
            let environment = environment(command)?;
            let folder = command
                .get_current_dir()
                .map(|folder| wide(&start_folder(folder)))
                .transpose()?;

            let (stdin, our_stdin) = child_end(self.stdin, true)?;
            let (stdout, our_stdout) = child_end(self.stdout, false)?;
            let (stderr, our_stderr) = child_end(self.stderr, false)?;
            let streams: [HANDLE; 3] =
                [&stdin, &stdout, &stderr].map(|end| end.as_raw_handle() as HANDLE);
            let only_these = HandleList::new(&streams)?;

            // SAFETY: a zeroed STARTUPINFOEXW is a valid empty one.
            let mut startup: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
            startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            [
                startup.StartupInfo.hStdInput,
                startup.StartupInfo.hStdOutput,
                startup.StartupInfo.hStdError,
            ] = streams;
            startup.lpAttributeList = only_these.list();
            let mut flags =
                CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT;
            if self.own_ctrl_c_group {
                flags |= CREATE_NEW_PROCESS_GROUP;
            }
            // SAFETY: a zeroed PROCESS_INFORMATION is a valid empty one.
            let mut started: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
            // SAFETY: every pointer is to a value above that lives past the call, the text ends
            // in a zero, and the handles in the list are open and inheritable.
            let created = unsafe {
                CreateProcessW(
                    application.as_ptr(),
                    command_line.as_mut_ptr(),
                    ptr::null(),
                    ptr::null(),
                    1,
                    flags,
                    environment.as_ptr().cast(),
                    folder
                        .as_ref()
                        .map_or(ptr::null(), |folder| folder.as_ptr()),
                    (&raw const startup).cast(),
                    &mut started,
                )
            };
            if created == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: both handles are new and nobody else's.
            let process = unsafe {
                drop(OwnedHandle::from_raw_handle(started.hThread as RawHandle));
                OwnedHandle::from_raw_handle(started.hProcess as RawHandle)
            };
            Ok(LastingChild {
                process,
                pid: started.dwProcessId,
                stdin: our_stdin.map(PipeWriter::from),
                stdout: our_stdout.map(PipeReader::from),
                stderr: our_stderr.map(PipeReader::from),
            })
        }
    }

    /// The child's end of a stream, inheritable, and for a pipe this app's end, which is not.
    fn child_end(
        stream: Stream,
        child_reads: bool,
    ) -> io::Result<(OwnedHandle, Option<OwnedHandle>)> {
        let (child, ours) = match stream {
            Stream::Nowhere => {
                let nowhere = File::options()
                    .read(child_reads)
                    .write(!child_reads)
                    .open("NUL")?;
                (OwnedHandle::from(nowhere), None)
            }
            Stream::File(file) => (OwnedHandle::from(file), None),
            Stream::Piped => {
                let (read, write) = io::pipe()?;
                let (read, write) = (OwnedHandle::from(read), OwnedHandle::from(write));
                if child_reads {
                    (read, Some(write))
                } else {
                    (write, Some(read))
                }
            }
        };
        // SAFETY: the handle is open.
        let inheritable = unsafe {
            SetHandleInformation(
                child.as_raw_handle() as HANDLE,
                HANDLE_FLAG_INHERIT,
                HANDLE_FLAG_INHERIT,
            )
        };
        if inheritable == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((child, ours))
    }

    /// The start attribute that names the only handles the child gets.
    struct HandleList<'a> {
        attributes: Vec<usize>,
        _handles: &'a [HANDLE],
    }

    impl<'a> HandleList<'a> {
        fn new(handles: &'a [HANDLE]) -> io::Result<Self> {
            let mut size = 0;
            // SAFETY: the first call only says how much room one attribute takes; the second gets
            // that room, and the handles outlive the list (`'a`).
            unsafe {
                InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &mut size);
                let mut attributes = vec![0usize; size.div_ceil(size_of::<usize>())];
                if InitializeProcThreadAttributeList(
                    attributes.as_mut_ptr().cast(),
                    1,
                    0,
                    &mut size,
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                let list = Self {
                    attributes,
                    _handles: handles,
                };
                if UpdateProcThreadAttribute(
                    list.list(),
                    0,
                    PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                    handles.as_ptr().cast(),
                    size_of_val(handles),
                    ptr::null_mut(),
                    ptr::null(),
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(list)
            }
        }

        fn list(&self) -> *mut core::ffi::c_void {
            self.attributes.as_ptr().cast_mut().cast()
        }
    }

    impl Drop for HandleList<'_> {
        fn drop(&mut self) {
            // SAFETY: only an initialized list becomes a `HandleList`.
            unsafe { DeleteProcThreadAttributeList(self.list()) }
        }
    }

    /// `text` with the zero Windows ends it at; a zero inside would cut it short.
    fn wide(text: &OsStr) -> io::Result<Vec<u16>> {
        let mut wide: Vec<u16> = text.encode_wide().collect();
        if wide.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        wide.push(0);
        Ok(wide)
    }

    /// `program`, or the `.exe` of that name when its ending was left out, as `std::process::Command`
    /// finds it: the code editor looks for Node by a path without one.
    fn with_exe(program: &OsStr) -> OsString {
        let named = program.to_string_lossy().to_lowercase().ends_with(".exe");
        let mut full = program.to_owned();
        full.push(".exe");
        if !named && Path::new(&full).is_file() {
            full
        } else {
            program.to_owned()
        }
    }

    /// `folder` the way Windows takes it to start a program in: without a leading `\\?\`.
    fn start_folder(folder: &Path) -> OsString {
        let units: Vec<u16> = folder.as_os_str().encode_wide().collect();
        let after = |prefix: &str| units.strip_prefix(&*prefix.encode_utf16().collect::<Vec<_>>());
        if let Some(share) = after(r"\\?\UNC\") {
            let mut path = OsString::from(r"\\");
            path.push(OsString::from_wide(share));
            path
        } else {
            OsString::from_wide(after(r"\\?\").unwrap_or(&units))
        }
    }

    /// The program and its arguments as one line, quoted the way `std::process::Command` does it.
    fn command_line(program: &OsStr, command: &Command) -> io::Result<Vec<u16>> {
        const QUOTE: u16 = b'"' as u16;
        const BACKSLASH: u16 = b'\\' as u16;
        let mut line = vec![QUOTE];
        line.extend(program.encode_wide());
        line.push(QUOTE);
        for argument in command.get_args() {
            line.push(b' ' as u16);
            let bytes = argument.as_encoded_bytes();
            let quoted = bytes.is_empty() || bytes.iter().any(|byte| matches!(byte, b' ' | b'\t'));
            if quoted {
                line.push(QUOTE);
            }
            let mut backslashes = 0;
            for unit in argument.encode_wide() {
                if unit == BACKSLASH {
                    backslashes += 1;
                } else {
                    if unit == QUOTE {
                        // Doubles those before it and escapes the quote itself.
                        line.extend(std::iter::repeat_n(BACKSLASH, backslashes + 1));
                    }
                    backslashes = 0;
                }
                line.push(unit);
            }
            if quoted {
                line.extend(std::iter::repeat_n(BACKSLASH, backslashes));
                line.push(QUOTE);
            }
        }
        wide(&OsString::from_wide(&line))
    }

    /// This app's environment with what `command` sets and removes. Windows looks a name up
    /// whatever its letter case and wants the names sorted that way.
    fn environment(command: &Command) -> io::Result<Vec<u16>> {
        let key = |name: &OsStr| name.to_string_lossy().to_uppercase();
        let mut variables: BTreeMap<String, (OsString, OsString)> = std::env::vars_os()
            .map(|(name, value)| (key(&name), (name, value)))
            .collect();
        for (name, value) in command.get_envs() {
            match value {
                Some(value) => {
                    variables.insert(key(name), (name.to_owned(), value.to_owned()));
                }
                None => {
                    variables.remove(&key(name));
                }
            }
        }
        let mut block = Vec::new();
        for (name, value) in variables.into_values() {
            let mut entry = name;
            entry.push("=");
            entry.push(value);
            block.extend(wide(&entry)?);
        }
        // An empty block still ends in two zeros.
        if block.is_empty() {
            block.push(0);
        }
        block.push(0);
        Ok(block)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::{LastingProgram, Stream};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::windows::io::AsRawHandle;
    use std::process::Command;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT};

    /// A pipe another part of the app has open while the program starts, as Chromium's to its
    /// graphics process: it must close when that part closes it, not when the program ends.
    #[test]
    fn a_program_that_keeps_running_holds_no_pipe_of_others() {
        let (mut read, write) = std::io::pipe().unwrap();
        // SAFETY: the handle is open.
        let inheritable = unsafe {
            SetHandleInformation(
                write.as_raw_handle() as HANDLE,
                HANDLE_FLAG_INHERIT,
                HANDLE_FLAG_INHERIT,
            )
        };
        assert_ne!(inheritable, 0);
        let system = std::env::var("SystemRoot").unwrap();
        let mut command = Command::new(format!(r"{system}\System32\cmd.exe"));
        command
            .args(["/d", "/c", "echo %SAID% & ping -n 6 127.0.0.1 >nul"])
            .env("said", "hello there");
        let started = Instant::now();
        let mut child = LastingProgram {
            stdin: Stream::Nowhere,
            stdout: Stream::Piped,
            stderr: Stream::Nowhere,
            own_ctrl_c_group: false,
        }
        .spawn(&mut command)
        .unwrap();
        drop(write);
        assert_eq!(read.read(&mut [0; 1]).unwrap(), 0);
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "it held the pipe"
        );
        assert!(child.try_wait().unwrap().is_none());

        let mut said = [0; 11];
        child.stdout.take().unwrap().read_exact(&mut said).unwrap();
        assert_eq!(&said, b"hello there");
        child.kill().unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(1));
        child.kill().unwrap();
    }

    /// All three streams through pipes of ours, line by line, as the callers use them.
    #[test]
    fn its_streams_reach_this_app() {
        let system = std::env::var("SystemRoot").unwrap();
        let mut command = Command::new(format!(r"{system}\System32\cmd.exe"));
        command.args([
            "/d",
            "/v:on",
            "/c",
            "set /p LINE=& echo out !LINE!& echo err !LINE!>&2",
        ]);
        let mut child = LastingProgram {
            stdin: Stream::Piped,
            stdout: Stream::Piped,
            stderr: Stream::Piped,
            own_ctrl_c_group: false,
        }
        .spawn(&mut command)
        .unwrap();
        child.stdin.as_mut().unwrap().write_all(b"one\r\n").unwrap();
        let first = |stream| BufReader::new(stream).lines().next().unwrap().unwrap();
        assert_eq!(first(child.stdout.take().unwrap()), "out one");
        assert_eq!(first(child.stderr.take().unwrap()), "err one");
        assert_eq!(child.wait().unwrap().code(), Some(0));
    }

    /// The code editor names Node without `.exe` and starts in the project's folder, which can be
    /// saved with a leading `\\?\`.
    #[test]
    fn it_starts_without_the_ending_and_in_a_verbatim_folder() {
        let system = std::env::var("SystemRoot").unwrap();
        let mut command = Command::new(format!(r"{system}\System32\cmd"));
        command
            .args(["/d", "/c", "cd"])
            .current_dir(format!(r"\\?\{system}"));
        let mut child = LastingProgram {
            stdin: Stream::Nowhere,
            stdout: Stream::Piped,
            stderr: Stream::Nowhere,
            own_ctrl_c_group: false,
        }
        .spawn(&mut command)
        .unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let folder = stdout.lines().next().unwrap().unwrap();
        assert!(folder.eq_ignore_ascii_case(&system), "{folder}");
        assert_eq!(child.wait().unwrap().code(), Some(0));
    }
}
