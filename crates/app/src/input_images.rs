//! Keep temporary image copies private and outside the checkout.
//! Send quoted, generated paths to terminals and agent inboxes.
use anyhow::{ensure, Context, Result};
use gpui_kit::{ClipboardEntry, ClipboardItem, Image, ImageFormat};
use image::{codecs::jpeg::JpegEncoder, ImageReader, Limits};
use std::{
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use tempfile::TempPath;

/// Most images one message can carry, from the computer or the phone.
pub const MAX_ATTACHED: usize = 20;
/// Most sent images kept on disk while agents read them.
pub const MAX_STORED: usize = 256;

pub fn temporary_jpeg(bytes: &[u8]) -> Result<TempPath> {
    let mut file = tempfile::Builder::new()
        .prefix("store-code-")
        .suffix(".jpg")
        .tempfile()?;
    let path = file
        .path()
        .to_str()
        .context("Temporary path must be valid Unicode")?;
    ensure!(
        !path.contains(['"', '$', '`', '%', '!']) && !path.chars().any(char::is_control),
        "Use a temporary directory without shell expansions"
    );
    file.write_all(bytes)?;
    Ok(file.into_temp_path())
}

pub fn append_path(input: &mut String, path: &Path) {
    if !input.is_empty() && !input.ends_with(char::is_whitespace) {
        input.push(' ');
    }
    input.push('"');
    input.push_str(&path.to_string_lossy());
    input.push('"');
}

pub struct Attachment {
    pub file: TempPath,
    pub preview: Arc<Image>,
}

pub enum Source {
    Files(Vec<PathBuf>),
    Clipboard(Vec<u8>),
}

impl Source {
    pub fn clipboard(item: ClipboardItem) -> Option<Self> {
        item.into_entries().find_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(Self::Clipboard(image.bytes)),
            ClipboardEntry::ExternalPaths(paths)
                if !paths.paths().is_empty()
                    && paths
                        .paths()
                        .iter()
                        .all(|p| crate::pictures::raster(&p.to_string_lossy())) =>
            {
                Some(Self::Files(paths.paths().to_vec()))
            }
            _ => None,
        })
    }

    pub fn prepare(self) -> Result<Vec<Attachment>> {
        const MAX: usize = 40 * 1024 * 1024;
        let prepare = |bytes: Vec<u8>| -> Result<Attachment> {
            ensure!(bytes.len() <= MAX, "Choose an image under 40 MB");
            let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
            let mut limits = Limits::default();
            limits.max_image_width = Some(8192);
            limits.max_image_height = Some(8192);
            limits.max_alloc = Some(192 * 1024 * 1024);
            reader.limits(limits);
            let mut image = reader
                .decode()
                .context("Choose a supported image such as PNG or JPEG")?;
            let preview = image.thumbnail(96, 96);
            let mut png = Cursor::new(Vec::new());
            preview.write_to(&mut png, image::ImageFormat::Png)?;
            for side in [2400, 1600, 1024] {
                if image.width().max(image.height()) > side {
                    image = image.thumbnail(side, side);
                }
                let mut encoded = Vec::new();
                JpegEncoder::new_with_quality(&mut encoded, 90).encode_image(&image.to_rgb8())?;
                if encoded.len() <= 1536 * 1024 {
                    return Ok(Attachment {
                        file: temporary_jpeg(&encoded)?,
                        preview: Arc::new(Image::from_bytes(ImageFormat::Png, png.into_inner())),
                    });
                }
            }
            anyhow::bail!("Choose a smaller image")
        };
        match self {
            Self::Clipboard(bytes) => Ok(vec![prepare(bytes)?]),
            Self::Files(paths) => {
                ensure!(
                    (1..=MAX_ATTACHED).contains(&paths.len()),
                    "Select up to {MAX_ATTACHED} images"
                );
                paths
                    .into_iter()
                    .map(|path| {
                        ensure!(path.is_file(), "Choose a regular image file");
                        let mut bytes = Vec::new();
                        std::fs::File::open(path)?
                            .take((MAX + 1) as u64)
                            .read_to_end(&mut bytes)?;
                        prepare(bytes)
                    })
                    .collect()
            }
        }
    }
}

pub fn with_images(text: &str, files: &[Attachment]) -> String {
    let mut result = text.to_owned();
    for item in files {
        append_path(&mut result, &item.file);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copies_only_image_data_and_quotes_generated_paths() -> Result<()> {
        let mut png = Cursor::new(Vec::new());
        image::RgbImage::new(8, 8).write_to(&mut png, image::ImageFormat::Png)?;
        let dir = tempfile::tempdir()?;
        let original = dir.path().join("name with $ spaces.png");
        std::fs::write(&original, png.get_ref())?;
        let mut images = Source::Files(vec![original.clone()]).prepare()?;
        images.extend(Source::Clipboard(png.into_inner()).prepare()?);
        let message = with_images("Read", &images);
        assert_eq!(message.matches('"').count(), 4);
        assert!(!message.contains("name with"));
        let path = images[0].file.to_path_buf();
        assert_eq!(image::open(&path)?.width(), 8);
        drop(images);
        assert!(!path.exists() && original.exists());
        assert!(Source::Clipboard(b"bad".to_vec()).prepare().is_err());
        Ok(())
    }
}
