//! Named pipes that only the current user can open, with overlapped I/O so that one thread can wait for a message
//! while another sends one (a synchronous pipe handle would make the send wait for the read).

use std::{
    ffi::c_void,
    io::{self, Read, Write},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
            ERROR_PIPE_NOT_CONNECTED, GENERIC_READ, GENERIC_WRITE, HANDLE, HLOCAL, LocalFree, WAIT_OBJECT_0,
        },
        Security::{
            Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
            GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
        },
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING,
            PIPE_ACCESS_DUPLEX, ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
        },
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, GetNamedPipeServerProcessId,
                PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
                WaitNamedPipeW,
            },
            Threading::{CreateEventW, GetCurrentProcess, INFINITE, OpenProcessToken, SetEvent, WaitForMultipleObjects, WaitForSingleObject},
        },
    },
    core::{HSTRING, PCWSTR, PWSTR},
};

const BUFFER: u32 = 64 * 1024;

/// A handle that is closed when dropped. Kernel handles may be used from any thread.
struct Owned(HANDLE);

// SAFETY: a kernel handle is a number the kernel accepts from every thread of the process.
unsafe impl Send for Owned {}
unsafe impl Sync for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn os_error(error: windows::core::Error) -> io::Error {
    // a Win32 error is carried in an HRESULT as 0x8007xxxx
    let code = error.code().0 as u32;
    if code & 0xFFFF_0000 == 0x8007_0000 { io::Error::from_raw_os_error((code & 0xFFFF) as i32) } else { io::Error::other(error) }
}

fn event() -> io::Result<Owned> {
    // manual reset, not set
    unsafe { CreateEventW(None, true, false, None) }.map(Owned).map_err(os_error)
}

/// A pipe name no other run uses. It does not have to be secret: the pipe's access list is what protects it.
pub fn unique_name(prefix: &str) -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u128(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_nanos()));
    format!(r"\\.\pipe\{prefix}.{}.{:016x}", std::process::id(), hasher.finish())
}

/// The security identifier of the user this process runs as, as text (`S-1-5-21-...`).
pub fn current_user_sid() -> io::Result<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).map_err(os_error)?;
        let token = Owned(token);
        let mut needed = 0;
        let _ = GetTokenInformation(token.0, TokenUser, None, 0, &mut needed);
        // u64 elements keep the buffer aligned for TOKEN_USER
        let mut buffer = vec![0u64; (needed as usize).div_ceil(8).max(1)];
        GetTokenInformation(token.0, TokenUser, Some(buffer.as_mut_ptr().cast::<c_void>()), needed, &mut needed).map_err(os_error)?;
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text).map_err(os_error)?;
        let sid = text.to_string().map_err(io::Error::other);
        LocalFree(Some(HLOCAL(text.0.cast())));
        sid
    }
}

/// The access list of the pipe: all access for this user, nothing for anyone else, nothing inherited.
fn access_list(sid: &str) -> String {
    format!("D:P(A;;GA;;;{sid})")
}

/// A security descriptor made from the access list; freed when dropped.
struct Descriptor(PSECURITY_DESCRIPTOR);

// SAFETY: the descriptor is plain memory that is only read after it is made.
unsafe impl Send for Descriptor {}
unsafe impl Sync for Descriptor {}

impl Descriptor {
    fn for_current_user() -> io::Result<Self> {
        let text = HSTRING::from(access_list(&current_user_sid()?));
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&text, SDDL_REVISION_1, &mut descriptor, None) }.map_err(os_error)?;
        Ok(Self(descriptor))
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        unsafe {
            LocalFree(Some(HLOCAL(self.0.0)));
        }
    }
}

/// One end of a connected pipe. Reading and writing may happen on two threads at once.
pub struct Pipe {
    handle: Owned,
    /// Set to end the reads and writes that are waiting, and every later one.
    closing: Owned,
}

impl Pipe {
    fn new(handle: Owned) -> io::Result<Self> {
        Ok(Self { handle, closing: event()? })
    }

    /// Run one overlapped operation to its end, or until [`Pipe::shutdown`].
    fn run(&self, start: impl FnOnce(*mut OVERLAPPED) -> windows::core::Result<()>) -> io::Result<usize> {
        // an operation that would end at once must not start after a shutdown either
        if unsafe { WaitForSingleObject(self.closing.0, 0) } == WAIT_OBJECT_0 {
            return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "the connection is closed"));
        }
        let done = event()?;
        let mut overlapped = OVERLAPPED { hEvent: done.0, ..Default::default() };
        if let Err(error) = start(&mut overlapped)
            && error.code() != ERROR_IO_PENDING.to_hresult()
        {
            return Err(os_error(error));
        }
        unsafe {
            if WaitForMultipleObjects(&[done.0, self.closing.0], false, INFINITE) != WAIT_OBJECT_0 {
                let _ = CancelIoEx(self.handle.0, Some(&overlapped));
            }
            let mut count = 0;
            // waits for a cancelled operation too: the kernel must be done with `overlapped` before it goes away
            GetOverlappedResult(self.handle.0, &overlapped, &mut count, true).map_err(os_error)?;
            Ok(count as usize)
        }
    }

    /// End every read and write on this end, those waiting now included.
    pub fn shutdown(&self) {
        unsafe {
            let _ = SetEvent(self.closing.0);
        }
    }

    /// The process at the other end of a pipe this process serves.
    pub fn client_process(&self) -> Option<u32> {
        let mut pid = 0;
        unsafe { GetNamedPipeClientProcessId(self.handle.0, &mut pid) }.ok().map(|_| pid)
    }

    /// The process that serves a pipe this process connected to.
    pub fn server_process(&self) -> Option<u32> {
        let mut pid = 0;
        unsafe { GetNamedPipeServerProcessId(self.handle.0, &mut pid) }.ok().map(|_| pid)
    }
}

/// Whether an error means the other side is gone (the ordinary end of a connection).
fn gone(error: &io::Error) -> bool {
    [ERROR_BROKEN_PIPE, ERROR_PIPE_NOT_CONNECTED, ERROR_NO_DATA]
        .iter()
        .any(|code| error.raw_os_error() == Some(code.0 as i32))
}

impl Read for &Pipe {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let handle = self.handle.0;
        match self.run(|overlapped| unsafe { ReadFile(handle, Some(into), None, Some(overlapped)) }) {
            Err(error) if gone(&error) => Ok(0),
            result => result,
        }
    }
}

impl Write for &Pipe {
    fn write(&mut self, from: &[u8]) -> io::Result<usize> {
        let handle = self.handle.0;
        self.run(|overlapped| unsafe { WriteFile(handle, Some(from), None, Some(overlapped)) })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The serving side: makes one pipe instance after another.
pub struct Listener {
    name: HSTRING,
    descriptor: Descriptor,
    /// The instance the next client will connect to.
    next: std::sync::Mutex<Option<Owned>>,
    stop: Owned,
}

impl Listener {
    /// Fails when the name already exists (someone else made it first).
    pub fn bind(name: &str) -> io::Result<Self> {
        let listener = Self { name: HSTRING::from(name), descriptor: Descriptor::for_current_user()?, next: Default::default(), stop: event()? };
        let first = listener.instance(true)?;
        *listener.next.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(first);
        Ok(listener)
    }

    fn instance(&self, first: bool) -> io::Result<Owned> {
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.descriptor.0.0,
            bInheritHandle: false.into(),
        };
        let mut open = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
        if first {
            open |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        let handle = unsafe {
            CreateNamedPipeW(
                &self.name,
                open,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                BUFFER,
                BUFFER,
                0,
                Some(&attributes),
            )
        };
        if handle.is_invalid() {
            return Err(io::Error::last_os_error());
        }
        Ok(Owned(handle))
    }

    /// Wait for the next client; `None` once [`Listener::stop`] was called. Called from one thread.
    pub fn accept(&self) -> io::Result<Option<Pipe>> {
        let waiting = self.next.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
        let instance = match waiting {
            Some(instance) => instance,
            None => self.instance(false)?,
        };
        let done = event()?;
        let mut overlapped = OVERLAPPED { hEvent: done.0, ..Default::default() };
        unsafe {
            if let Err(error) = ConnectNamedPipe(instance.0, Some(&mut overlapped)) {
                if error.code() == ERROR_IO_PENDING.to_hresult() {
                    if WaitForMultipleObjects(&[done.0, self.stop.0], false, INFINITE) != WAIT_OBJECT_0 {
                        let _ = CancelIoEx(instance.0, Some(&overlapped));
                        let mut count = 0;
                        let _ = GetOverlappedResult(instance.0, &overlapped, &mut count, true);
                        return Ok(None);
                    }
                    let mut count = 0;
                    GetOverlappedResult(instance.0, &overlapped, &mut count, true).map_err(os_error)?;
                } else if error.code() != ERROR_PIPE_CONNECTED.to_hresult() {
                    // a client that came and went before we waited: this instance is spent
                    return Err(os_error(error));
                }
            }
        }
        // the next instance exists before this client is served, so another one never finds no pipe
        if let Ok(next) = self.instance(false) {
            *self.next.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(next);
        }
        Pipe::new(instance).map(Some)
    }

    pub fn stop(&self) {
        unsafe {
            let _ = SetEvent(self.stop.0);
        }
    }
}

/// Connect to a serving pipe, waiting at most `limit` for it to be free.
pub fn connect(name: &str, limit: Duration) -> io::Result<Pipe> {
    let name = HSTRING::from(name);
    let start = Instant::now();
    loop {
        // the server may learn who we are, not act as us
        let opened = unsafe {
            CreateFileW(
                &name,
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                None,
            )
        };
        match opened {
            Ok(handle) => return Pipe::new(Owned(handle)),
            Err(error) => {
                if error.code() != ERROR_PIPE_BUSY.to_hresult() || start.elapsed() >= limit {
                    return Err(os_error(error));
                }
                unsafe {
                    let _ = WaitNamedPipeW(PCWSTR(name.as_ptr()), 100);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Arc, thread};

    #[test]
    fn only_this_user_is_let_in() {
        let sid = current_user_sid().unwrap();
        assert!(sid.starts_with("S-1-"), "{sid}");
        assert_eq!(access_list("S-1-5-21-1"), "D:P(A;;GA;;;S-1-5-21-1)");
    }

    #[test]
    fn names_differ_from_run_to_run() {
        let first = unique_name("Macify.test");
        assert!(first.starts_with(r"\\.\pipe\Macify.test."));
        assert_ne!(first, unique_name("Macify.test"));
    }

    #[test]
    fn one_thread_reads_while_another_writes() {
        let name = unique_name("Macify.test");
        let listener = Listener::bind(&name).unwrap();
        assert!(Listener::bind(&name).is_err(), "a name that exists is not taken over");
        let client = thread::spawn({
            let name = name.clone();
            move || {
                let pipe = connect(&name, Duration::from_secs(5)).unwrap();
                assert_eq!(pipe.server_process(), Some(std::process::id()));
                let mut buffer = [0; 4];
                (&pipe).read_exact(&mut buffer).unwrap();
                (&pipe).write_all(&buffer).unwrap();
            }
        });
        let pipe = Arc::new(listener.accept().unwrap().unwrap());
        assert_eq!(pipe.client_process(), Some(std::process::id()));
        // a read waits on one thread while this one writes: with a synchronous handle this would never end
        let reader = thread::spawn({
            let pipe = pipe.clone();
            move || {
                let mut buffer = [0; 4];
                (&*pipe).read_exact(&mut buffer).unwrap();
                buffer
            }
        });
        thread::sleep(Duration::from_millis(30));
        (&*pipe).write_all(b"ping").unwrap();
        assert_eq!(&reader.join().unwrap(), b"ping");
        client.join().unwrap();
        let mut buffer = [0; 4];
        assert_eq!((&*pipe).read(&mut buffer).unwrap(), 0, "the other side left: an ordinary end");
    }

    #[test]
    fn shutdown_ends_a_waiting_read() {
        let name = unique_name("Macify.test");
        let listener = Listener::bind(&name).unwrap();
        let client = connect(&name, Duration::from_secs(5)).unwrap();
        let pipe = Arc::new(listener.accept().unwrap().unwrap());
        let reader = thread::spawn({
            let pipe = pipe.clone();
            move || (&*pipe).read(&mut [0; 8])
        });
        thread::sleep(Duration::from_millis(30));
        pipe.shutdown();
        assert!(reader.join().unwrap().is_err());
        assert!((&*pipe).write(b"late").is_err());
        drop(client);
    }

    #[test]
    fn stop_ends_a_waiting_accept() {
        let listener = Arc::new(Listener::bind(&unique_name("Macify.test")).unwrap());
        let waiting = thread::spawn({
            let listener = listener.clone();
            move || listener.accept().map(|pipe| pipe.is_some())
        });
        thread::sleep(Duration::from_millis(30));
        listener.stop();
        assert!(!waiting.join().unwrap().unwrap());
    }
}
