//! Dokan filesystem adapter: exposes a [`Vfs`] (the DCSP client) as a Windows drive.
//!
//! The Dokan driver is installed separately (`dokan2.sys`); this crate ships only the user-mode
//! handler. Mounting runs on a dedicated thread because Dokan's `FileSystem` borrows the mounter.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::anyhow;
use dc_protocol::FileMetadata;
use dc_vfs::Vfs;
use dokan::{
    CreateFileInfo, DiskSpaceInfo, FileInfo, FileSystemHandler, FileSystemMounter, FindData,
    MountFlags, MountOptions, OperationInfo, OperationResult, VolumeInfo,
};
use tracing::{debug, info, warn};
use widestring::{U16CStr, U16CString};
use winapi::shared::ntstatus::{
    STATUS_ACCESS_DENIED, STATUS_NOT_A_DIRECTORY, STATUS_NOT_IMPLEMENTED, STATUS_OBJECT_NAME_COLLISION,
    STATUS_OBJECT_NAME_NOT_FOUND, STATUS_UNSUCCESSFUL,
};

const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
const FILE_DIRECTORY_FILE: u32 = 0x0000_0001;
const FILE_NON_DIRECTORY_FILE: u32 = 0x0000_0040;

const FILE_SUPERSEDE: u32 = 0;
const FILE_OPEN: u32 = 1;
const FILE_CREATE: u32 = 2;
const FILE_OPEN_IF: u32 = 3;
const FILE_OVERWRITE: u32 = 4;
const FILE_OVERWRITE_IF: u32 = 5;

const READ_CHUNK: u32 = 1024 * 1024;

/// Live volume numbers shared with the worker (phone total/free bytes).
#[derive(Default)]
pub struct VolumeCell {
    total: AtomicU64,
    free: AtomicU64,
    accessed: AtomicBool,
}

impl VolumeCell {
    pub fn set(&self, total: u64, free: u64) {
        self.total.store(total, Ordering::Relaxed);
        self.free.store(free, Ordering::Relaxed);
    }

    pub fn get(&self) -> (u64, u64) {
        (
            self.total.load(Ordering::Relaxed),
            self.free.load(Ordering::Relaxed),
        )
    }

    /// Marks that Explorer or a program touched the drive so the worker can
    /// refresh free space on demand instead of polling on a timer.
    pub fn note_activity(&self) {
        self.accessed.store(true, Ordering::Relaxed);
    }

    /// Returns and clears the activity flag. A `false` result in the same tick
    /// keeps the pending flag for the next debounce window.
    pub fn take_activity(&self) -> bool {
        self.accessed.swap(false, Ordering::Relaxed)
    }
}

fn to_path(name: &U16CStr) -> String {
    let raw = name.to_string_lossy();
    let unix = raw.replace('\\', "/");
    let trimmed = unix.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

fn is_visible_windows_name(name: &str) -> bool {
    !name.is_empty()
        && !name.ends_with(' ')
        && !name.ends_with('.')
        && !name
            .chars()
            .any(|c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        && name.chars().all(|c| (c as u32) >= 32)
}

fn attributes_of(is_dir: bool) -> u32 {
    if is_dir {
        FILE_ATTRIBUTE_DIRECTORY
    } else {
        FILE_ATTRIBUTE_NORMAL
    }
}

fn to_system_time(dt: Option<chrono::DateTime<chrono::Utc>>) -> SystemTime {
    let secs = dt
        .map(|value| value.timestamp().max(0) as u64)
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
        });
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn fill_file_info(meta: &FileMetadata) -> FileInfo {
    FileInfo {
        attributes: attributes_of(meta.is_dir),
        creation_time: to_system_time(meta.created.or(meta.modified)),
        last_access_time: to_system_time(meta.modified),
        last_write_time: to_system_time(meta.modified),
        file_size: if meta.is_dir { 0 } else { meta.size },
        number_of_links: 1,
        file_index: 0,
    }
}

fn fill_find_data(meta: &FileMetadata) -> Option<FindData> {
    Some(FindData {
        attributes: attributes_of(meta.is_dir),
        creation_time: to_system_time(meta.created.or(meta.modified)),
        last_access_time: to_system_time(meta.modified),
        last_write_time: to_system_time(meta.modified),
        file_size: if meta.is_dir { 0 } else { meta.size },
        file_name: U16CString::from_str(&meta.name).ok()?,
    })
}

/// Whether the Dokan kernel driver is installed and running.
pub fn driver_available() -> bool {
    dokan::get_driver_version() != 0
}

/// Per-open-handle state.
pub struct HandleContext {
    path: String,
    is_dir: bool,
    delete_pending: Mutex<bool>,
}

/// The Dokan handler shared by every dispatcher thread.
pub struct NearMountDokan<V: Vfs> {
    vfs: Arc<V>,
    runtime: tokio::runtime::Handle,
    volume: Arc<VolumeCell>,
    volume_name: String,
}

impl<V: Vfs> NearMountDokan<V> {
    pub fn new(
        vfs: Arc<V>,
        runtime: tokio::runtime::Handle,
        volume: Arc<VolumeCell>,
        volume_name: String,
    ) -> Self {
        Self {
            vfs,
            runtime,
            volume,
            volume_name,
        }
    }

    fn block_on<F: std::future::Future>(&self, future: F) -> F::Output {
        self.runtime.block_on(future)
    }

    fn stat(&self, path: &str) -> OperationResult<FileMetadata> {
        self.block_on(self.vfs.stat(path)).map_err(|e| {
            debug!("stat {path}: {e:#}");
            if format!("{e:#}").contains("Access denied") {
                STATUS_ACCESS_DENIED
            } else {
                STATUS_OBJECT_NAME_NOT_FOUND
            }
        })
    }

    fn generic_error<E: std::fmt::Display>(&self, what: &str, error: E) -> i32 {
        debug!("{what}: {error}");
        let text = error.to_string();
        if text.contains("Access denied") {
            STATUS_ACCESS_DENIED
        } else {
            STATUS_UNSUCCESSFUL
        }
    }

    fn ensure_parent(&self, path: &str, is_dir: bool) -> OperationResult<()> {
        if is_dir {
            self.block_on(self.vfs.create_dir(path))
                .map_err(|e| self.generic_error("create_dir", e))
        } else {
            self.block_on(self.vfs.write_file(path, 0, Vec::new()))
                .map_err(|e| self.generic_error("create file", e))
        }
    }
}

impl<'c, 'h: 'c, V: Vfs + 'static> FileSystemHandler<'c, 'h> for NearMountDokan<V> {
    type Context = HandleContext;

    fn create_file(
        &'h self,
        file_name: &U16CStr,
        _security_context: &dokan::IO_SECURITY_CONTEXT,
        _desired_access: winapi::um::winnt::ACCESS_MASK,
        _file_attributes: u32,
        _share_access: u32,
        create_disposition: u32,
        create_options: u32,
        _info: &mut OperationInfo<'c, 'h, Self>,
    ) -> OperationResult<CreateFileInfo<Self::Context>> {
        self.volume.note_activity();
        let path = to_path(file_name);
        let create_dir = create_options & FILE_DIRECTORY_FILE != 0;
        let no_dir = create_options & FILE_NON_DIRECTORY_FILE != 0;
        let exists = self.stat(&path).ok();
        let exists_is_dir = exists.as_ref().map(|m| m.is_dir).unwrap_or(false);

        if exists.is_some() && no_dir && exists_is_dir {
            return Err(STATUS_ACCESS_DENIED);
        }
        if exists.is_some() && create_dir && !exists_is_dir {
            return Err(STATUS_ACCESS_DENIED);
        }

        let mut created = false;
        match create_disposition {
            FILE_OPEN => {
                if exists.is_none() {
                    return Err(STATUS_OBJECT_NAME_NOT_FOUND);
                }
            }
            FILE_CREATE => {
                if exists.is_some() {
                    return Err(STATUS_OBJECT_NAME_COLLISION);
                }
                self.ensure_parent(&path, create_dir)?;
                created = true;
            }
            FILE_OPEN_IF => {
                if exists.is_none() {
                    self.ensure_parent(&path, create_dir)?;
                    created = true;
                }
            }
            FILE_OVERWRITE => {
                let meta = exists.ok_or(STATUS_OBJECT_NAME_NOT_FOUND)?;
                if meta.is_dir {
                    return Err(STATUS_ACCESS_DENIED);
                }
                self.block_on(self.vfs.set_file_size(&path, 0))
                    .map_err(|e| self.generic_error("truncate", e))?;
            }
            FILE_OVERWRITE_IF | FILE_SUPERSEDE => {
                if let Some(meta) = exists {
                    if meta.is_dir {
                        return Err(STATUS_ACCESS_DENIED);
                    }
                    self.block_on(self.vfs.set_file_size(&path, 0))
                        .map_err(|e| self.generic_error("truncate", e))?;
                } else {
                    self.ensure_parent(&path, create_dir)?;
                    created = true;
                }
            }
            _ => return Err(STATUS_NOT_IMPLEMENTED),
        }

        let meta = self.stat(&path)?;
        Ok(CreateFileInfo {
            context: HandleContext {
                path,
                is_dir: meta.is_dir,
                delete_pending: Mutex::new(false),
            },
            is_dir: meta.is_dir,
            new_file_created: created,
        })
    }

    fn cleanup(
        &'h self,
        _file_name: &U16CStr,
        info: &OperationInfo<'c, 'h, Self>,
        context: &'c Self::Context,
    ) {
        let marked = *context
            .delete_pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if marked || info.delete_on_close() {
            if let Err(e) = self.block_on(self.vfs.delete(&context.path)) {
                warn!("delete {} failed: {e}, ignoring", context.path);
            } else {
                self.volume.note_activity();
            }
        }
    }

    fn close_file(
        &'h self,
        _file_name: &U16CStr,
        _info: &OperationInfo<'c, 'h, Self>,
        _context: &'c Self::Context,
    ) {
    }

    fn read_file(
        &'h self,
        _file_name: &U16CStr,
        offset: i64,
        buffer: &mut [u8],
        _info: &OperationInfo<'c, 'h, Self>,
        context: &'c Self::Context,
    ) -> OperationResult<u32> {
        if context.is_dir || buffer.is_empty() {
            return Ok(0);
        }
        let want = (buffer.len() as u32).min(READ_CHUNK);
        let data = self
            .block_on(self.vfs.read_file(&context.path, offset.max(0) as u64, want))
            .map_err(|e| self.generic_error("read", e))?;
        let n = data.len().min(buffer.len());
        buffer[..n].copy_from_slice(&data[..n]);
        Ok(n as u32)
    }

    fn write_file(
        &'h self,
        _file_name: &U16CStr,
        offset: i64,
        buffer: &[u8],
        info: &OperationInfo<'c, 'h, Self>,
        context: &'c Self::Context,
    ) -> OperationResult<u32> {
        if context.is_dir {
            return Err(STATUS_ACCESS_DENIED);
        }
        let offset = if info.write_to_eof() {
            self.stat(&context.path)?.size
        } else {
            offset.max(0) as u64
        };
        self.block_on(self.vfs.write_file(&context.path, offset, buffer.to_vec()))
            .map_err(|e| self.generic_error("write", e))?;
        self.volume.note_activity();
        Ok(buffer.len() as u32)
    }

    fn flush_file_buffers(
        &'h self,
        _file_name: &U16CStr,
        _info: &OperationInfo<'c, 'h, Self>,
        _context: &'c Self::Context,
    ) -> OperationResult<()> {
        Ok(())
    }

    fn get_file_information(
        &'h self,
        _file_name: &U16CStr,
        _info: &OperationInfo<'c, 'h, Self>,
        context: &'c Self::Context,
    ) -> OperationResult<FileInfo> {
        Ok(fill_file_info(&self.stat(&context.path)?))
    }

    fn find_files(
        &'h self,
        _file_name: &U16CStr,
        mut fill_find_data: impl FnMut(&FindData) -> dokan::FillDataResult,
        _info: &OperationInfo<'c, 'h, Self>,
        context: &'c Self::Context,
    ) -> OperationResult<()> {
        self.volume.note_activity();
        if !context.is_dir {
            return Err(STATUS_NOT_A_DIRECTORY);
        }
        let mut entries = self
            .block_on(self.vfs.list_dir(&context.path))
            .map_err(|e| self.generic_error("list_dir", e))?;
        entries.retain(|entry| is_visible_windows_name(&entry.name));
        entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        entries.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));

        for entry in entries {
            let Some(data) = fill_find_data_for(&entry) else {
                continue;
            };
            if fill_find_data(&data).is_err() {
                break;
            }
        }
        Ok(())
    }

    fn set_file_time(
        &'h self,
        _file_name: &U16CStr,
        _creation_time: dokan::FileTimeOperation,
        _last_access_time: dokan::FileTimeOperation,
        _last_write_time: dokan::FileTimeOperation,
        _info: &OperationInfo<'c, 'h, Self>,
        _context: &'c Self::Context,
    ) -> OperationResult<()> {
        Ok(())
    }

    fn set_file_attributes(
        &'h self,
        _file_name: &U16CStr,
        _file_attributes: u32,
        _info: &OperationInfo<'c, 'h, Self>,
        _context: &'c Self::Context,
    ) -> OperationResult<()> {
        // PowerShell's Remove-Item clears attributes before deleting; Dokan's
        // default STATUS_NOT_IMPLEMENTED becomes ERROR_INVALID_FUNCTION.
        Ok(())
    }

    fn delete_file(
        &'h self,
        _file_name: &U16CStr,
        info: &OperationInfo<'c, 'h, Self>,
        context: &'c Self::Context,
    ) -> OperationResult<()> {
        *context
            .delete_pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = info.delete_on_close();
        Ok(())
    }

    fn delete_directory(
        &'h self,
        _file_name: &U16CStr,
        info: &OperationInfo<'c, 'h, Self>,
        context: &'c Self::Context,
    ) -> OperationResult<()> {
        *context
            .delete_pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = info.delete_on_close();
        Ok(())
    }

    fn move_file(
        &'h self,
        file_name: &U16CStr,
        new_file_name: &U16CStr,
        _replace_if_existing: bool,
        _info: &OperationInfo<'c, 'h, Self>,
        context: &'c Self::Context,
    ) -> OperationResult<()> {
        let from = to_path(file_name);
        let from = if context.path.ends_with(&from) {
            context.path.clone()
        } else {
            from
        };
        let to = to_path(new_file_name);
        self.block_on(self.vfs.rename(&from, &to))
            .map_err(|e| self.generic_error("rename", e))?;
        self.volume.note_activity();
        Ok(())
    }

    fn set_end_of_file(
        &'h self,
        _file_name: &U16CStr,
        offset: i64,
        _info: &OperationInfo<'c, 'h, Self>,
        context: &'c Self::Context,
    ) -> OperationResult<()> {
        self.block_on(self.vfs.set_file_size(&context.path, offset.max(0) as u64))
            .map_err(|e| self.generic_error("set size", e))?;
        self.volume.note_activity();
        Ok(())
    }

    fn set_allocation_size(
        &'h self,
        _file_name: &U16CStr,
        _alloc_size: i64,
        _info: &OperationInfo<'c, 'h, Self>,
        _context: &'c Self::Context,
    ) -> OperationResult<()> {
        Ok(())
    }

    fn get_disk_free_space(
        &'h self,
        _info: &OperationInfo<'c, 'h, Self>,
    ) -> OperationResult<DiskSpaceInfo> {
        self.volume.note_activity();
        let (total, free) = self.volume.get();
        let (total, free) = if total > 0 {
            (total, free)
        } else {
            (64 * 1024 * 1024 * 1024, 32 * 1024 * 1024 * 1024)
        };
        Ok(DiskSpaceInfo {
            byte_count: total,
            free_byte_count: free,
            available_byte_count: free,
        })
    }

    fn get_volume_information(
        &'h self,
        _info: &OperationInfo<'c, 'h, Self>,
    ) -> OperationResult<VolumeInfo> {
        self.volume.note_activity();
        Ok(VolumeInfo {
            name: U16CString::from_str(&self.volume_name)
                .or_else(|_| U16CString::from_str("NearMount"))
                .unwrap_or_default(),
            serial_number: 0x4443_4F4E,
            max_component_length: 255,
            fs_flags: 0,
            fs_name: U16CString::from_str("NTFS").unwrap_or_default(),
        })
    }

    fn mounted(
        &'h self,
        _mount_point: &U16CStr,
        _info: &OperationInfo<'c, 'h, Self>,
    ) -> OperationResult<()> {
        Ok(())
    }

    fn unmounted(&'h self, _info: &OperationInfo<'c, 'h, Self>) -> OperationResult<()> {
        Ok(())
    }
}

fn fill_find_data_for(meta: &FileMetadata) -> Option<FindData> {
    fill_find_data(meta)
}

/// A live Dokan mount. Dropping it unmounts and waits for the dispatcher to stop.
pub struct DokanMount {
    mount_point: U16CString,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl DokanMount {
    fn close(&mut self) {
        // Signal the mount thread and let it perform the single unmount call;
        // calling DokanRemoveMountPoint from both threads can block for ~10 s.
        self.stop.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        info!("Dokan mount {} closed", self.mount_point.to_string_lossy());
    }

    pub fn unmount(mut self) {
        self.close();
        std::mem::forget(self);
    }
}

impl Drop for DokanMount {
    fn drop(&mut self) {
        self.close();
    }
}

fn sanitize_volume_label(name: &str) -> String {
    let cleaned: String = name.chars().filter(|ch| !ch.is_control()).collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "NearMount".to_string()
    } else {
        trimmed.chars().take(32).collect()
    }
}

/// Mounts the VFS on `drive` (`"Z"` or `"Z:"`) with Explorer volume label
/// `volume_name` and returns a live mount handle.
pub fn mount<V: Vfs + 'static>(
    vfs: Arc<V>,
    runtime: tokio::runtime::Handle,
    volume: Arc<VolumeCell>,
    drive: &str,
    volume_name: &str,
) -> anyhow::Result<DokanMount> {
    let letter = drive.trim().trim_end_matches(':').to_uppercase();
    if letter.len() != 1 {
        return Err(anyhow!("invalid drive letter: {drive}"));
    }
    let mount_point = U16CString::from_str(&letter)
        .map_err(|_| anyhow!("invalid drive letter: {drive}"))?;
    let volume_name = sanitize_volume_label(volume_name);

    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(dokan::init);
    let handler = NearMountDokan::new(vfs, runtime, volume, volume_name);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    let mount_thread_point = mount_point.clone();
    let (tx, rx) = mpsc::channel();

    let join = std::thread::Builder::new()
        .name(format!("dokan-{letter}"))
        .spawn(move || {
            let options = MountOptions {
                flags: MountFlags::CURRENT_SESSION,
                ..Default::default()
            };
            let mut mounter =
                FileSystemMounter::new(&handler, &mount_thread_point, &options);
            match mounter.mount() {
                Ok(file_system) => {
                    let _ = tx.send(Ok(()));
                    info!("Dokan mounted on {letter}:");
                    while !stop_thread.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    let _ = dokan::unmount(&mount_thread_point);
                    drop(file_system);
                }
                Err(e) => {
                    let _ = tx.send(Err(anyhow!("dokan mount failed: {e}")));
                }
            }
        })?;

    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(())) => Ok(DokanMount {
            mount_point,
            stop,
            join: Some(join),
        }),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(anyhow!("dokan mount timed out")),
    }
}

#[cfg(test)]
mod tests {
    use super::{VolumeCell, sanitize_volume_label};

    #[test]
    fn activity_flag_is_consumed_once() {
        let cell = VolumeCell::default();
        assert!(!cell.take_activity());
        cell.note_activity();
        assert!(cell.take_activity());
        assert!(!cell.take_activity());
    }

    #[test]
    fn volume_label_is_trimmed_limited_and_has_fallback() {
        assert_eq!(sanitize_volume_label("  Telefonum  "), "Telefonum");
        assert_eq!(sanitize_volume_label(" \t "), "NearMount");
        let long = "a".repeat(40);
        assert_eq!(sanitize_volume_label(&long).chars().count(), 32);
    }
}
