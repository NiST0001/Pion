//! Poll the change handles from the host's existing snapshot timer.
use std::{io, path::Path, sync::Mutex};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn FindFirstChangeNotificationW(path: *const u16, subtree: i32, filter: u32) -> isize;
    fn FindNextChangeNotification(handle: isize) -> i32;
    fn FindCloseChangeNotification(handle: isize) -> i32;
    fn WaitForSingleObject(handle: isize, timeout_ms: u32) -> u32;
}

#[derive(Debug)]
struct Notification(isize);
impl Drop for Notification {
    fn drop(&mut self) { unsafe { FindCloseChangeNotification(self.0); } }
}

#[derive(Debug)]
pub struct Watch(Mutex<Vec<Notification>>);

impl Watch {
    pub fn new() -> io::Result<Self> { Ok(Self(Mutex::default())) }

    pub fn add(&self, path: &Path) -> io::Result<()> {
        // FILE_NOTIFY_CHANGE_FILE_NAME, DIR_NAME, ATTRIBUTES, SIZE, LAST_WRITE.
        let path = crate::windows::wide(path)?;
        let handle = unsafe { FindFirstChangeNotificationW(path.as_ptr(), 0, 0x1f) };
        if handle == -1 { return Err(io::Error::last_os_error()); }
        self.0.lock().unwrap().push(Notification(handle));
        Ok(())
    }

    pub fn changed(&self) -> bool {
        let mut changed = false;
        self.0.lock().unwrap().retain(|watch| {
            if unsafe { WaitForSingleObject(watch.0, 0) } != 0 { return true; }
            changed = true;
            // Column views reuse their subscriptions after a rescan.
            unsafe { FindNextChangeNotification(watch.0) != 0 }
        });
        changed
    }
}
