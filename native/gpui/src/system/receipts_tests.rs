//! Pure receipt, PNG and path-identity regressions. No App, platform, clipboard,
//! dialog or filesystem calls; these source regressions have not been executed.
use super::*;
fn scope(selection: u64) -> BusinessScope {
    BusinessScope { target: None, epoch: 2, selection, active: true }
}
fn guard() -> LocalGuard {
    let mut guard = LocalGuard::default(); guard.set_scope(scope(4)); guard
}
#[test]
fn default_and_inactive_scopes_never_admit_system_work() {
    let tickets = Cell::new(0);
    let mut g = LocalGuard::default();
    assert!(g.begin(&tickets).is_none());
    g.set_scope(BusinessScope { active: false, ..scope(4) });
    assert!(g.begin(&tickets).is_none());
    g.set_scope(BusinessScope { epoch: 0, ..scope(4) });
    assert!(g.begin(&tickets).is_none());
    g.set_scope(scope(0)); assert!(g.begin(&tickets).is_none());
    assert_eq!(tickets.get(), 0);
}
#[test]
fn original_platform_future_holds_slot_across_hide_and_aba() {
    let tickets = Cell::new(0); let mut g = guard();
    let original = g.begin(&tickets).unwrap();
    g.set_scope(BusinessScope { active: false, ..scope(4) });
    g.set_scope(scope(4));
    assert!(g.begin(&tickets).is_none());
    assert!(!g.finish(&original));
    assert!(g.pending.is_none());
    assert!(g.begin(&tickets).is_some());
}
#[test]
fn wrong_completion_never_frees_original_request() {
    let tickets = Cell::new(0); let mut g = guard();
    let original = g.begin(&tickets).unwrap();
    let mut foreign = original.clone(); foreign.ticket += 1;
    assert!(g.busy()); assert!(g.pending_current(&original));
    assert!(!g.pending_current(&foreign));
    assert!(!g.finish(&foreign)); assert_eq!(g.pending.as_ref(), Some(&original));
    assert!(g.finish(&original));
    assert!(!g.busy()); assert!(!g.pending_current(&original));
}
#[test]
fn scope_and_owner_close_retire_adoption_without_releasing_platform_work() {
    let tickets = Cell::new(0); let mut g = guard();
    let original = g.begin(&tickets).unwrap();
    g.owner_closed(99); assert!(g.current(&original));
    g.owner_closed(2); assert!(!g.current(&original));
    assert_eq!(g.pending.as_ref(), Some(&original));
    g.set_scope(BusinessScope { epoch: 3, ..scope(4) });
    assert!(g.begin(&tickets).is_none()); assert!(!g.finish(&original));
    assert!(g.begin(&tickets).is_some());
}
#[test]
fn local_adoption_is_one_shot_and_exact_selection() {
    let tickets = Cell::new(0); let mut g = guard();
    let r = g.begin(&tickets).unwrap(); assert!(g.finish(&r));
    assert!(!g.consume(&r)); assert!(g.arm(&r));
    assert!(g.consume(&r)); assert!(!g.consume(&r));
    assert!(!g.arm(&r)); // same scope/ticket stays spent, even after consumption
    let newer = g.begin(&tickets).unwrap(); assert!(g.finish(&newer)); assert!(g.arm(&newer));
    g.set_scope(scope(5)); g.set_scope(scope(4));
    assert!(!g.consume(&newer)); assert!(!g.arm(&newer));
}
#[test]
fn unrelated_old_receipt_never_consumes_new_adoption() {
    let tickets = Cell::new(0); let mut g = guard();
    let old = g.begin(&tickets).unwrap(); assert!(g.finish(&old));
    let new = g.begin(&tickets).unwrap(); assert!(g.finish(&new)); assert!(g.arm(&new));
    assert!(!g.consume(&old)); assert!(g.consume(&new));
}
#[test]
fn generation_and_shared_ticket_exhaustion_fail_closed() {
    let mut g = guard(); let tickets = Cell::new(MAX_TICKET);
    assert!(g.begin(&tickets).is_none());
    tickets.set(0); g.generation = u64::MAX; g.retire();
    assert!(g.begin(&tickets).is_none()); assert!(g.exhausted);
}
#[test]
fn clipboard_keeps_full_utf8_across_parts() {
    let body = "中".repeat(32 * 1024);
    assert_eq!(clipboard_text([body.clone(), "!".into()]), Some(format!("{body}!")));
    assert!(clipboard_text([String::new()]).is_none());
    assert!(clipboard_text(["a\0b".into()]).is_none());
}
#[test]
fn picker_returns_only_one_untrusted_absolute_candidate() {
    assert!(selected_paths(vec![], FilePurpose::ImageAttachment).is_none());
    assert!(selected_paths(vec!["a.png".into()], FilePurpose::ImageAttachment).is_none());
    let root = if cfg!(windows) { "C:\\" } else { "/" };
    let path = PathBuf::from(format!("{root}{}demo.PNG", "dir/".repeat(1024)));
    assert!(selected_paths(vec![path.clone()], FilePurpose::ImageAttachment).is_some());
    assert!(selected_paths(vec![path.clone(), path], FilePurpose::ImageAttachment).is_none());
    for (extension, _) in crate::image_attachment::IMAGE_ATTACHMENT_TYPES {
        assert!(selected_paths(vec![PathBuf::from(format!("{root}demo.{extension}"))], FilePurpose::ImageAttachment).is_some());
    }
    assert!(selected_paths(vec![PathBuf::from(format!("{root}demo.txt"))], FilePurpose::TextReference).is_some());
    assert!(selected_paths(vec![PathBuf::from(format!("{root}bad\n.png"))], FilePurpose::ImageAttachment).is_none());
    assert!(selected_paths(vec![PathBuf::from(format!("{root}bad\u{202e}.png"))], FilePurpose::ImageAttachment).is_none());
}
#[test]
fn png_roundtrip_preserves_rgba_channels_alpha_and_full_dimensions() {
    // Actual ClipboardEntry::Image API is encoded PNG: never BGRA-swap it.
    let rgba = vec![255, 0, 0, 255, 0, 0, 255, 97, 1, 23, 45, 0, 0, 255, 0, 255];
    let original = clipboard_image::snapshot_rgba(2, 2, rgba).unwrap();
    let png = clipboard_image::encode_png(&original).unwrap();
    let decoded = clipboard_image::decode_png(&png).unwrap();
    assert_eq!((decoded.width, decoded.height, decoded.byte_len()), (2, 2, 16));
    // Fresh encoding is deterministic and carries exactly the original pixels.
    assert_eq!(clipboard_image::encode_png(&decoded).unwrap(), png);
    assert_eq!(image::load_from_memory_with_format(&png, image::ImageFormat::Png).unwrap().into_rgba8().into_raw(),
        vec![255, 0, 0, 255, 0, 0, 255, 97, 1, 23, 45, 0, 0, 255, 0, 255]);
}
#[test]
fn png_pixel_arithmetic_frames_and_complete_container_are_preserved() {
    assert_eq!(clipboard_image::pixel_budget(2000, 2000, 1).unwrap(), 16_000_000);
    assert_eq!(clipboard_image::pixel_budget(2001, 1, 1).unwrap(), 8004);
    assert_eq!(clipboard_image::pixel_budget(1, 2001, 1).unwrap(), 8004);
    for (w, h, f) in [(0, 1, 1), (1, 0, 1), (1, 1, 0), (1, 1, 2), (u32::MAX, u32::MAX, 1)] {
        assert!(clipboard_image::pixel_budget(w, h, f).is_err());
    }
    assert!(clipboard_image::snapshot_rgba(2, 2, vec![0; 15]).is_err());
    assert!(clipboard_image::decode_png(&[0; 16]).is_err());
    let snapshot = clipboard_image::snapshot_rgba(1, 1, vec![1, 2, 3, 255]).unwrap();
    let valid = clipboard_image::encode_png(&snapshot).unwrap();
    for end in [0, 8, valid.len() - 1, valid.len() - 12] {
        assert!(clipboard_image::decode_png(&valid[..end]).is_err());
    }
    let mut corrupt = valid.clone(); corrupt[29] ^= 1; // IHDR CRC
    assert!(clipboard_image::decode_png(&corrupt).is_err());
    let mut trailing = valid; trailing.push(0);
    assert!(clipboard_image::decode_png(&trailing).is_err());
}
#[test]
fn incompressible_png_above_old_output_limit_keeps_all_pixels() {
    let mut state = 0x1234_5678u32;
    let rgba = (0..16_000_000).map(|_| {
        state ^= state << 13; state ^= state >> 17; state ^= state << 5; state as u8
    }).collect();
    let snapshot = clipboard_image::snapshot_rgba(2000, 2000, rgba).unwrap();
    let png = clipboard_image::encode_png(&snapshot).unwrap();
    assert!(png.len() > 8 * 1024 * 1024);
    let decoded = clipboard_image::decode_png(&png).unwrap();
    assert_eq!((decoded.width, decoded.height, decoded.byte_len()), (2000, 2000, 16_000_000));
}
#[test]
fn png_derivation_drops_metadata_and_rejects_animation_before_pixels() {
    fn chunk(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut result = (payload.len() as u32).to_be_bytes().to_vec();
        result.extend_from_slice(kind); result.extend_from_slice(payload);
        let mut crc = !0u32;
        for byte in &result[4..] {
            crc ^= u32::from(*byte);
            for _ in 0..8 { crc = (crc >> 1) ^ (0xedb88320u32 & 0u32.wrapping_sub(crc & 1)); }
        }
        result.extend_from_slice(&(!crc).to_be_bytes()); result
    }
    let original = clipboard_image::snapshot_rgba(1, 1, vec![1, 2, 3, 255]).unwrap();
    let baseline = clipboard_image::encode_png(&original).unwrap();
    let mut annotated = baseline.clone();
    annotated.splice(33..33, chunk(b"tEXt", b"private\0source metadata"));
    let decoded = clipboard_image::decode_png(&annotated).unwrap();
    assert_eq!(clipboard_image::encode_png(&decoded).unwrap(), baseline);
    let mut animation = baseline;
    animation.splice(33..33, chunk(b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]));
    assert!(clipboard_image::decode_png(&animation).is_err());
}
#[test]
fn new_png_path_rejects_relative_non_png_controls_and_dot_aliases() {
    use std::path::Path;
    // Lexical checks only; no file is created.
    #[cfg(windows)]
    {
        for path in [r"out.png", r"D:out.png", r"\out.png", r"D:\x\..\out.png", r"D:\x\.\out.png", "D:/x/./out.png"] {
            assert!(clipboard_image::output_path(Path::new(path)).is_err(), "{path:?}");
        }
        for path in [r"D:\相册\新文件.PNG", r"\\server\share\新文件.png"] {
            assert!(clipboard_image::output_path(Path::new(path)).is_ok());
        }
    }
    #[cfg(unix)]
    {
        for path in ["out.png", "/out.jpg", "/x/../out.png", "/x/./out.png", "/bad\n.png", "/bad\u{202e}.png", "/"] {
            assert!(clipboard_image::output_path(Path::new(path)).is_err(), "{path:?}");
        }
        assert!(clipboard_image::output_path(Path::new("/user-chosen/新文件.PNG")).is_ok());
        use std::os::unix::ffi::OsStrExt;
        let invalid = std::ffi::OsStr::from_bytes(b"/bad\xff.png");
        assert!(clipboard_image::output_path(Path::new(invalid)).is_err());
    }
}
#[test]
fn path_aba_and_same_inode_content_changes_keep_the_original_stamp_authoritative() {
    use clipboard_image::FileStamp;
    let original = FileStamp { dev: 1, ino: 12, bytes: 100, links: 1, mode: 0o100600,
        modified: (10, 20), changed: (30, 40) };
    let renamed_replacement = FileStamp { ino: 13, ..original.clone() };
    assert!(!original.same_inode(&renamed_replacement));
    let alias = FileStamp { links: 2, ..original.clone() };
    assert!(original.same_inode(&alias)); assert_ne!(original, alias);
    let modified_then_restored = FileStamp { changed: (31, 40), ..original.clone() };
    assert!(original.same_inode(&modified_then_restored)); assert_ne!(original, modified_then_restored);
    assert_ne!(original, FileStamp { modified: (10, 21), ..original.clone() });
    assert_ne!(original, FileStamp { mode: 0o100644, ..original.clone() });
}
#[test]
fn unknown_image_close_latches_actual_pending_across_hide_owner_close_and_aba() {
    let tickets = Cell::new(0); let mut g = guard();
    let save = g.begin(&tickets).unwrap();
    let mut foreign = save.clone(); foreign.ticket += 1;
    g.mark_close_unknown(&foreign); assert!(!g.close_unknown);
    g.mark_close_unknown(&save); assert!(g.close_unknown);
    g.retire(); g.owner_closed(2); g.set_scope(scope(5)); g.set_scope(scope(4));
    assert!(!g.finish(&save)); assert_eq!(g.pending.as_ref(), Some(&save));
    assert!(g.begin(&tickets).is_none()); assert!(!g.arm(&save)); assert!(!g.consume(&save));
}
#[test]
fn saved_png_can_finish_after_adoption_retirement_without_emitting_an_attachment() {
    let tickets = Cell::new(0); let mut g = guard();
    let save = g.begin(&tickets).unwrap();
    g.set_scope(scope(5)); g.set_scope(scope(4));
    assert_eq!(g.pending.as_ref(), Some(&save));
    assert!(!g.finish(&save)); // actual save/close finished, original adoption retired
    assert!(g.pending.is_none()); assert!(!g.arm(&save));
    let next = g.begin(&tickets).unwrap(); assert!(g.finish(&next)); assert!(g.arm(&next));
    assert!(!g.consume(&save)); assert!(g.consume(&next)); assert!(!g.arm(&next));
}
