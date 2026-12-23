// region screenshots, GDI freezes the desktop since the snipping tool hands nothing over

use std::os::raw::c_void;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN,
};

use crate::{settings, util};

/// A frozen desktop: BGRA, top-down, `w * h` pixels
pub struct Frame {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u8>,
}

/// What the island hears about a capture, dimensions only, the pixels go to disk
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnipInfo {
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

impl SnipInfo {
    /// Nothing captured, the front end reads `width == 0`
    pub const CANCELLED: SnipInfo = SnipInfo {
        width: 0,
        height: 0,
        bytes: 0,
    };
}

/// The frozen desktop while the overlay is up, and the last PNG until it is asked for
#[derive(Default)]
pub struct Snip {
    frame: Mutex<Option<Frame>>,
    pending: Mutex<Option<PathBuf>>,
}

impl Snip {
    pub fn take(&self) -> Option<PathBuf> {
        self.pending.lock().ok().and_then(|mut p| p.take())
    }

    /// Clears the waiting picture, the file too unless it is a pin's own crop
    pub fn drop_pending(&self) -> bool {
        let Some(path) = self.pending.lock().ok().and_then(|mut p| p.take()) else {
            return false;
        };
        let ours = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("snip.png"));
        if ours {
            let _ = std::fs::remove_file(&path);
        }
        true
    }

    /// Hands a picture written elsewhere to the chat, a pin asks about its own crop this way
    pub fn park(&self, path: PathBuf) {
        if let Ok(mut slot) = self.pending.lock() {
            *slot = Some(path);
        }
    }

    /// Drops a frozen frame that will never be used
    pub fn discard_frame(&self) {
        if let Ok(mut slot) = self.frame.lock() {
            *slot = None;
        }
    }
}

/// Physical bounds of the whole virtual desktop, in BitBlt coordinates
pub fn desktop_bounds() -> (i32, i32, i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

/// Copies the desktop into memory, ready to be cropped
pub fn grab(owner: &Snip) -> Result<(), String> {
    let (vx, vy, w, h) = desktop_bounds();
    if w <= 0 || h <= 0 {
        return Err("Windows reported an empty desktop".into());
    }
    let mut px = vec![0u8; (w as usize) * (h as usize) * 4];

    unsafe {
        let screen = GetDC(Some(HWND::default()));
        if screen.is_invalid() {
            return Err("could not read the screen".into());
        }
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, HGDIOBJ(bmp.0));
        // the whole virtual desktop, not just the primary monitor
        let copied = BitBlt(mem, 0, 0, w, h, Some(screen), vx, vy, SRCCOPY);

        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                // negative height asks for top-down rows, the order the crop walks
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let rows = GetDIBits(
            mem,
            bmp,
            0,
            h as u32,
            Some(px.as_mut_ptr() as *mut c_void),
            &mut info,
            DIB_RGB_COLORS,
        );

        let _ = SelectObject(mem, old);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(mem);
        let _ = ReleaseDC(Some(HWND::default()), screen);

        copied.map_err(|e| format!("could not copy the screen: {e}"))?;
        if rows != h {
            return Err(format!("the screen came back in {rows} rows, expected {h}"));
        }
    }

    if let Ok(mut slot) = owner.frame.lock() {
        *slot = Some(Frame { w, h, px });
    }
    Ok(())
}

/// Width and height out of a PNG's IHDR chunk, None for anything else
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    (w > 0 && h > 0).then_some((w, h))
}

/// A screenshot pasted with Ctrl+V: PNG bytes saved where a snip waits for the chat
pub fn store_pasted(owner: &Snip, bytes: &[u8]) -> Result<SnipInfo, String> {
    let (width, height) =
        png_size(bytes).ok_or_else(|| "that clipboard image could not be read".to_string())?;
    let dir = settings::local_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let path = dir.join("snip.png");
    std::fs::write(&path, bytes).map_err(|e| format!("could not save the screenshot: {e}"))?;
    if let Ok(mut slot) = owner.pending.lock() {
        *slot = Some(path);
    }
    Ok(SnipInfo {
        width,
        height,
        bytes: bytes.len() as u64,
    })
}

/// Crops the frozen frame to a PNG, the rect in physical pixels from the origin
pub fn finish(owner: &Snip, x: i32, y: i32, w: i32, h: i32) -> Result<SnipInfo, String> {
    let (info, path) = crop_into(owner, x, y, w, h, "snip.png")?;
    if let Ok(mut slot) = owner.pending.lock() {
        *slot = Some(path);
    }
    Ok(info)
}

/// The pin's own crop, written to its file and returned, never the next turn's image
pub fn finish_pin(
    owner: &Snip,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    index: usize,
) -> Result<(SnipInfo, PathBuf), String> {
    crop_into(owner, x, y, w, h, &format!("pin-{}.png", index + 1))
}

fn crop_into(
    owner: &Snip,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    name: &str,
) -> Result<(SnipInfo, PathBuf), String> {
    let frame = owner
        .frame
        .lock()
        .ok()
        .and_then(|mut slot| slot.take())
        .ok_or_else(|| "there is no screenshot to crop".to_string())?;

    if w < 4 || h < 4 {
        return Err("that selection was too small".into());
    }
    // a drag can end outside the frame
    let x = x.clamp(0, frame.w - 1);
    let y = y.clamp(0, frame.h - 1);
    let w = w.min(frame.w - x);
    let h = h.min(frame.h - y);

    let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for row in 0..h {
        let start = (((y + row) as usize) * (frame.w as usize) + x as usize) * 4;
        let src = &frame.px[start..start + (w as usize) * 4];
        for pixel in src.chunks_exact(4) {
            // GDI gives BGRA, PNG wants RGBA
            rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
        }
    }

    let bytes = encode_png(w as u32, h as u32, &rgba)?;
    let dir = settings::local_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let path = dir.join(name);
    std::fs::write(&path, &bytes).map_err(|e| format!("could not save the screenshot: {e}"))?;

    Ok((
        SnipInfo {
            width: w as u32,
            height: h as u32,
            bytes: bytes.len() as u64,
        },
        path,
    ))
}

pub(crate) fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("could not encode the screenshot: {e}"))?;
        writer
            .write_image_data(rgba)
            .map_err(|e| format!("could not encode the screenshot: {e}"))?;
    }
    Ok(out)
}

/// The image as a data URL, for the chat request body
pub fn data_url(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("could not read the screenshot: {e}"))?;
    Ok(format!("data:image/png;base64,{}", util::base64_for(&bytes)))
}

#[cfg(test)]
mod tests {
    use super::{encode_png, png_size, SnipInfo};

    #[test]
    fn the_png_encoder_writes_a_png_signature() {
        let rgba = vec![255u8; 2 * 2 * 4];
        let png = encode_png(2, 2, &rgba).expect("encoding a 2x2 image");
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(png_size(&png), Some((2, 2)));
        assert_eq!(png_size(b"not a png at all, really"), None);
    }

    #[test]
    fn a_cancelled_snip_is_recognisable() {
        assert_eq!(SnipInfo::CANCELLED.width, 0);
    }
}
