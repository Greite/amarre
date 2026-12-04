//! JSON-lines protocol between the app and a mount worker (one message per line).

use crate::error::ErrorKind;
use crate::profile::{Profile, Secret};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    Start {
        profile: Profile,
        secret: Option<Secret>,
    },
    PromptReply {
        id: u32,
        answer: PromptAnswer,
    },
    Unmount {
        force: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptAnswer {
    Accept,
    Reject,
    Secret { value: Secret },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    State {
        state: MountState,
    },
    Prompt {
        id: u32,
        kind: PromptKind,
    },
    Log {
        level: LogLevel,
        msg: String,
    },
    /// Non-terminal: the volume stays mounted (macOS only).
    UnmountFailed {
        error: ErrorKind,
        detail: String,
    },
    /// A remote write was lost; `path` is relative to the remote root, lossy UTF-8.
    WriteFailed {
        path: String,
        error: ErrorKind,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MountState {
    Connecting,
    Mounted { path: String, read_only: bool },
    Reconnecting { attempt: u32 },
    Tested,
    Unmounted,
    Failed { error: ErrorKind, detail: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptKind {
    HostKey {
        host: String,
        fingerprint: String,
        previous: Option<String>,
    },
    Passphrase {
        key_path: PathBuf,
    },
    Password,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

/// One JSON line, without the trailing `\n`.
pub fn encode<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).expect("protocol types always serialize")
}

pub fn decode_command(line: &str) -> Result<Command, serde_json::Error> {
    serde_json::from_str(line)
}

pub fn decode_event(line: &str) -> Result<Event, serde_json::Error> {
    serde_json::from_str(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::{Auth, MountTarget, Profile};
    use uuid::Uuid;

    fn sample_profile() -> Profile {
        Profile {
            id: Uuid::new_v4(),
            name: "srv".into(),
            host: "example.org".into(),
            port: 22,
            user: "me".into(),
            remote_path: "/data".into(),
            mount_point: MountTarget::Drive('Z'),
            auth: Auth::Key {
                path: "/k/id_ed25519".into(),
            },
            auto_mount: true,
            hide_macos_metadata: false,
        }
    }

    #[test]
    fn secret_debug_is_redacted() {
        let c = Command::Start {
            profile: sample_profile(),
            secret: Some(Secret::new("hunter2".into())),
        };
        assert!(!format!("{c:?}").contains("hunter2"));
    }

    #[test]
    fn prompt_reply_secret_redacted_and_transparent() {
        let c = Command::PromptReply {
            id: 1,
            answer: PromptAnswer::Secret {
                value: Secret::new("hunter2".into()),
            },
        };
        assert!(!format!("{c:?}").contains("hunter2"));
        assert_eq!(
            encode(&c),
            r#"{"type":"prompt_reply","id":1,"answer":{"secret":{"value":"hunter2"}}}"#
        );
        assert_eq!(decode_command(&encode(&c)).unwrap(), c);
    }

    #[test]
    fn command_wire_format() {
        assert_eq!(
            decode_command(r#"{"type":"unmount","force":false}"#).unwrap(),
            Command::Unmount { force: false }
        );
    }

    #[test]
    fn event_wire_format() {
        let line = encode(&Event::State {
            state: MountState::Reconnecting { attempt: 2 },
        });
        assert_eq!(
            line,
            r#"{"type":"state","state":{"reconnecting":{"attempt":2}}}"#
        );
        assert!(!line.contains('\n'));
        assert_eq!(
            decode_event(&line).unwrap(),
            Event::State {
                state: MountState::Reconnecting { attempt: 2 }
            }
        );
    }

    #[test]
    fn new_events_round_trip() {
        for (event, line) in [
            (
                Event::UnmountFailed {
                    error: ErrorKind::MountPointBusy,
                    detail: "busy".into(),
                },
                r#"{"type":"unmount_failed","error":"mount_point_busy","detail":"busy"}"#,
            ),
            (
                Event::WriteFailed {
                    path: "dir/fill".into(),
                    error: ErrorKind::Io,
                },
                r#"{"type":"write_failed","path":"dir/fill","error":"io"}"#,
            ),
        ] {
            assert_eq!(encode(&event), line);
            assert_eq!(decode_event(line).unwrap(), event);
        }
    }

    #[test]
    fn start_round_trips() {
        let start = Command::Start {
            profile: sample_profile(),
            secret: Some(Secret::new("pw".into())),
        };
        assert_eq!(decode_command(&encode(&start)).unwrap(), start);
    }
}
