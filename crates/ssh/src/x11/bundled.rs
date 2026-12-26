//! Cygwin/X gets a private installation root (including its Unix socket) per grant.
use super::{Cookie, PROTOCOL};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Cursor, Read},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Condvar, Mutex},
    time::Duration,
};
use tempfile::TempDir;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use windows::Win32::{
    Foundation::HANDLE,
    System::{JobObjects::*, Threading::CREATE_NO_WINDOW},
};
use zeroize::Zeroizing;

const HASH: &str = "1e33b3479bd9510560c2293aac1caaca66772a1cf63a1df4055fc9d2b7b9d3d4";

// SSH workers are detached. Give them time to remove private display files on GUI exit.
static ACTIVE: Mutex<usize> = Mutex::new(0);
static DONE: Condvar = Condvar::new();
struct Lifetime;
impl Lifetime {
    fn new() -> Self {
        *ACTIVE.lock().unwrap() += 1;
        Self
    }
}
impl Drop for Lifetime {
    fn drop(&mut self) {
        *ACTIVE.lock().unwrap() -= 1;
        DONE.notify_all();
    }
}

pub fn finish_x11() {
    drop(DONE.wait_timeout_while(ACTIVE.lock().unwrap(), Duration::from_secs(3), |n| *n != 0));
}

pub(super) struct Server {
    child: Child,
    job: OwnedHandle,
    dir: TempDir,
    _lifetime: Lifetime,
}

fn auth(cookie: &Cookie) -> Zeroizing<Vec<u8>> {
    let mut record = Zeroizing::new(Vec::with_capacity(48));
    record.extend(u16::MAX.to_be_bytes());
    for bytes in [&[][..], b"0", PROTOCOL, cookie.as_ref()] {
        record.extend((bytes.len() as u16).to_be_bytes());
        record.extend(bytes);
    }
    record
}

fn unpack(file: &Path, root: &Path) -> Result<()> {
    let mut bytes = Vec::new();
    fs::File::open(file)?
        .take(32 * 1024 * 1024)
        .read_to_end(&mut bytes)?;
    ensure!(
        hex::encode(Sha256::digest(&bytes)) == HASH,
        "X11.tar SHA-256"
    );
    tar::Archive::new(Cursor::new(bytes)).unpack(root)?;
    for folder in ["etc", "home", "tmp", "var/log", "var/lib/xkb", "var/run"] {
        fs::create_dir_all(root.join(folder))?;
    }
    Ok(())
}

fn command(root: &Path, exe: &str) -> Result<Command> {
    let sys = env::var_os("SystemRoot").context("SystemRoot")?;
    let bin = root.join("bin");
    let mut command = Command::new(bin.join(exe));
    command
        .current_dir(root)
        .env_clear()
        .env(
            "PATH",
            env::join_paths([bin, Path::new(&sys).join("System32")])?,
        )
        .env("SystemRoot", sys)
        .env("TEMP", "/tmp")
        .env("TMP", "/tmp")
        .env("HOME", "/home")
        .env("LANG", "C.UTF-8")
        .env("XAUTHORITY", "/tmp/auth")
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(command)
}

fn job() -> Result<OwnedHandle> {
    unsafe {
        let handle = OwnedHandle::from_raw_handle(CreateJobObjectW(None, None)?.0);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            HANDLE(handle.as_raw_handle()),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        )?;
        Ok(handle)
    }
}

impl Server {
    fn launch(cookie: &Cookie, lifetime: Lifetime) -> Result<Self> {
        let base = env::var_os("LOCALAPPDATA").context("LOCALAPPDATA")?;
        let dir = tempfile::Builder::new()
            .prefix("VeyShell-X11-")
            .tempdir_in(base)?;
        let file = env::current_exe()?.with_file_name("X11.tar");
        unpack(&file, dir.path())?;
        fs::write(dir.path().join("tmp/auth"), auth(cookie).as_slice())?;
        let job = job()?;
        let child = command(dir.path(), "XWin.exe")?
            .args([
                ":0",
                "-multiwindow",
                "-nolisten",
                "tcp",
                "-noreset",
                "-noclipboard",
                "-notrayicon",
                "-nowgl",
                "-extension",
                "GLX",
                "-auth",
                "/tmp/auth",
                "-logfile",
                "/tmp/xwin.log",
            ])
            .spawn()?;
        let server = Self {
            child,
            job,
            dir,
            _lifetime: lifetime,
        };
        unsafe {
            AssignProcessToJobObject(
                HANDLE(server.job.as_raw_handle()),
                HANDLE(server.child.as_raw_handle()),
            )?;
        }
        Ok(server)
    }

    pub(super) async fn start(cookie: &Cookie) -> Result<Self> {
        let key = cookie.clone();
        let lifetime = Lifetime::new();
        let mut server =
            tokio::task::spawn_blocking(move || Self::launch(&key, lifetime)).await??;
        tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                ensure!(server.child.try_wait()?.is_none(), "XWin exited");
                if server.dir.path().join("tmp/.X11-unix/X0").exists() {
                    let mut probe = server.connect()?;
                    let mut packet = Zeroizing::new([0u8; 48]);
                    packet[..12].copy_from_slice(b"B\0\0\x0b\0\0\0\x12\0\x10\0\0");
                    packet[12..30].copy_from_slice(PROTOCOL);
                    packet[32..].copy_from_slice(cookie.as_ref());
                    probe
                        .stdin
                        .as_mut()
                        .unwrap()
                        .write_all(packet.as_ref())
                        .await?;
                    let mut response = [0; 8];
                    if probe
                        .stdout
                        .as_mut()
                        .unwrap()
                        .read_exact(&mut response)
                        .await
                        .is_ok()
                    {
                        ensure!(response[0] == 1 && response[3] == 11, "X11 handshake");
                        return Ok::<_, anyhow::Error>(());
                    }
                }
                tokio::time::sleep(Duration::from_millis(70)).await;
            }
        })
        .await??;
        Ok(server)
    }

    fn connect(&self) -> Result<tokio::process::Child> {
        // Fixed Unix socket inside this root. Never pass host input to the relay.
        let child = tokio::process::Command::from(command(self.dir.path(), "nc.exe")?)
            .args(["-U", "/tmp/.X11-unix/X0"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        unsafe {
            AssignProcessToJobObject(
                HANDLE(self.job.as_raw_handle()),
                HANDLE(child.raw_handle().context("X11 relay")?),
            )?;
        }
        Ok(child)
    }

    pub(super) async fn forward<S>(&self, stream: &mut S, setup: &[u8]) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let mut child = self.connect()?;
        let mut input = child.stdin.take().context("X11 stdin")?;
        let output = child.stdout.take().context("X11 stdout")?;
        input.write_all(setup).await?;
        let mut socket = tokio::io::join(output, input);
        tokio::select! {
            result = tokio::io::copy_bidirectional(stream, &mut socket) => { result?; },
            result = child.wait() => { result?; },
        }
        Ok(())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        unsafe {
            let _ = TerminateJobObject(HANDLE(self.job.as_raw_handle()), 0);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn auth_is_display_specific() {
        let cookie = super::super::random_cookie().unwrap();
        let record = auth(&cookie);
        assert!(super::super::cookie(&record, 0).is_some_and(|c| c == cookie));
        assert!(super::super::cookie(&record, 1).is_none());
    }
    #[test]
    fn bad_archive_cannot_install() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("wrong.tar");
        fs::write(&bad, vec![0; 1024]).unwrap();
        assert!(unpack(&bad, dir.path()).is_err());
        assert!(!dir.path().join("bin").exists());
    }
}
