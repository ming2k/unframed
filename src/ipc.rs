//! Inter-Process Communication via UNIX domain sockets for ufm.

use std::env;
use std::fs::{self, DirBuilder};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

/// Maximum length of a single IPC command line (16 KiB) to prevent unbounded memory growth.
const MAX_IPC_LINE_BYTES: u64 = 16 * 1024;

/// Per-read timeout for connected IPC clients so stalled connections cannot leak threads.
const IPC_READ_TIMEOUT: Duration = Duration::from_secs(5);

/// Maximum number of concurrent IPC client handler threads.
const MAX_CONCURRENT_IPC_CLIENTS: usize = 16;

/// Shared entrypoint for the `ufm-msg` and `unframed-msg` IPC client binaries.
pub fn run_msg_cli() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 3 {
        eprintln!("Usage: {} <pid> <command ...>", args[0]);
        std::process::exit(1);
    }

    let pid: u32 = match args[1].parse() {
        Ok(p) => p,
        Err(_) => {
            eprintln!("Invalid PID: {}", args[1]);
            std::process::exit(1);
        }
    };

    let command = args[2..].join(" ");

    let mut stream = get_socket_paths(pid)
        .into_iter()
        .find_map(|p| UnixStream::connect(&p).ok())
        .unwrap_or_else(|| {
            eprintln!("Failed to connect to ufm instance with PID {pid}");
            std::process::exit(1);
        });

    if let Err(e) = writeln!(stream, "{command}") {
        eprintln!("Failed to send command: {e}");
        std::process::exit(1);
    }
}

/// Return the effective UID of the current process via `/proc/self` (Linux).
fn current_uid() -> Option<u32> {
    fs::metadata("/proc/self").ok().map(|m| m.uid())
}

/// Ensure a verified, non-symlink, owner-only (`0700`) directory at `dir`.
fn ensure_private_dir(dir: &Path, expected_uid: u32) -> Option<PathBuf> {
    match DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(_) => return None,
    }

    let meta = fs::symlink_metadata(dir).ok()?;
    if !meta.file_type().is_dir() || meta.uid() != expected_uid {
        return None;
    }

    if (meta.permissions().mode() & 0o777) != 0o700 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).ok()?;
        let meta = fs::symlink_metadata(dir).ok()?;
        if !meta.file_type().is_dir()
            || meta.uid() != expected_uid
            || (meta.permissions().mode() & 0o777) != 0o700
        {
            return None;
        }
    }

    Some(dir.to_path_buf())
}

/// Return a verified, owner-only (`0700`) fallback socket directory under `/tmp`.
///
/// Using a per-UID `0700` subdirectory eliminates the bind-to-chmod TOCTOU window
/// and symlink-planting hazards present when binding directly in world-writable `/tmp`.
fn private_tmp_socket_dir() -> Option<PathBuf> {
    let uid = current_uid()?;
    let dir = PathBuf::from(format!("/tmp/ufm-{uid}"));
    ensure_private_dir(&dir, uid)
}

/// Return candidate IPC socket paths for `pid`, ordered by preference:
/// 1. `$XDG_RUNTIME_DIR` (standard `0700` per-user Wayland runtime directory)
/// 2. `/tmp/ufm-$UID` (verified non-symlink `0700` fallback directory)
pub fn get_socket_paths(pid: u32) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(runtime) = env::var("XDG_RUNTIME_DIR") {
        if !runtime.is_empty() {
            let p = PathBuf::from(runtime);
            if p.is_dir() {
                dirs.push(p);
            }
        }
    }
    if let Some(tmp_dir) = private_tmp_socket_dir() {
        dirs.push(tmp_dir);
    }

    let mut paths = Vec::new();
    for d in dirs {
        paths.push(d.join(format!("ufm-{pid}.sock")));
        paths.push(d.join(format!("unframed-{pid}.sock")));
    }
    paths
}

pub struct IpcServer {
    pub bound_paths: Vec<PathBuf>,
}

struct ActiveClientGuard {
    counter: Arc<AtomicUsize>,
}

impl ActiveClientGuard {
    fn try_acquire(counter: &Arc<AtomicUsize>) -> Option<Self> {
        let mut current = counter.load(Ordering::Acquire);
        loop {
            if current >= MAX_CONCURRENT_IPC_CLIENTS {
                return None;
            }
            match counter.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(Self {
                        counter: Arc::clone(counter),
                    });
                }
                Err(actual) => current = actual,
            }
        }
    }
}

impl Drop for ActiveClientGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

fn handle_client(stream: UnixStream, tx_conn: Sender<String>) {
    let _ = stream.set_read_timeout(Some(IPC_READ_TIMEOUT));
    let mut reader = BufReader::new(stream);
    let mut buf = String::new();
    loop {
        buf.clear();
        let mut limited = (&mut reader).take(MAX_IPC_LINE_BYTES + 1);
        match limited.read_line(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if n as u64 > MAX_IPC_LINE_BYTES && !buf.ends_with('\n') {
                    // Discard oversized line to protect memory, then close connection.
                    break;
                }
                let trimmed = buf.trim();
                if !trimmed.is_empty() {
                    if tx_conn.send(trimmed.to_string()).is_err() {
                        break;
                    }
                    let _ = optics_app::window::post_to_main_thread(|| {
                        optics_app::window::request_animation_frame();
                    });
                }
            }
            Err(_) => break,
        }
    }
}

impl IpcServer {
    pub fn start(command_tx: Sender<String>) -> Option<Self> {
        let pid = std::process::id();
        let candidate_paths = get_socket_paths(pid);
        Self::start_with_paths(command_tx, candidate_paths)
    }

    pub fn start_with_paths(
        command_tx: Sender<String>,
        candidate_paths: Vec<PathBuf>,
    ) -> Option<Self> {
        let mut bound_paths = Vec::new();
        let mut listeners = Vec::new();

        for path in candidate_paths {
            // Refuse to follow or unlink symlinks at the target socket path.
            if let Ok(meta) = fs::symlink_metadata(&path) {
                if meta.file_type().is_symlink() || !meta.file_type().is_socket() {
                    continue;
                }
                let _ = fs::remove_file(&path);
            }

            if let Ok(listener) = UnixListener::bind(&path) {
                // Restrict socket to owner-only (0600) so only the owning user can send commands.
                if fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).is_err() {
                    let _ = fs::remove_file(&path);
                    continue;
                }
                bound_paths.push(path);
                listeners.push(listener);
                if bound_paths.len() >= 2 {
                    break;
                }
            }
        }

        if listeners.is_empty() {
            return None;
        }

        let active_clients = Arc::new(AtomicUsize::new(0));
        for listener in listeners {
            let tx = command_tx.clone();
            let clients = Arc::clone(&active_clients);
            thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let Some(guard) = ActiveClientGuard::try_acquire(&clients) else {
                        drop(stream);
                        continue;
                    };
                    let tx_conn = tx.clone();
                    thread::spawn(move || {
                        let _guard = guard;
                        handle_client(stream, tx_conn);
                    });
                }
            });
        }

        Some(Self { bound_paths })
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        for path in &self.bound_paths {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::channel;

    static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn test_ipc_roundtrip() {
        let (tx, rx) = channel();
        let id = TEST_COUNTER.fetch_add(1, Ordering::SeqCst);
        let sock_path =
            std::env::temp_dir().join(format!("test_ipc_{}_{}.sock", std::process::id(), id));

        let server =
            IpcServer::start_with_paths(tx, vec![sock_path.clone()]).expect("start ipc server");
        assert!(!server.bound_paths.is_empty());

        let target_path = server.bound_paths[0].clone();
        let mode = fs::metadata(&target_path)
            .expect("stat ipc socket")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "IPC socket must be owner-only (0600)");

        let mut client = UnixStream::connect(&target_path).expect("connect to ipc");
        writeln!(client, "next 2").expect("send line");
        client.flush().expect("flush line");

        let received = rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("receive command");
        assert_eq!(received, "next 2");

        drop(server);
        assert!(!target_path.exists());
    }

    #[test]
    fn test_ipc_oversized_line_rejected() {
        let (tx, rx) = channel();
        let id = TEST_COUNTER.fetch_add(1, Ordering::SeqCst);
        let sock_path =
            std::env::temp_dir().join(format!("test_ipc_big_{}_{}.sock", std::process::id(), id));

        let server =
            IpcServer::start_with_paths(tx, vec![sock_path.clone()]).expect("start ipc server");
        let target_path = &server.bound_paths[0];

        let mut client = UnixStream::connect(target_path).expect("connect to ipc");
        let oversized = vec![b'a'; (MAX_IPC_LINE_BYTES as usize) + 64];
        let _ = client.write_all(&oversized);
        let _ = client.write_all(b"\n");
        let _ = client.flush();

        assert!(
            rx.recv_timeout(Duration::from_millis(200)).is_err(),
            "oversized IPC line must be rejected"
        );
    }

    #[test]
    fn test_private_tmp_socket_dir_permissions_and_ownership() {
        let uid = current_uid().expect("linux /proc/self uid");
        let dir = private_tmp_socket_dir().expect("create private tmp dir");
        let meta = fs::symlink_metadata(&dir).expect("stat private tmp dir");
        assert!(meta.file_type().is_dir());
        assert!(!meta.file_type().is_symlink());
        assert_eq!(meta.uid(), uid);
        assert_eq!(meta.permissions().mode() & 0o777, 0o700);
    }
}
