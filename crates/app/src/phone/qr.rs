//! Render locally. Never save or upload the pairing code.
use anyhow::Result;
use qrcode::{Color, QrCode};

pub fn png(code: &str) -> Result<Vec<u8>> {
    let qr = QrCode::new(code)?;
    let width = qr.width();
    // Leave four modules clear on each side at eight pixels per module.
    let side = (width + 8) * 8;
    let mut pixels = vec![255; side * side];
    for (i, cell) in qr.into_colors().into_iter().enumerate() {
        if cell == Color::Dark {
            let x = (i % width + 4) * 8;
            let y = (i / width + 4) * 8;
            for row in y..y + 8 {
                pixels[row * side + x..row * side + x + 8].fill(0);
            }
        }
    }
    let mut encoded = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut encoded, side as u32, side as u32);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&pixels)?;
    }
    Ok(encoded)
}
