//! The kernel device is useful within one mount. Only the full filesystem UUID
//! identifies a volume across boots. Keep the core clone probe's device contract.
use crate::registry::RepoRecord;
use std::path::Path;
use tadpole_core::types::VolumeId;

pub fn wire_id(dev: VolumeId, uuid: Option<u128>) -> String {
    match uuid {
        Some(id) => format!("vol_{id:032x}"),
        None => format!("vol_{:x}", dev.0),
    }
}

impl RepoRecord {
    pub fn volume_key(&self) -> String {
        wire_id(self.volume, self.volume_uuid)
    }

    /// Missing path: a reused device number cannot vouch for a known UUID.
    pub fn on_volume(&self, ancestor: &Path, dev: u64) -> bool {
        match self.volume_uuid {
            Some(id) => probe(ancestor).is_some_and(|(_, uuid)| uuid == id),
            None => dev == self.volume.0,
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub fn probe(_: &Path) -> Option<(VolumeId, u128)> {
    None
}

/// Read both fields in one syscall. Darwin packs fixed attributes on four-byte
/// boundaries: length, returned attribute masks, dev_t, then the 16 UUID bytes.
#[cfg(target_os = "macos")]
pub fn probe(path: &Path) -> Option<(VolumeId, u128)> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    #[repr(C)]
    #[derive(Default)]
    struct Reply {
        length: u32,
        returned: [u32; 5],
        device: libc::dev_t,
        uuid: [u8; 16],
    }
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut attrs = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS | libc::ATTR_CMN_DEVID,
        volattr: libc::ATTR_VOL_INFO | libc::ATTR_VOL_UUID,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    let mut reply = Reply::default();
    let size = std::mem::size_of::<Reply>();
    // SAFETY: path is NUL-terminated, attrs and reply are live, aligned C
    // structures, and size bounds the writable buffer. Neither pointer escapes.
    let rc = unsafe {
        libc::getattrlist(
            path.as_ptr(),
            (&raw mut attrs).cast(),
            (&raw mut reply).cast(),
            size,
            0,
        )
    };
    let uuid = u128::from_be_bytes(reply.uuid);
    (rc == 0
        && reply.length as usize == size
        && reply.returned[0] & libc::ATTR_CMN_DEVID != 0
        && reply.returned[1] & libc::ATTR_VOL_UUID != 0
        && uuid != 0)
        .then_some((VolumeId(reply.device as u32 as u64), uuid))
}
