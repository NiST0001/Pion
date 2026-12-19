//! One kqueue per snapshot, one vnode subscription per scanned directory.
use std::{
    fs::{File, OpenOptions}, io, mem::MaybeUninit,
    os::{fd::{AsRawFd, FromRawFd, OwnedFd}, unix::fs::OpenOptionsExt},
    path::Path, ptr, sync::Mutex,
};

#[derive(Debug)]
pub struct Watch {
    queue: OwnedFd,
    directories: Mutex<Vec<File>>,
}

impl Watch {
    pub fn new() -> io::Result<Self> {
        let fd = unsafe { libc::kqueue() };
        if fd < 0 { return Err(io::Error::last_os_error()); }
        Ok(Self { queue: unsafe { OwnedFd::from_raw_fd(fd) }, directories: Mutex::default() })
    }

    pub fn add(&self, path: &Path) -> io::Result<()> {
        let dir = OpenOptions::new().read(true).custom_flags(libc::O_EVTONLY).open(path)?;
        let event = libc::kevent {
            ident: dir.as_raw_fd() as usize,
            filter: libc::EVFILT_VNODE,
            flags: libc::EV_ADD | libc::EV_CLEAR,
            fflags: libc::NOTE_WRITE | libc::NOTE_DELETE | libc::NOTE_RENAME | libc::NOTE_ATTRIB | libc::NOTE_REVOKE,
            data: 0, udata: ptr::null_mut(),
        };
        if unsafe { libc::kevent(self.queue.as_raw_fd(), &event, 1, ptr::null_mut(), 0, ptr::null()) } < 0 {
            return Err(io::Error::last_os_error());
        }
        // Closing this descriptor also removes the subscription.
        self.directories.lock().unwrap().push(dir);
        Ok(())
    }

    pub fn changed(&self) -> bool {
        let mut event = MaybeUninit::uninit();
        let now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        unsafe { libc::kevent(self.queue.as_raw_fd(), ptr::null(), 0, event.as_mut_ptr(), 1, &now) > 0 }
    }
}
