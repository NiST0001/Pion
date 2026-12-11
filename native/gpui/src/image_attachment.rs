//! Original image input types, matching the desktop composer and native-attachments.ts.
//! Preview codecs and resource validation are a separate admission boundary.
pub const IMAGE_ATTACHMENT_TYPES: &[(&str, &str)] = &[
    ("avif", "image/avif"), ("bmp", "image/bmp"), ("gif", "image/gif"),
    ("heic", "image/heic"), ("ico", "image/x-icon"), ("jpeg", "image/jpeg"),
    ("jpg", "image/jpeg"), ("png", "image/png"), ("svg", "image/svg+xml"),
    ("tif", "image/tiff"), ("tiff", "image/tiff"), ("webp", "image/webp"),
];

pub fn image_attachment_mime(path: &str) -> Option<&'static str> {
    let (_, extension) = path.rsplit_once('.')?;
    IMAGE_ATTACHMENT_TYPES.iter().find_map(|(ext, mime)| extension.eq_ignore_ascii_case(ext).then_some(*mime))
        .or_else(|| image::ImageFormat::from_extension(extension).filter(image::ImageFormat::reading_enabled).map(|format| format.to_mime_type()))
}

pub fn is_image_attachment_mime(mime: &str) -> bool {
    IMAGE_ATTACHMENT_TYPES.iter().any(|(_, supported)| *supported == mime)
        || image::ImageFormat::from_mime_type(mime).is_some_and(|format| format.reading_enabled())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_file_inputs_include_formats_with_deferred_previews() {
        for (extension, mime) in IMAGE_ATTACHMENT_TYPES {
            assert_eq!(image_attachment_mime(&format!("/project/image.{}", extension.to_uppercase())), Some(*mime));
            assert!(is_image_attachment_mime(mime));
        }
        assert_eq!(image_attachment_mime("/project/image.jfif"), Some("image/jpeg"));
        assert_eq!(image_attachment_mime("/project/image.apng"), Some("image/png"));
        for path in ["/project/image.heif", "/project/image.psd", "/project/image.txt"] {
            assert_eq!(image_attachment_mime(path), None);
        }
    }
}
