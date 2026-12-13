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

pub(super) fn decode(bytes: &[u8]) -> Result<image::DynamicImage> {
    const RGB: c_int = 1;
    const RGBA: c_int = 11;
    const INTERLEAVED: c_int = 10;
    // The source slice and library outlive all three handles. Copy the decoded
    // interleaved plane row by row: the codec may pad each row independently.
    unsafe {
        let lib = libloading::Library::new("libheif.so.1").map_err(|_| "HEIF unavailable")?;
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
