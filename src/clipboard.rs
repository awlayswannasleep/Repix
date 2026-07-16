// SPDX-License-Identifier: GPL-3.0-or-later
use image::RgbaImage;

/// Grabs an image from the system clipboard, if one is present.
pub fn get_clipboard_image() -> Result<RgbaImage, String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    let data = cb
        .get_image()
        .map_err(|_| "No image in clipboard".to_string())?;

    let (w, h) = (data.width as u32, data.height as u32);
    RgbaImage::from_raw(w, h, data.bytes.into_owned())
        .ok_or_else(|| "Clipboard image has unexpected size".to_string())
}
