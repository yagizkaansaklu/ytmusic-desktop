//! Strict whitelisted IPC command parser for JS -> Rust window chrome,
//! splash screen lifecycle, and media playback presence messages.

use serde::Deserialize;
use tao::window::ResizeDirection;

use crate::discord_rpc::TrackPresence;

/// Allowed window & media actions sent by the injected script.
#[derive(Debug, Clone, PartialEq)]
pub enum IpcCommand {
    Minimize,
    Close,
    ToggleMaximize,
    StartDrag,
    StartResize(ResizeDirection),
    MediaState(Option<TrackPresence>),
}

/// Allowed lifecycle messages sent exclusively by the local splash screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplashIpcCommand {
    AnimReady,
    Complete,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum JsonIpcMessage {
    Minimize,
    Close,
    ToggleMaximize,
    StartDrag,
    StartResize {
        dir: String,
    },
    MediaState {
        playing: bool,
        #[serde(default)]
        title: String,
        #[serde(default)]
        artist: String,
        #[serde(default)]
        album: Option<String>,
        #[serde(default)]
        artwork_url: Option<String>,
        #[serde(default)]
        track_url: Option<String>,
        #[serde(default)]
        position_secs: f64,
        #[serde(default)]
        duration_secs: f64,
    },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum JsonSplashIpcMessage {
    SplashAnimReady,
    SplashComplete,
}

/// Parses an IPC payload from the local splash screen WebView.
pub fn parse_splash_ipc_command(raw: &str) -> Option<SplashIpcCommand> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.starts_with('{') {
        let parsed: JsonSplashIpcMessage = serde_json::from_str(trimmed).ok()?;
        return match parsed {
            JsonSplashIpcMessage::SplashAnimReady => Some(SplashIpcCommand::AnimReady),
            JsonSplashIpcMessage::SplashComplete => Some(SplashIpcCommand::Complete),
        };
    }

    match trimmed {
        "splash_anim_ready" => Some(SplashIpcCommand::AnimReady),
        "splash_complete" => Some(SplashIpcCommand::Complete),
        _ => None,
    }
}

/// Parses an IPC payload and enforces the sender origin policy:
/// - `MediaState` is accepted only from `https://music.youtube.com`.
/// - Window-chrome actions are accepted only from allowed in-app HTTPS origins.
pub fn parse_ipc_command_for_origin(origin_url: &str, raw: &str) -> Option<IpcCommand> {
    let cmd = parse_ipc_command(raw)?;
    let allowed = match &cmd {
        IpcCommand::MediaState(_) => crate::nav::is_ytmusic_origin(origin_url),
        IpcCommand::Minimize
        | IpcCommand::Close
        | IpcCommand::ToggleMaximize
        | IpcCommand::StartDrag
        | IpcCommand::StartResize(_) => crate::nav::is_allowed_ipc_origin(origin_url),
    };
    allowed.then_some(cmd)
}

/// Parses an IPC payload from `window.ipc.postMessage(...)`.
///
/// Accepts either JSON (`{"type":"start_resize","dir":"NorthWest"}`) or the
/// compact colon form (`"start_resize:NorthWest"`). Any unrecognized command is
/// strictly rejected.
pub fn parse_ipc_command(raw: &str) -> Option<IpcCommand> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.starts_with('{') {
        let parsed: JsonIpcMessage = serde_json::from_str(trimmed).ok()?;
        return match parsed {
            JsonIpcMessage::Minimize => Some(IpcCommand::Minimize),
            JsonIpcMessage::Close => Some(IpcCommand::Close),
            JsonIpcMessage::ToggleMaximize => Some(IpcCommand::ToggleMaximize),
            JsonIpcMessage::StartDrag => Some(IpcCommand::StartDrag),
            JsonIpcMessage::StartResize { dir } => {
                parse_resize_direction(&dir).map(IpcCommand::StartResize)
            }
            JsonIpcMessage::MediaState {
                playing,
                title,
                artist,
                album,
                artwork_url,
                track_url,
                position_secs,
                duration_secs,
            } => {
                if !playing || title.trim().is_empty() {
                    Some(IpcCommand::MediaState(None))
                } else {
                    Some(IpcCommand::MediaState(Some(TrackPresence {
                        title: title.trim().to_string(),
                        artist: artist.trim().to_string(),
                        album: album.and_then(|s| non_empty(s.trim())),
                        artwork_url: artwork_url.and_then(|s| non_empty(s.trim())),
                        track_url: track_url.and_then(|s| non_empty(s.trim())),
                        position_secs: if position_secs.is_finite() && position_secs >= 0.0 {
                            position_secs
                        } else {
                            0.0
                        },
                        duration_secs: if duration_secs.is_finite() && duration_secs >= 0.0 {
                            duration_secs
                        } else {
                            0.0
                        },
                    })))
                }
            }
        };
    }

    match trimmed {
        "minimize" => Some(IpcCommand::Minimize),
        "close" => Some(IpcCommand::Close),
        "toggle_maximize" => Some(IpcCommand::ToggleMaximize),
        "start_drag" => Some(IpcCommand::StartDrag),
        _ => {
            let dir = trimmed.strip_prefix("start_resize:")?;
            parse_resize_direction(dir).map(IpcCommand::StartResize)
        }
    }
}

fn non_empty(s: &str) -> Option<String> {
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}

pub fn parse_resize_direction(dir: &str) -> Option<ResizeDirection> {
    match dir.trim() {
        "North" | "north" | "n" => Some(ResizeDirection::North),
        "South" | "south" | "s" => Some(ResizeDirection::South),
        "East" | "east" | "e" => Some(ResizeDirection::East),
        "West" | "west" | "w" => Some(ResizeDirection::West),
        "NorthEast" | "northeast" | "ne" => Some(ResizeDirection::NorthEast),
        "NorthWest" | "northwest" | "nw" => Some(ResizeDirection::NorthWest),
        "SouthEast" | "southeast" | "se" => Some(ResizeDirection::SouthEast),
        "SouthWest" | "southwest" | "sw" => Some(ResizeDirection::SouthWest),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_json_commands() {
        assert_eq!(
            parse_ipc_command(r#"{"type":"minimize"}"#),
            Some(IpcCommand::Minimize)
        );
        assert_eq!(
            parse_ipc_command(r#"{"type":"close"}"#),
            Some(IpcCommand::Close)
        );
        assert_eq!(
            parse_ipc_command(r#"{"type":"toggle_maximize"}"#),
            Some(IpcCommand::ToggleMaximize)
        );
        assert_eq!(
            parse_ipc_command(r#"{"type":"start_drag"}"#),
            Some(IpcCommand::StartDrag)
        );
        assert_eq!(
            parse_ipc_command(r#"{"type":"start_resize","dir":"NorthWest"}"#),
            Some(IpcCommand::StartResize(ResizeDirection::NorthWest))
        );
        assert_eq!(
            parse_ipc_command(r#"{"type":"start_resize","dir":"SouthEast"}"#),
            Some(IpcCommand::StartResize(ResizeDirection::SouthEast))
        );
    }

    #[test]
    fn parses_media_state_playing_and_paused() {
        let playing = parse_ipc_command(
            r#"{"type":"media_state","playing":true,"title":"Starboy","artist":"The Weeknd","album":"Starboy","artwork_url":"https://lh3.googleusercontent.com/x","track_url":"https://music.youtube.com/watch?v=34Na4j8AVgA","position_secs":12.5,"duration_secs":230.0}"#,
        );
        assert_eq!(
            playing,
            Some(IpcCommand::MediaState(Some(TrackPresence {
                title: "Starboy".to_string(),
                artist: "The Weeknd".to_string(),
                album: Some("Starboy".to_string()),
                artwork_url: Some("https://lh3.googleusercontent.com/x".to_string()),
                track_url: Some("https://music.youtube.com/watch?v=34Na4j8AVgA".to_string()),
                position_secs: 12.5,
                duration_secs: 230.0,
            })))
        );

        let paused = parse_ipc_command(
            r#"{"type":"media_state","playing":false,"title":"Starboy","artist":"The Weeknd"}"#,
        );
        assert_eq!(paused, Some(IpcCommand::MediaState(None)));
    }

    #[test]
    fn parses_compact_string_commands() {
        assert_eq!(parse_ipc_command("minimize"), Some(IpcCommand::Minimize));
        assert_eq!(parse_ipc_command("close"), Some(IpcCommand::Close));
        assert_eq!(
            parse_ipc_command("toggle_maximize"),
            Some(IpcCommand::ToggleMaximize)
        );
        assert_eq!(parse_ipc_command("start_drag"), Some(IpcCommand::StartDrag));
        assert_eq!(
            parse_ipc_command("start_resize:North"),
            Some(IpcCommand::StartResize(ResizeDirection::North))
        );
        assert_eq!(
            parse_ipc_command("start_resize:SouthWest"),
            Some(IpcCommand::StartResize(ResizeDirection::SouthWest))
        );
    }

    #[test]
    fn rejects_unknown_and_malformed_commands() {
        assert_eq!(parse_ipc_command(""), None);
        assert_eq!(parse_ipc_command("   "), None);
        assert_eq!(parse_ipc_command("eval:alert(1)"), None);
        assert_eq!(parse_ipc_command(r#"{"type":"exec","cmd":"calc"}"#), None);
        assert_eq!(
            parse_ipc_command(r#"{"type":"start_resize","dir":"Center"}"#),
            None
        );
        assert_eq!(parse_ipc_command("start_resize:"), None);
        assert_eq!(parse_ipc_command("{bad json"), None);
    }

    #[test]
    fn enforces_ipc_origin_policy() {
        let media = r#"{"type":"media_state","playing":true,"title":"Track","artist":"Artist"}"#;
        assert!(parse_ipc_command_for_origin("https://music.youtube.com/", media).is_some());
        assert!(parse_ipc_command_for_origin("https://accounts.google.com/", media).is_none());
        assert!(parse_ipc_command_for_origin("http://music.youtube.com/", media).is_none());

        assert_eq!(
            parse_ipc_command_for_origin("https://accounts.google.com/v3/signin", "close"),
            Some(IpcCommand::Close)
        );
        assert_eq!(
            parse_ipc_command_for_origin("https://evil.example/", "close"),
            None
        );
        assert_eq!(
            parse_ipc_command_for_origin("about:blank", "minimize"),
            None
        );
    }

    #[test]
    fn parses_splash_ipc_commands() {
        assert_eq!(
            parse_splash_ipc_command(r#"{"type":"splash_anim_ready"}"#),
            Some(SplashIpcCommand::AnimReady)
        );
        assert_eq!(
            parse_splash_ipc_command(r#"{"type":"splash_complete"}"#),
            Some(SplashIpcCommand::Complete)
        );
        assert_eq!(
            parse_splash_ipc_command("splash_anim_ready"),
            Some(SplashIpcCommand::AnimReady)
        );
        assert_eq!(
            parse_splash_ipc_command("splash_complete"),
            Some(SplashIpcCommand::Complete)
        );
        assert_eq!(parse_splash_ipc_command(r#"{"type":"close"}"#), None);
        assert_eq!(parse_splash_ipc_command(""), None);
    }
}
