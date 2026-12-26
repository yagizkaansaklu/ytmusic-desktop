//! Unix domain socket single-instance guard for macOS and Linux.

#![cfg(unix)]

use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tao::event_loop::EventLoopProxy;

const ACTIVATE_PAYLOAD: &[u8] = b"ACTIVATE\n";
const IO_TIMEOUT: Duration = Duration::from_millis(500);

pub struct SingleInstanceGuard {
    path: PathBuf,
    listener: Option<UnixListener>,
    shutdown: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl SingleInstanceGuard {
    /// Claims single-instance ownership.
    ///
    /// Returns `Some(guard)` for the primary process, or `None` after signaling
    /// the already-running instance to raise its window.
    pub fn acquire_or_activate_existing() -> Option<Self> {
        Self::acquire_at(default_socket_path())
    }

    fn acquire_at(path: PathBuf) -> Option<Self> {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }

        match UnixListener::bind(&path) {
            Ok(listener) => Some(Self::from_listener(path, listener)),
            Err(err) if err.kind() == ErrorKind::AddrInUse => {
                if try_signal_existing(&path) {
                    return None;
                }
                // Stale socket left behind by an unclean exit.
                let _ = fs::remove_file(&path);
                let listener = UnixListener::bind(&path).ok()?;
                Some(Self::from_listener(path, listener))
            }
            Err(_) => None,
        }
    }

    fn from_listener(path: PathBuf, listener: UnixListener) -> Self {
        Self {
            path,
            listener: Some(listener),
            shutdown: Arc::new(AtomicBool::new(false)),
            worker: None,
        }
    }

    pub fn start_activation_listener<T: Send + 'static>(
        &mut self,
        proxy: EventLoopProxy<T>,
        on_activate: fn() -> T,
    ) {
        let Some(listener) = self.listener.take() else {
            return;
        };
        let shutdown = Arc::clone(&self.shutdown);

        self.worker = thread::Builder::new()
            .name("ytm-single-instance".to_string())
            .spawn(move || {
                for incoming in listener.incoming() {
                    if shutdown.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(mut stream) = incoming else {
                        continue;
                    };
                    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
                    let mut buf = [0u8; 32];
                    if let Ok(n) = stream.read(&mut buf)
                        && !shutdown.load(Ordering::SeqCst)
                        && buf[..n].starts_with(b"ACTIVATE")
                    {
                        let _ = proxy.send_event(on_activate());
                    }
                }
            })
            .ok();
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if self.worker.is_some() {
            // Wake up the blocking accept() call so the listener thread exits.
            let _ = UnixStream::connect(&self.path);
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        let _ = fs::remove_file(&self.path);
    }
}

fn try_signal_existing(path: &Path) -> bool {
    let Ok(mut stream) = UnixStream::connect(path) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    stream.write_all(ACTIVATE_PAYLOAD).is_ok()
}

fn default_socket_path() -> PathBuf {
    if let Some(dir) = dirs::runtime_dir() {
        return dir.join("ytmusic-desktop.sock");
    }
    let user: String = std::env::var("USER")
        .unwrap_or_else(|_| "default".to_string())
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    let suffix = if user.is_empty() { "default" } else { &user };
    std::env::temp_dir().join(format!("ytmusic-desktop-{suffix}.sock"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn test_socket_path(label: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "ytmusic-desktop-test-{label}-{}-{id}.sock",
            std::process::id()
        ))
    }

    #[test]
    fn primary_acquires_and_secondary_signals_existing() {
        let path = test_socket_path("acquire");
        let _ = fs::remove_file(&path);

        let guard = SingleInstanceGuard::acquire_at(path.clone());
        assert!(guard.is_some());
        assert!(path.exists());

        let secondary = SingleInstanceGuard::acquire_at(path.clone());
        assert!(secondary.is_none());

        drop(guard);
        assert!(!path.exists());
    }

    #[test]
    fn recovers_from_stale_socket_file() {
        let path = test_socket_path("stale");
        let _ = fs::remove_file(&path);

        // Bind then drop without deleting the socket file to simulate a crash.
        let listener = UnixListener::bind(&path).expect("bind should succeed");
        drop(listener);
        assert!(path.exists());

        let guard = SingleInstanceGuard::acquire_at(path.clone());
        assert!(guard.is_some());
        drop(guard);
        assert!(!path.exists());
    }
}
