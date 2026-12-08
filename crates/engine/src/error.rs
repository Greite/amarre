use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::StatusCode;
use serde::{Deserialize, Serialize};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, thiserror::Error)]
pub enum Error {
    #[error("authentication rejected")]
    AuthRejected,
    #[error("unknown host key {fingerprint}")]
    HostKeyUnknown { fingerprint: String },
    #[error("host key changed: {fingerprint} (previously {previous})")]
    HostKeyChanged {
        fingerprint: String,
        previous: String,
    },
    #[error("host unreachable: {0}")]
    Unreachable(String),
    #[error("remote path missing: {0}")]
    RemotePathMissing(String),
    #[error("not found")]
    NotFound,
    #[error("permission denied")]
    PermissionDenied,
    #[error("already exists")]
    AlreadyExists,
    #[error("directory not empty")]
    NotEmpty,
    #[error("operation not supported")]
    Unsupported,
    #[error("no space left")]
    NoSpace,
    #[error("remote disk full")]
    DiskFull,
    #[error("SSH session lost")]
    SessionLost,
    #[error("mount point busy: {0}")]
    MountPointBusy(String),
    #[error("WinFsp is not installed")]
    WinFspMissing,
    #[error("I/O error: {0}")]
    Io(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    AuthRejected,
    HostKeyUnknown,
    HostKeyChanged,
    Unreachable,
    RemotePathMissing,
    NotFound,
    PermissionDenied,
    AlreadyExists,
    NotEmpty,
    Unsupported,
    NoSpace,
    DiskFull,
    SessionLost,
    MountPointBusy,
    WinFspMissing,
    Io,
}

impl Error {
    pub fn kind(&self) -> ErrorKind {
        match self {
            Error::AuthRejected => ErrorKind::AuthRejected,
            Error::HostKeyUnknown { .. } => ErrorKind::HostKeyUnknown,
            Error::HostKeyChanged { .. } => ErrorKind::HostKeyChanged,
            Error::Unreachable(_) => ErrorKind::Unreachable,
            Error::RemotePathMissing(_) => ErrorKind::RemotePathMissing,
            Error::NotFound => ErrorKind::NotFound,
            Error::PermissionDenied => ErrorKind::PermissionDenied,
            Error::AlreadyExists => ErrorKind::AlreadyExists,
            Error::NotEmpty => ErrorKind::NotEmpty,
            Error::Unsupported => ErrorKind::Unsupported,
            Error::NoSpace => ErrorKind::NoSpace,
            Error::DiskFull => ErrorKind::DiskFull,
            Error::SessionLost => ErrorKind::SessionLost,
            Error::MountPointBusy(_) => ErrorKind::MountPointBusy,
            Error::WinFspMissing => ErrorKind::WinFspMissing,
            Error::Io(_) => ErrorKind::Io,
        }
    }
}

impl ErrorKind {
    pub fn i18n_key(self) -> &'static str {
        match self {
            ErrorKind::AuthRejected => "error.auth_rejected",
            ErrorKind::HostKeyUnknown => "error.host_key_unknown",
            ErrorKind::HostKeyChanged => "error.host_key_changed",
            ErrorKind::Unreachable => "error.unreachable",
            ErrorKind::RemotePathMissing => "error.remote_path_missing",
            ErrorKind::NotFound => "error.not_found",
            ErrorKind::PermissionDenied => "error.permission_denied",
            ErrorKind::AlreadyExists => "error.already_exists",
            ErrorKind::NotEmpty => "error.not_empty",
            ErrorKind::Unsupported => "error.unsupported",
            ErrorKind::NoSpace => "error.no_space",
            ErrorKind::DiskFull => "error.disk_full",
            ErrorKind::SessionLost => "error.session_lost",
            ErrorKind::MountPointBusy => "error.mount_point_busy",
            ErrorKind::WinFspMissing => "error.win_fsp_missing",
            ErrorKind::Io => "error.io",
        }
    }
}

impl From<SftpError> for Error {
    fn from(e: SftpError) -> Self {
        match e {
            SftpError::Status(s) => match s.status_code {
                StatusCode::NoSuchFile => Error::NotFound,
                StatusCode::PermissionDenied => Error::PermissionDenied,
                StatusCode::OpUnsupported => Error::Unsupported,
                // Failure stays Io here; RemoteFs refines it to AlreadyExists/NotEmpty.
                _ => Error::Io(format!("{}: {}", s.status_code, s.error_message)),
            },
            e @ (SftpError::IO(_) | SftpError::Timeout | SftpError::UnexpectedBehavior(_)) => {
                tracing::warn!(error = %e, "SFTP session lost");
                Error::SessionLost
            }
            SftpError::Limited(m) => Error::Io(m),
            SftpError::UnexpectedPacket => Error::Io("unexpected SFTP packet".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh_sftp::client::error::Error as SftpError;
    use russh_sftp::protocol::{Status, StatusCode};

    fn sftp_status(code: StatusCode) -> SftpError {
        SftpError::Status(Status {
            id: 0,
            status_code: code,
            error_message: String::new(),
            language_tag: String::new(),
        })
    }

    #[test]
    fn sftp_status_maps_to_kind() {
        assert_eq!(
            Error::from(sftp_status(StatusCode::NoSuchFile)).kind(),
            ErrorKind::NotFound
        );
        assert_eq!(
            Error::from(sftp_status(StatusCode::PermissionDenied)).kind(),
            ErrorKind::PermissionDenied
        );
        assert_eq!(
            Error::from(sftp_status(StatusCode::OpUnsupported)).kind(),
            ErrorKind::Unsupported
        );
        assert_eq!(
            Error::from(sftp_status(StatusCode::Failure)).kind(),
            ErrorKind::Io
        );
    }

    #[test]
    fn transport_errors_are_session_lost() {
        assert_eq!(
            Error::from(SftpError::Timeout).kind(),
            ErrorKind::SessionLost
        );
        assert_eq!(
            Error::from(SftpError::IO("broken pipe".into())).kind(),
            ErrorKind::SessionLost
        );
    }

    #[test]
    fn disk_full_translations() {
        let e = Error::DiskFull;
        assert_eq!(e.kind(), ErrorKind::DiskFull);
        assert_eq!(e.kind().i18n_key(), "error.disk_full");
    }

    #[test]
    fn i18n_keys() {
        assert_eq!(
            ErrorKind::HostKeyChanged.i18n_key(),
            "error.host_key_changed"
        );
        assert_eq!(ErrorKind::DiskFull.i18n_key(), "error.disk_full");
    }
}
