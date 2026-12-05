//! Grabbing the screen on macOS.

/// One display's frozen screenshot, straight-alpha RGBA8 at physical resolution.
pub struct Captured {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Capture each display in `display_ids` (CGDirectDisplayID values), in the same order.
#[cfg(target_os = "macos")]
pub fn capture(display_ids: &[u32]) -> Result<Vec<Captured>, String> {
    imp::capture(display_ids)
}

/// Capture each display in `display_ids` (CGDirectDisplayID values), in the same order.
#[cfg(not(target_os = "macos"))]
pub fn capture(_display_ids: &[u32]) -> Result<Vec<Captured>, String> {
    Err("screen capture is only implemented on macOS".into())
}

/// Index into `display_ids` of the display under the mouse pointer (0 when unknown).
#[cfg(target_os = "macos")]
pub fn pointer_display_index(display_ids: &[u32]) -> usize {
    imp::pointer_display_index(display_ids)
}

/// Index into `display_ids` of the display under the mouse pointer (0 when unknown).
#[cfg(not(target_os = "macos"))]
pub fn pointer_display_index(_display_ids: &[u32]) -> usize {
    0
}

/// Whether the process may record the screen (Screen Recording permission).
#[cfg(target_os = "macos")]
pub fn has_permission() -> bool {
    imp::has_permission()
}

/// Whether the process may record the screen (Screen Recording permission).
#[cfg(not(target_os = "macos"))]
pub fn has_permission() -> bool {
    true
}

/// Ask macOS for Screen Recording permission (shows the system prompt once).
#[cfg(target_os = "macos")]
pub fn request_permission() {
    imp::request_permission()
}

/// Ask macOS for Screen Recording permission (shows the system prompt once).
#[cfg(not(target_os = "macos"))]
pub fn request_permission() {}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::c_void;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::Captured;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGSize {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }

    impl CGRect {
        fn contains(&self, p: CGPoint) -> bool {
            p.x >= self.origin.x
                && p.y >= self.origin.y
                && p.x < self.origin.x + self.size.width
                && p.y < self.origin.y + self.size.height
        }
    }

    type CGDirectDisplayID = u32;
    type CGError = i32;
    type CGEventRef = *mut c_void;
    type CFTypeRef = *const c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGGetActiveDisplayList(
            max_displays: u32,
            displays: *mut CGDirectDisplayID,
            count: *mut u32,
        ) -> CGError;
        fn CGMainDisplayID() -> CGDirectDisplayID;
        fn CGDisplayBounds(display: CGDirectDisplayID) -> CGRect;
        fn CGEventCreate(source: *const c_void) -> CGEventRef;
        fn CGEventGetLocation(event: CGEventRef) -> CGPoint;
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: CFTypeRef);
    }

    pub(super) fn capture(display_ids: &[u32]) -> Result<Vec<Captured>, String> {
        let active = active_displays();
        if active.is_empty() {
            return Err("CGGetActiveDisplayList returned no displays".into());
        }
        let dir = TempDir::new()?;
        // One file per active display, so the file order matches the CG display order.
        let files: Vec<PathBuf> = (0..active.len()).map(|i| dir.path().join(format!("d{i}.png"))).collect();
        let status = Command::new("/usr/sbin/screencapture")
            .args(["-x", "-t", "png"])
            .args(&files)
            .status()
            .map_err(|e| format!("screencapture: {e}"))?;
        if !status.success() {
            return Err(format!("screencapture exited with {status}"));
        }
        // SAFETY: pure query, no arguments, no side effects. The main display is always active.
        let main = unsafe { CGMainDisplayID() };
        let main_file = active.iter().position(|&id| id == main).unwrap_or(0);
        let mut shots = Vec::with_capacity(display_ids.len());
        for &id in display_ids {
            let index = active.iter().position(|&a| a == id).unwrap_or(main_file);
            shots.push(decode_png(&files[index])?);
        }
        Ok(shots)
    }

    fn active_displays() -> Vec<u32> {
        let mut count = 0u32;
        // SAFETY: a null list with max 0 only writes the display count into `count`.
        let err = unsafe { CGGetActiveDisplayList(0, std::ptr::null_mut(), &mut count) };
        if err != 0 {
            return Vec::new();
        }
        let mut ids = vec![0u32; count as usize];
        let mut written = count;
        // SAFETY: `ids` holds room for `count` ids; CG writes at most `count`.
        let err = unsafe { CGGetActiveDisplayList(count, ids.as_mut_ptr(), &mut written) };
        if err != 0 {
            return Vec::new();
        }
        ids.truncate(written as usize);
        ids
    }

    pub(super) fn pointer_display_index(display_ids: &[u32]) -> usize {
        // SAFETY: a null source creates an event from the current input state; unlike real
        // events it still needs CFRelease, done below.
        let event = unsafe { CGEventCreate(std::ptr::null()) };
        if event.is_null() {
            return 0;
        }
        // SAFETY: `event` is a live CGEventRef for the duration of this call.
        let point = unsafe { CGEventGetLocation(event) };
        // SAFETY: the event was created by us and is released exactly once here.
        unsafe { CFRelease(event as CFTypeRef) };
        // SAFETY: pure query for a valid display id.
        let main = unsafe { CGMainDisplayID() };
        display_ids
            .iter()
            .position(|&id| {
                let id = if id == 0 { main } else { id };
                // SAFETY: pure query; an unknown id yields a zero rect, which matches nothing.
                unsafe { CGDisplayBounds(id) }.contains(point)
            })
            .unwrap_or(0)
    }

    pub(super) fn has_permission() -> bool {
        // SAFETY: pure query.
        unsafe { CGPreflightScreenCaptureAccess() }
    }

    pub(super) fn request_permission() {
        // SAFETY: pure query; the system may show its own prompt.
        unsafe {
            CGRequestScreenCaptureAccess();
        }
    }

    /// Temp dir removed on drop, including on the error paths above.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Result<Self, String> {
            let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            let path = std::env::temp_dir().join(format!("stamp-capture-{}-{nanos}", std::process::id()));
            fs::create_dir_all(&path).map_err(|e| format!("temp dir {}: {e}", path.display()))?;
            Ok(Self(path))
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn decode_png(path: &Path) -> Result<Captured, String> {
        let bytes = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().map_err(|e| format!("png {}: {e}", path.display()))?;
        let icc = reader.info().icc_profile.as_ref().map(|p| p.to_vec());
        let mut buf = vec![0; reader.output_buffer_size()];
        let frame = reader.next_frame(&mut buf).map_err(|e| format!("png {}: {e}", path.display()))?;
        let mut rgba = to_rgba(&buf[..frame.buffer_size()], frame.width, frame.height, frame.color_type)?;
        if let Some(icc) = icc {
            to_srgb(&icc, &mut rgba);
        }
        Ok(Captured { width: frame.width, height: frame.height, rgba })
    }

    /// screencapture tags each PNG with its display's ICC profile. Rune draws pixels as sRGB and
    /// the exported PNG is untagged (read as sRGB), so convert once here; otherwise the frozen
    /// screen and the export drift from what the display showed.
    fn to_srgb(icc: &[u8], rgba: &mut [u8]) {
        use moxcms::{ColorProfile, DataColorSpace, Layout, RenderingIntent, TransformOptions};
        let Ok(profile) = ColorProfile::new_from_slice(icc) else { return };
        if profile.color_space != DataColorSpace::Rgb {
            return;
        }
        let options = TransformOptions { rendering_intent: RenderingIntent::RelativeColorimetric, ..TransformOptions::default() };
        let Ok(transform) = profile.create_transform_8bit(Layout::Rgba, &ColorProfile::new_srgb(), Layout::Rgba, options) else {
            return;
        };
        let mut out = vec![0u8; rgba.len()];
        if transform.transform(rgba, &mut out).is_ok() {
            rgba.copy_from_slice(&out);
        }
    }

    /// Straight-alpha RGBA8 from the 8-bit formats the decoder can output after EXPAND.
    fn to_rgba(src: &[u8], width: u32, height: u32, color: png::ColorType) -> Result<Vec<u8>, String> {
        let pixels = width as usize * height as usize;
        let mut out = Vec::with_capacity(pixels * 4);
        match color {
            png::ColorType::Rgba => out.extend_from_slice(src),
            png::ColorType::Rgb => {
                for px in src.chunks_exact(3) {
                    out.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
            }
            png::ColorType::Grayscale => {
                for &g in src {
                    out.extend_from_slice(&[g, g, g, 255]);
                }
            }
            png::ColorType::GrayscaleAlpha => {
                for px in src.chunks_exact(2) {
                    out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
                }
            }
            png::ColorType::Indexed => return Err("indexed PNG was not expanded".into()),
        }
        if out.len() != pixels * 4 {
            return Err(format!("png: expected {} bytes, decoded {}", pixels * 4, out.len()));
        }
        Ok(out)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn rgb_becomes_opaque_rgba() {
            let rgba = to_rgba(&[1, 2, 3, 4, 5, 6], 2, 1, png::ColorType::Rgb).unwrap();
            assert_eq!(rgba, [1, 2, 3, 255, 4, 5, 6, 255]);
        }

        #[test]
        fn gray_is_replicated() {
            let rgba = to_rgba(&[7, 9], 2, 1, png::ColorType::Grayscale).unwrap();
            assert_eq!(rgba, [7, 7, 7, 255, 9, 9, 9, 255]);
        }

        #[test]
        fn gray_alpha_keeps_alpha() {
            let rgba = to_rgba(&[10, 20], 1, 1, png::ColorType::GrayscaleAlpha).unwrap();
            assert_eq!(rgba, [10, 10, 10, 20]);
        }

        #[test]
        fn short_buffer_is_an_error() {
            assert!(to_rgba(&[1, 2, 3], 2, 1, png::ColorType::Rgb).is_err());
        }

        #[test]
        fn decodes_rgb_png_to_rgba() {
            let dir = TempDir::new().unwrap();
            let path = dir.path().join("rgb.png");
            {
                let file = fs::File::create(&path).unwrap();
                let mut enc = png::Encoder::new(file, 2, 1);
                enc.set_color(png::ColorType::Rgb);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header().unwrap().write_image_data(&[1, 2, 3, 4, 5, 6]).unwrap();
            }
            let shot = decode_png(&path).unwrap();
            assert_eq!((shot.width, shot.height), (2, 1));
            assert_eq!(shot.rgba, [1, 2, 3, 255, 4, 5, 6, 255]);
        }

        #[test]
        fn bounds_contains_negative_origins() {
            let rect = CGRect {
                origin: CGPoint { x: -100.0, y: 0.0 },
                size: CGSize { width: 100.0, height: 50.0 },
            };
            assert!(rect.contains(CGPoint { x: -100.0, y: 0.0 }));
            assert!(rect.contains(CGPoint { x: -1.0, y: 49.9 }));
            assert!(!rect.contains(CGPoint { x: 0.0, y: 0.0 }));
            assert!(!rect.contains(CGPoint { x: -50.0, y: 50.0 }));
        }

        /// Needs Screen Recording permission for the terminal; otherwise it fails honestly.
        #[test]
        #[ignore]
        fn captures_main_display() {
            // SAFETY: pure query.
            let main = unsafe { CGMainDisplayID() };
            let shots = capture(&[main]).expect("capture failed (permission?)");
            assert_eq!(shots.len(), 1);
            let shot = &shots[0];
            assert!(shot.width > 0 && shot.height > 0, "empty capture");
            assert_eq!(shot.rgba.len(), shot.width as usize * shot.height as usize * 4);
        }
    }
}
