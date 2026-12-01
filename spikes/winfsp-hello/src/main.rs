//! Spike: read-only WinFsp volume holding one file, `hello.txt` = `hello`.
//! Usage: `winfsp-hello <FileInfoTimeout ms>`; mounts on X: for 30 s.
//! Each `read_async` call prints one `read_async #N` line so CI can count
//! calls between its own steps; the total is printed on exit.

use std::ffi::c_void;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::Duration;

use winfsp::filesystem::{
    AsyncFileSystemContext, DirInfo, DirMarker, FileInfo, FileSecurity, FileSystemContext,
    OpenFileInfo, VolumeInfo, WideNameInfo,
};
use winfsp::host::{FileSystemHost, VolumeParams};
use winfsp::{FspError, U16CStr, U16CString};

const CONTENT: &[u8] = b"hello";
const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const STATUS_OBJECT_NAME_NOT_FOUND: i32 = 0xC000_0034_u32 as i32;
const STATUS_END_OF_FILE: i32 = 0xC000_0011_u32 as i32;

static READS: AtomicU64 = AtomicU64::new(0);

struct Hello;

/// File context: `true` for the root directory, `false` for `hello.txt`.
type IsDir = bool;

fn info(is_dir: IsDir) -> FileInfo {
    let mut fi = FileInfo::default();
    if is_dir {
        fi.file_attributes = FILE_ATTRIBUTE_DIRECTORY;
    } else {
        fi.file_attributes = FILE_ATTRIBUTE_READONLY;
        fi.file_size = CONTENT.len() as u64;
        fi.allocation_size = 4096;
    }
    fi.index_number = u64::from(!is_dir) + 1;
    fi
}

fn lookup(name: &U16CStr) -> winfsp::Result<IsDir> {
    match name.to_string_lossy().as_str() {
        "\\" => Ok(true),
        "\\hello.txt" => Ok(false),
        _ => Err(FspError::NTSTATUS(STATUS_OBJECT_NAME_NOT_FOUND)),
    }
}

impl FileSystemContext for Hello {
    type FileContext = IsDir;

    fn get_security_by_name(
        &self,
        file_name: &U16CStr,
        _security_descriptor: Option<&mut [c_void]>,
        _reparse_point_resolver: impl FnOnce(&U16CStr) -> Option<FileSecurity>,
    ) -> winfsp::Result<FileSecurity> {
        // No security descriptor (size 0): WinFsp then grants the requested access.
        Ok(FileSecurity {
            reparse: false,
            sz_security_descriptor: 0,
            attributes: info(lookup(file_name)?).file_attributes,
        })
    }

    fn open(
        &self,
        file_name: &U16CStr,
        _create_options: u32,
        _granted_access: u32,
        file_info: &mut OpenFileInfo,
    ) -> winfsp::Result<IsDir> {
        let is_dir = lookup(file_name)?;
        *file_info.as_mut() = info(is_dir);
        Ok(is_dir)
    }

    fn close(&self, _context: IsDir) {}

    fn get_file_info(&self, context: &IsDir, file_info: &mut FileInfo) -> winfsp::Result<()> {
        *file_info = info(*context);
        Ok(())
    }

    fn get_volume_info(&self, out_volume_info: &mut VolumeInfo) -> winfsp::Result<()> {
        out_volume_info.total_size = 1 << 20;
        out_volume_info.free_size = 0;
        out_volume_info.set_volume_label("hello");
        Ok(())
    }

    fn read_directory(
        &self,
        _context: &IsDir,
        _pattern: Option<&U16CStr>,
        marker: DirMarker,
        buffer: &mut [u8],
    ) -> winfsp::Result<u32> {
        let entries = [(".", true), ("..", true), ("hello.txt", false)];
        // The marker is the last name already returned: resume after it.
        let start = marker.inner_as_cstr().map_or(0, |m| {
            entries
                .iter()
                .position(|(n, _)| U16CString::from_str_truncate(n).as_ucstr() == m)
                .map_or(entries.len(), |i| i + 1)
        });
        let mut cursor = 0;
        for &(name, is_dir) in &entries[start..] {
            let mut entry: DirInfo = DirInfo::new();
            entry.set_name(name)?;
            *entry.file_info_mut() = info(is_dir);
            if !entry.append_to_buffer(buffer, &mut cursor) {
                return Ok(cursor);
            }
        }
        DirInfo::<255>::finalize_buffer(buffer, &mut cursor);
        Ok(cursor)
    }
}

impl AsyncFileSystemContext for Hello {
    fn read_async(
        &self,
        _context: &IsDir,
        buffer: &mut [u8],
        offset: u64,
    ) -> impl Future<Output = winfsp::Result<u32>> + Send {
        let n = READS.fetch_add(1, Ordering::SeqCst) + 1;
        println!("read_async #{n} offset={offset} len={}", buffer.len());
        async move {
            let rest = CONTENT
                .get(offset as usize..)
                .filter(|r| !r.is_empty())
                .ok_or(FspError::NTSTATUS(STATUS_END_OF_FILE))?;
            let len = rest.len().min(buffer.len());
            buffer[..len].copy_from_slice(&rest[..len]);
            Ok(len as u32)
        }
    }

    fn spawn_task(&self, future: impl Future<Output = ()> + Send + 'static) {
        // ponytail: one thread per request, a real executor in the engine.
        thread::spawn(move || block_on(future));
    }
}

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let mut cx = Context::from_waker(&waker);
    loop {
        if let Poll::Ready(out) = future.as_mut().poll(&mut cx) {
            return out;
        }
        thread::park();
    }
}

fn main() {
    let timeout: u32 = std::env::args()
        .nth(1)
        .and_then(|t| t.parse().ok())
        .expect("usage: winfsp-hello <FileInfoTimeout ms>");
    winfsp::winfsp_init().expect("winfsp_init");

    let mut params = VolumeParams::new();
    params
        .filesystem_name("hello")
        .case_sensitive_search(true)
        .file_info_timeout(timeout)
        .flush_and_purge_on_cleanup(true);

    let mut host: FileSystemHost<Hello> =
        FileSystemHost::new_async(params, Hello).expect("FileSystemHost::new_async");
    host.mount("X:").expect("mount X:");
    host.start().expect("start");
    println!("mounted X: with FileInfoTimeout={timeout}");

    thread::sleep(Duration::from_secs(30));
    // Drop waits for in-flight tasks, unmounts X: and stops the dispatcher.
    drop(host);
    println!("read_async calls: {}", READS.load(Ordering::SeqCst));
}
