//! Pure-Rust Discord Rich Presence (IPC) client over Windows Named Pipes and
//! Unix Domain Sockets.
//!
//! Displays a Spotify-style "Listening to YouTube Music" presence (`type = 2`)
//! strictly while audio is actively playing, and clears the presence
//! immediately whenever playback is paused, stopped, or the app exits.

use std::io::{Error, ErrorKind, Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use url::Url;

pub const DISCORD_APP_ID: &str = "1078744614086905907";

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

const RECONNECT_INTERVAL: Duration = Duration::from_secs(8);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(1500);
#[cfg(unix)]
const PIPE_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_FRAME_BYTES: usize = 1024 * 1024;
const MAX_PING_REPLIES: usize = 8;
const MAX_TEXT_CHARS: usize = 128;
const MAX_BUTTON_LABEL_CHARS: usize = 32;
const MAX_URL_BYTES: usize = 256;

const ALLOWED_ARTWORK_DOMAINS: &[&str] = &["googleusercontent.com", "ytimg.com", "ggpht.com"];

/// Snapshot of the currently playing track reported by the YouTube Music page.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackPresence {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub artwork_url: Option<String>,
    pub track_url: Option<String>,
    pub position_secs: f64,
    pub duration_secs: f64,
}

#[derive(Debug)]
enum RpcCommand {
    Update(Option<TrackPresence>),
    SetEnabled(bool),
    Shutdown,
}

/// Non-blocking handle to the background Discord RPC worker thread.
pub struct DiscordRpcHandle {
    tx: Sender<RpcCommand>,
    done: Arc<(Mutex<bool>, Condvar)>,
    worker: Option<JoinHandle<()>>,
}

impl DiscordRpcHandle {
    pub fn start(enabled: bool, listen_button_label: &'static str) -> Self {
        let (tx, rx) = mpsc::channel::<RpcCommand>();
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        let worker_done = Arc::clone(&done);
        let worker = thread::Builder::new()
            .name("ytm-discord-rpc".to_string())
            .spawn(move || {
                run_worker(rx, enabled, listen_button_label);
                let (lock, cvar) = &*worker_done;
                let mut finished = lock.lock().unwrap_or_else(|e| e.into_inner());
                *finished = true;
                cvar.notify_all();
            })
            .ok();
        Self { tx, done, worker }
    }

    /// Updates Discord Rich Presence. Pass `Some(track)` while actively playing
    /// or `None` when paused/stopped to clear presence immediately.
    pub fn update(&self, presence: Option<TrackPresence>) {
        let _ = self.tx.send(RpcCommand::Update(presence));
    }

    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.tx.send(RpcCommand::SetEnabled(enabled));
    }

    pub fn shutdown(&mut self) {
        let _ = self.tx.send(RpcCommand::Shutdown);
        if let Some(handle) = self.worker.take() {
            let (lock, cvar) = &*self.done;
            let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let (finished, _) = cvar
                .wait_timeout_while(guard, SHUTDOWN_TIMEOUT, |done| !*done)
                .unwrap_or_else(|e| e.into_inner());
            if *finished {
                let _ = handle.join();
            }
        }
    }
}

impl Drop for DiscordRpcHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn adjust_position_secs(position_secs: f64, duration_secs: f64, elapsed_secs: f64) -> f64 {
    let base = if position_secs.is_finite() {
        position_secs
    } else {
        0.0
    };
    let advanced = (base + elapsed_secs).max(0.0);
    if duration_secs.is_finite() && duration_secs > 0.0 {
        advanced.min(duration_secs)
    } else {
        advanced
    }
}

fn apply_command(
    cmd: RpcCommand,
    enabled: &mut bool,
    client: &mut Option<DiscordIpcClient>,
    active_track: &mut Option<(TrackPresence, Instant)>,
    dirty: &mut bool,
    nonce_counter: &mut u64,
) -> bool {
    match cmd {
        RpcCommand::Update(next) => {
            *active_track = next.map(|track| (track, Instant::now()));
            *dirty = true;
            false
        }
        RpcCommand::SetEnabled(next_enabled) => {
            if *enabled != next_enabled {
                *enabled = next_enabled;
                if !*enabled {
                    if let Some(c) = client.as_mut() {
                        let _ = c.clear_activity(nonce_counter);
                    }
                    *client = None;
                    *dirty = false;
                } else if active_track.is_some() {
                    *dirty = true;
                }
            }
            false
        }
        RpcCommand::Shutdown => {
            if let Some(mut c) = client.take() {
                let _ = c.clear_activity(nonce_counter);
                c.close();
            }
            true
        }
    }
}

fn run_worker(rx: Receiver<RpcCommand>, mut enabled: bool, listen_button_label: &'static str) {
    let mut client: Option<DiscordIpcClient> = None;
    let mut active_track: Option<(TrackPresence, Instant)> = None;
    let mut dirty = false;
    let mut nonce_counter: u64 = 1;

    loop {
        let wait_timeout = if enabled && active_track.is_some() && client.is_none() {
            RECONNECT_INTERVAL
        } else {
            Duration::from_secs(60)
        };

        let should_exit = match rx.recv_timeout(wait_timeout) {
            Ok(cmd) => {
                let mut exit = apply_command(
                    cmd,
                    &mut enabled,
                    &mut client,
                    &mut active_track,
                    &mut dirty,
                    &mut nonce_counter,
                );
                if !exit {
                    // Coalesce bursty track updates so only the latest state is sent.
                    while let Ok(queued) = rx.try_recv() {
                        if apply_command(
                            queued,
                            &mut enabled,
                            &mut client,
                            &mut active_track,
                            &mut dirty,
                            &mut nonce_counter,
                        ) {
                            exit = true;
                            break;
                        }
                    }
                }
                exit
            }
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(mut c) = client.take() {
                    let _ = c.clear_activity(&mut nonce_counter);
                    c.close();
                }
                true
            }
            Err(RecvTimeoutError::Timeout) => {
                if enabled && active_track.is_some() && client.is_none() {
                    dirty = true;
                }
                false
            }
        };

        if should_exit {
            break;
        }

        if !dirty {
            continue;
        }
        dirty = false;

        if !enabled {
            continue;
        }

        match &active_track {
            Some((track, recorded_at)) => {
                if client.is_none() {
                    client = DiscordIpcClient::connect(DISCORD_APP_ID).ok();
                }
                if let Some(c) = client.as_mut() {
                    let elapsed = recorded_at.elapsed().as_secs_f64();
                    let adjusted = TrackPresence {
                        position_secs: adjust_position_secs(
                            track.position_secs,
                            track.duration_secs,
                            elapsed,
                        ),
                        ..track.clone()
                    };
                    if c.set_listening_activity(&adjusted, listen_button_label, &mut nonce_counter)
                        .is_err()
                    {
                        client = None;
                    }
                }
            }
            None => {
                if let Some(c) = client.as_mut()
                    && c.clear_activity(&mut nonce_counter).is_err()
                {
                    client = None;
                }
            }
        }
    }
}

#[derive(Debug, Serialize)]
struct ActivityPayload {
    #[serde(rename = "type")]
    activity_type: u8,
    details: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timestamps: Option<ActivityTimestamps>,
    #[serde(skip_serializing_if = "Option::is_none")]
    assets: Option<ActivityAssets>,
    #[serde(skip_serializing_if = "Option::is_none")]
    buttons: Option<Vec<ActivityButton>>,
}

#[derive(Debug, Serialize)]
struct ActivityTimestamps {
    start: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    end: Option<u64>,
}

#[derive(Debug, Serialize)]
struct ActivityAssets {
    #[serde(skip_serializing_if = "Option::is_none")]
    large_image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    large_text: Option<String>,
}

#[derive(Debug, Serialize)]
struct ActivityButton {
    label: String,
    url: String,
}

fn build_set_activity_json(
    pid: u32,
    track: Option<&TrackPresence>,
    listen_button_label: &str,
    now_epoch_secs: u64,
    nonce: &str,
) -> String {
    let activity =
        track.and_then(|t| build_activity_payload(t, listen_button_label, now_epoch_secs));
    serde_json::json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": pid,
            "activity": activity,
        },
        "nonce": nonce,
    })
    .to_string()
}

fn build_activity_payload(
    track: &TrackPresence,
    listen_button_label: &str,
    now_epoch_secs: u64,
) -> Option<ActivityPayload> {
    let details = sanitize_rpc_text(&track.title, MAX_TEXT_CHARS)?;
    let state = sanitize_rpc_text(&track.artist, MAX_TEXT_CHARS);

    let timestamps = compute_timestamps(now_epoch_secs, track.position_secs, track.duration_secs);

    let large_image = track.artwork_url.as_deref().and_then(sanitize_artwork_url);
    let large_text = track
        .album
        .as_deref()
        .and_then(|a| sanitize_rpc_text(a, MAX_TEXT_CHARS))
        .or_else(|| Some("YouTube Music".to_string()));

    let assets = if large_image.is_some() || large_text.is_some() {
        Some(ActivityAssets {
            large_image,
            large_text,
        })
    } else {
        None
    };

    let buttons = track
        .track_url
        .as_deref()
        .and_then(sanitize_track_url)
        .map(|url| {
            vec![ActivityButton {
                label: truncate_chars(listen_button_label, MAX_BUTTON_LABEL_CHARS),
                url,
            }]
        });

    // Activity type 2 = Listening ("Listening to YouTube Music" + live progress bar).
    Some(ActivityPayload {
        activity_type: 2,
        details,
        state,
        timestamps,
        assets,
        buttons,
    })
}

fn compute_timestamps(
    now_epoch_secs: u64,
    position_secs: f64,
    duration_secs: f64,
) -> Option<ActivityTimestamps> {
    if !position_secs.is_finite() || position_secs < 0.0 {
        return None;
    }
    let pos = position_secs.floor() as u64;
    let start = now_epoch_secs.saturating_sub(pos);

    let end = if duration_secs.is_finite() && duration_secs > 1.0 {
        let dur = duration_secs.ceil() as u64;
        Some(start.saturating_add(dur))
    } else {
        None
    };

    Some(ActivityTimestamps { start, end })
}

/// Discord Rich Presence rejects strings shorter than 2 chars or longer than 128 chars.
fn sanitize_rpc_text(raw: &str, max_chars: usize) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let truncated = truncate_chars(trimmed, max_chars);
    if truncated.chars().count() < 2 {
        Some(format!("{truncated} "))
    } else {
        Some(truncated)
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = s.chars().take(keep).collect();
    out.push('…');
    out
}

fn sanitize_track_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() > MAX_URL_BYTES {
        return None;
    }
    let parsed = Url::parse(trimmed).ok()?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    if parsed.host_str() != Some("music.youtube.com") || parsed.path() != "/watch" {
        return None;
    }
    let video_id = parsed
        .query_pairs()
        .find_map(|(k, v)| (k == "v").then(|| v.into_owned()))?;
    if video_id.is_empty()
        || video_id.len() > 32
        || !video_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    Some(format!("https://music.youtube.com/watch?v={video_id}"))
}

fn sanitize_artwork_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() > MAX_URL_BYTES {
        return None;
    }
    let parsed = Url::parse(trimmed).ok()?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    let allowed = ALLOWED_ARTWORK_DOMAINS
        .iter()
        .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")));
    allowed.then(|| trimmed.to_string())
}

fn encode_frame(opcode: u32, payload: &str) -> Vec<u8> {
    let bytes = payload.as_bytes();
    let mut buf = Vec::with_capacity(8 + bytes.len());
    buf.extend_from_slice(&opcode.to_le_bytes());
    buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    buf.extend_from_slice(bytes);
    buf
}

fn send_frame_to<W: Write>(writer: &mut W, opcode: u32, payload: &str) -> std::io::Result<()> {
    let frame = encode_frame(opcode, payload);
    writer.write_all(&frame)?;
    writer.flush()
}

fn read_frame_from<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
) -> std::io::Result<(u32, String)> {
    for _ in 0..MAX_PING_REPLIES {
        let mut header = [0u8; 8];
        reader.read_exact(&mut header)?;
        let opcode = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        if len > MAX_FRAME_BYTES {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "discord ipc frame exceeds 1 MiB",
            ));
        }
        let mut body = vec![0u8; len];
        reader.read_exact(&mut body)?;
        let text = String::from_utf8_lossy(&body).into_owned();

        match opcode {
            OP_PING => {
                send_frame_to(writer, OP_PONG, &text)?;
            }
            OP_CLOSE => {
                return Err(Error::new(
                    ErrorKind::ConnectionReset,
                    "discord ipc closed connection",
                ));
            }
            _ => return Ok((opcode, text)),
        }
    }

    Err(Error::new(
        ErrorKind::InvalidData,
        "too many consecutive discord ipc pings",
    ))
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(windows)]
type IpcStream = std::fs::File;
#[cfg(unix)]
type IpcStream = std::os::unix::net::UnixStream;

struct DiscordIpcClient {
    pipe: IpcStream,
}

impl DiscordIpcClient {
    fn connect(client_id: &str) -> std::io::Result<Self> {
        let mut last_err = Error::new(ErrorKind::NotFound, "no discord-ipc pipe available");

        for stream_res in open_candidate_pipes() {
            match stream_res {
                Ok(pipe) => {
                    let mut client = Self { pipe };
                    let handshake = serde_json::json!({
                        "v": 1,
                        "client_id": client_id,
                    })
                    .to_string();
                    if client.send_frame(OP_HANDSHAKE, &handshake).is_ok()
                        && client.read_frame().is_ok()
                    {
                        return Ok(client);
                    }
                }
                Err(err) => {
                    last_err = err;
                }
            }
        }

        Err(last_err)
    }

    fn set_listening_activity(
        &mut self,
        track: &TrackPresence,
        listen_button_label: &str,
        nonce_counter: &mut u64,
    ) -> std::io::Result<()> {
        let nonce = format!("ytm-{}", *nonce_counter);
        *nonce_counter = nonce_counter.wrapping_add(1);
        let payload = build_set_activity_json(
            std::process::id(),
            Some(track),
            listen_button_label,
            now_unix_secs(),
            &nonce,
        );
        self.send_frame(OP_FRAME, &payload)?;
        let _ = self.read_frame()?;
        Ok(())
    }

    fn clear_activity(&mut self, nonce_counter: &mut u64) -> std::io::Result<()> {
        let nonce = format!("ytm-clear-{}", *nonce_counter);
        *nonce_counter = nonce_counter.wrapping_add(1);
        let payload =
            build_set_activity_json(std::process::id(), None, "", now_unix_secs(), &nonce);
        self.send_frame(OP_FRAME, &payload)?;
        let _ = self.read_frame()?;
        Ok(())
    }

    fn close(mut self) {
        let _ = self.send_frame(OP_CLOSE, "{}");
    }

    fn send_frame(&mut self, opcode: u32, payload: &str) -> std::io::Result<()> {
        send_frame_to(&mut self.pipe, opcode, payload)
    }

    fn read_frame(&mut self) -> std::io::Result<(u32, String)> {
        let mut writer = self.pipe.try_clone()?;
        read_frame_from(&mut self.pipe, &mut writer)
    }
}

#[cfg(windows)]
fn open_candidate_pipes() -> Vec<std::io::Result<IpcStream>> {
    (0..10)
        .map(|idx| {
            let path = format!(r"\\.\pipe\discord-ipc-{idx}");
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)
        })
        .collect()
}

#[cfg(unix)]
fn open_candidate_pipes() -> Vec<std::io::Result<IpcStream>> {
    use std::path::PathBuf;

    let mut dirs = Vec::new();
    for key in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
        if let Some(val) = std::env::var_os(key)
            && !val.is_empty()
        {
            dirs.push(PathBuf::from(val));
        }
    }
    dirs.push(PathBuf::from("/tmp"));

    let subdirs = ["", "app/com.discordapp.Discord", "snap.discord"];
    let mut results = Vec::new();

    for dir in dirs {
        for sub in subdirs {
            let base = if sub.is_empty() {
                dir.clone()
            } else {
                dir.join(sub)
            };
            for idx in 0..10 {
                let path = base.join(format!("discord-ipc-{idx}"));
                if !path.exists() {
                    continue;
                }
                let res = std::os::unix::net::UnixStream::connect(&path).inspect(|stream| {
                    let _ = stream.set_read_timeout(Some(PIPE_TIMEOUT));
                    let _ = stream.set_write_timeout(Some(PIPE_TIMEOUT));
                });
                results.push(res);
            }
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn encodes_ipc_frame_with_little_endian_header() {
        let frame = encode_frame(OP_HANDSHAKE, r#"{"v":1}"#);
        assert_eq!(&frame[0..4], &0u32.to_le_bytes());
        assert_eq!(&frame[4..8], &7u32.to_le_bytes());
        assert_eq!(&frame[8..], br#"{"v":1}"#);
    }

    #[test]
    fn read_frame_replies_to_ping_and_returns_following_frame() {
        let mut incoming = encode_frame(OP_PING, "ping-1");
        incoming.extend_from_slice(&encode_frame(OP_FRAME, r#"{"cmd":"SET_ACTIVITY"}"#));
        let mut reader = Cursor::new(incoming);
        let mut writer = Vec::new();

        let (op, body) = read_frame_from(&mut reader, &mut writer).unwrap();
        assert_eq!(op, OP_FRAME);
        assert_eq!(body, r#"{"cmd":"SET_ACTIVITY"}"#);
        assert_eq!(writer, encode_frame(OP_PONG, "ping-1"));
    }

    #[test]
    fn read_frame_reports_error_on_close_opcode() {
        let mut reader = Cursor::new(encode_frame(OP_CLOSE, "{}"));
        let mut writer = Vec::new();
        let err = read_frame_from(&mut reader, &mut writer).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ConnectionReset);
    }

    #[test]
    fn builds_listening_activity_payload_with_timestamps_and_button() {
        let track = TrackPresence {
            title: "Bohemian Rhapsody".to_string(),
            artist: "Queen".to_string(),
            album: Some("A Night at the Opera".to_string()),
            artwork_url: Some("https://lh3.googleusercontent.com/art=w544-h544".to_string()),
            track_url: Some("https://music.youtube.com/watch?v=fJ9rUzIMcZQ".to_string()),
            position_secs: 45.4,
            duration_secs: 355.0,
        };

        let raw = build_set_activity_json(
            4242,
            Some(&track),
            "YouTube Music'te Dinle",
            1_700_000_100,
            "n1",
        );
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();

        assert_eq!(parsed["cmd"], "SET_ACTIVITY");
        assert_eq!(parsed["args"]["pid"], 4242);
        assert_eq!(parsed["args"]["activity"]["type"], 2);
        assert_eq!(parsed["args"]["activity"]["details"], "Bohemian Rhapsody");
        assert_eq!(parsed["args"]["activity"]["state"], "Queen");
        assert_eq!(
            parsed["args"]["activity"]["timestamps"]["start"],
            1_700_000_055
        );
        assert_eq!(
            parsed["args"]["activity"]["timestamps"]["end"],
            1_700_000_410
        );
        assert_eq!(
            parsed["args"]["activity"]["assets"]["large_image"],
            "https://lh3.googleusercontent.com/art=w544-h544"
        );
        assert_eq!(
            parsed["args"]["activity"]["assets"]["large_text"],
            "A Night at the Opera"
        );
        assert_eq!(
            parsed["args"]["activity"]["buttons"][0]["url"],
            "https://music.youtube.com/watch?v=fJ9rUzIMcZQ"
        );
    }

    #[test]
    fn builds_null_activity_payload_when_paused_or_stopped() {
        let raw = build_set_activity_json(99, None, "", 1_700_000_000, "n-clear");
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();

        assert_eq!(parsed["cmd"], "SET_ACTIVITY");
        assert!(parsed["args"]["activity"].is_null());
    }

    #[test]
    fn preserves_elapsed_position_for_live_streams_without_duration() {
        assert_eq!(adjust_position_secs(120.0, 0.0, 5.0), 125.0);
        assert_eq!(adjust_position_secs(195.0, 200.0, 10.0), 200.0);
        assert_eq!(adjust_position_secs(f64::NAN, 0.0, 3.0), 3.0);
    }

    #[test]
    fn sanitizes_short_and_long_rpc_strings() {
        assert_eq!(sanitize_rpc_text("X", 128).as_deref(), Some("X "));
        assert_eq!(sanitize_rpc_text("   ", 128), None);

        let long = "a".repeat(200);
        let sanitized = sanitize_rpc_text(&long, 128).unwrap();
        assert_eq!(sanitized.chars().count(), 128);
        assert!(sanitized.ends_with('…'));
    }

    #[test]
    fn validates_track_and_artwork_urls_strictly() {
        assert_eq!(
            sanitize_track_url("https://music.youtube.com/watch?v=34Na4j8AVgA&list=RD"),
            Some("https://music.youtube.com/watch?v=34Na4j8AVgA".to_string())
        );
        assert!(sanitize_track_url("https://evil.example/watch?v=34Na4j8AVgA").is_none());
        assert!(sanitize_track_url("http://music.youtube.com/watch?v=34Na4j8AVgA").is_none());
        assert!(sanitize_track_url("https://music.youtube.com/browse").is_none());
        assert!(sanitize_track_url("https://music.youtube.com/watch?v=bad!id").is_none());

        assert!(sanitize_artwork_url("https://lh3.googleusercontent.com/img=w544-h544").is_some());
        assert!(sanitize_artwork_url("https://i.ytimg.com/vi/34Na4j8AVgA/hqdefault.jpg").is_some());
        assert!(sanitize_artwork_url("https://yt3.ggpht.com/abc").is_some());
        assert!(sanitize_artwork_url("http://lh3.googleusercontent.com/img").is_none());
        assert!(sanitize_artwork_url("https://evil-googleusercontent.com/img").is_none());
        assert!(sanitize_artwork_url("https://user:pass@i.ytimg.com/a.jpg").is_none());
    }
}
