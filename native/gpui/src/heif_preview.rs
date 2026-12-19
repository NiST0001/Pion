//! libheif v1 C ABI, loaded only by the isolated bytes-in/PNG-out worker.
use super::Result;
use std::{ffi::{c_int, c_void}, ptr, slice};

type Handle = *mut c_void;
#[repr(C)]
struct Error { code: c_int, subcode: c_int, message: *const u8 }
impl Error {
    fn check(self) -> Result<()> { if self.code == 0 { Ok(()) } else { Err("HEIF decoder") } }
}
struct Owned(Handle, unsafe extern "C" fn(Handle));
impl Drop for Owned {
    fn drop(&mut self) { unsafe { (self.1)(self.0) } }
}

#[cfg(windows)]
fn library() -> Option<libloading::Library> {
    use libloading::os::windows::{Library, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS};
    // MSVC/vcpkg and MinGW use different DLL names. The worker has no inherited PATH.
    ["heif.dll", "libheif.dll", "libheif-1.dll"].into_iter().find_map(|name| unsafe {
        Library::load_with_flags(name, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS).ok().map(Into::into)
    })
}

#[cfg(not(windows))]
fn library() -> Option<libloading::Library> {
    #[cfg(target_os = "macos")]
    let names = ["libheif.1.dylib", "/opt/homebrew/lib/libheif.1.dylib", "/usr/local/lib/libheif.1.dylib", "libheif.dylib"];
    #[cfg(not(target_os = "macos"))]
    let names = ["libheif.so.1"];
    names.into_iter().find_map(|name| unsafe { libloading::Library::new(name).ok() })
}

pub(super) fn decode(bytes: &[u8]) -> Result<image::DynamicImage> {
    const RGB: c_int = 1;
    const RGBA: c_int = 11;
    const INTERLEAVED: c_int = 10;
    // The source slice and library outlive all three handles. Copy the decoded
    // interleaved plane row by row: the codec may pad each row independently.
    unsafe {
        let lib = library().ok_or("HEIF unavailable")?;
        macro_rules! api {
            ($name:ident, ($($arg:ty),*) -> $ret:ty) => {
                *lib.get::<unsafe extern "C" fn($($arg),*) -> $ret>(stringify!($name).as_bytes()).map_err(|_| "HEIF ABI")?
            };
        }
        let free = api!(heif_context_free, (Handle) -> ());
        let release = api!(heif_image_handle_release, (Handle) -> ());
        let release_image = api!(heif_image_release, (Handle) -> ());
        let ctx = api!(heif_context_alloc, () -> Handle)();
        if ctx.is_null() { return Err("HEIF context"); }
        let ctx = Owned(ctx, free);
        api!(heif_context_read_from_memory_without_copy, (Handle, *const u8, usize, Handle) -> Error)(
            ctx.0, bytes.as_ptr(), bytes.len(), ptr::null_mut()).check()?;
        let mut handle = ptr::null_mut();
        api!(heif_context_get_primary_image_handle, (Handle, *mut Handle) -> Error)(ctx.0, &mut handle).check()?;
        let handle = Owned(handle, release);
        let mut decoded = ptr::null_mut();
        api!(heif_decode_image, (Handle, *mut Handle, c_int, c_int, Handle) -> Error)(
            handle.0, &mut decoded, RGB, RGBA, ptr::null_mut()).check()?;
        let decoded = Owned(decoded, release_image);
        let width = api!(heif_image_get_width, (Handle, c_int) -> c_int)(decoded.0, INTERLEAVED);
        let height = api!(heif_image_get_height, (Handle, c_int) -> c_int)(decoded.0, INTERLEAVED);
        let mut stride = 0;
        let pixels = api!(heif_image_get_plane_readonly, (Handle, c_int, *mut c_int) -> *const u8)(decoded.0, INTERLEAVED, &mut stride);
        if pixels.is_null() || width <= 0 || height <= 0 || stride / 4 < width { return Err("HEIF plane"); }
        let mut rgba = image::RgbaImage::new(width as u32, height as u32);
        for (y, row) in rgba.chunks_exact_mut(width as usize * 4).enumerate() {
            row.copy_from_slice(slice::from_raw_parts(pixels.add(y * stride as usize), row.len()));
        }
        Ok(image::DynamicImage::ImageRgba8(rgba))
    }
}
