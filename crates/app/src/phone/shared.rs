//! Send the phone a smaller copy of an image an agent named in a message,
//! or a video in parts. Runs on the transport thread. The phone never
//! chooses the path.
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{codecs::jpeg::JpegEncoder, ImageReader, Limits};
use serde_json::{json, Value};
use std::{
    io::{Read, Seek, SeekFrom},
    path::Path,
};

const MAX_FILE: u64 = 40 * 1024 * 1024;
/// Long side of the copy sent to the phone.
const PHONE_SIDE: u32 = 1600;
const MAX_REPLY: usize = 4 * 1024 * 1024;
/// Largest video the phone can download.
const MAX_VIDEO: u64 = 500 * 1024 * 1024;
/// Bytes per part. Base64 keeps each reply well under the response limit.
pub(super) const VIDEO_PART: usize = 6 * 1024 * 1024;

/// One part of a video, from `offset`. `total` tells the phone when it has all of it.
pub(super) fn video_part(path: &Path, offset: u64) -> Result<Value> {
    use store_code_agents::shared_images::{kind, Kind};
    ensure!(
        kind(&path.to_string_lossy()) == Some(Kind::Video),
        "Only videos can be played"
    );
    let mut file = std::fs::File::open(path).context("The video is gone from the computer")?;
    let meta = file.metadata()?;
    ensure!(meta.is_file(), "The video is gone from the computer");
    let total = meta.len();
    ensure!(
        total <= MAX_VIDEO,
        "Open videos over 500 MB on the computer"
    );
    ensure!(offset <= total, "This part is past the end of the video");
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::with_capacity(VIDEO_PART.min((total - offset) as usize));
    file.take(VIDEO_PART as u64).read_to_end(&mut bytes)?;
    Ok(json!({"data":STANDARD.encode(&bytes),"offset":offset,"total":total}))
}

pub(super) fn load(path: &Path) -> Result<Value> {
    ensure!(
        crate::pictures::raster(&path.to_string_lossy()),
        "Only images can be shown"
    );
    let file = std::fs::File::open(path).context("The image is gone from the computer")?;
    ensure!(
        file.metadata()?.is_file(),
        "The image is gone from the computer"
    );
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_FILE,
        "Open images over 40 MB on the computer"
    );
    encode(&bytes)
}

fn encode(bytes: &[u8]) -> Result<Value> {
    let mut reader = ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(192 * 1024 * 1024);
    reader.limits(limits);
    let mut image = reader
        .decode()
        .context("This image format can't be shown")?;
    let (width, height) = (image.width(), image.height());
    if width.max(height) > PHONE_SIDE {
        image = image.thumbnail(PHONE_SIDE, PHONE_SIDE);
    }
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 85).encode_image(&image.to_rgb8())?;
    ensure!(jpeg.len() <= MAX_REPLY, "Open this image on the computer");
    Ok(json!({"image":STANDARD.encode(jpeg),"width":width,"height":height}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(width, height)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn large_screenshots_shrink_but_report_their_size() -> Result<()> {
        let value = encode(&png(3200, 800))?;
        assert_eq!(
            (value["width"].as_u64(), value["height"].as_u64()),
            (Some(3200), Some(800))
        );
        let jpeg = STANDARD.decode(value["image"].as_str().context("image")?)?;
        let copy = image::load_from_memory(&jpeg)?;
        assert_eq!((copy.width(), copy.height()), (PHONE_SIDE, 400));
        Ok(())
    }

    #[test]
    fn phone_asks_by_message_and_position_not_path() -> Result<()> {
        let request: super::super::Request =
            serde_json::from_value(json!({"op":"messageImage","project":1,"id":42,"index":1}))?;
        assert!(matches!(
            request.action,
            super::super::Action::MessageImage { id: 42, index: 1 }
        ));
        let path = serde_json::from_value::<super::super::Request>(
            json!({"op":"messageImage","project":1,"id":42,"index":1,"path":"C:\\a.png"}),
        );
        assert!(path.is_err(), "A path must not be accepted");
        Ok(())
    }

    #[test]
    fn videos_arrive_in_parts_until_the_end() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let clip = dir.path().join("run.mp4");
        let bytes: Vec<u8> = (0..VIDEO_PART + 10).map(|i| (i % 251) as u8).collect();
        std::fs::write(&clip, &bytes)?;
        let first = video_part(&clip, 0)?;
        let data = STANDARD.decode(first["data"].as_str().context("data")?)?;
        assert_eq!(data.len(), VIDEO_PART);
        assert_eq!(first["total"].as_u64(), Some(bytes.len() as u64));
        let last = video_part(&clip, VIDEO_PART as u64)?;
        let tail = STANDARD.decode(last["data"].as_str().context("data")?)?;
        assert_eq!(tail, bytes[VIDEO_PART..]);
        assert!(video_part(&clip, bytes.len() as u64 + 1).is_err());
        let text = dir.path().join("notes.txt");
        std::fs::write(&text, "hello")?;
        assert!(video_part(&text, 0).is_err());
        let request: super::super::Request = serde_json::from_value(
            json!({"op":"messageVideo","project":1,"id":7,"index":0,"offset":12}),
        )?;
        assert!(matches!(
            request.action,
            super::super::Action::MessageVideo {
                id: 7,
                index: 0,
                offset: 12
            }
        ));
        Ok(())
    }

    #[test]
    fn only_existing_images_load() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let text = dir.path().join("notes.txt");
        std::fs::write(&text, "hello")?;
        assert!(load(&text).is_err());
        assert!(load(&dir.path().join("missing.png")).is_err());
        let shot = dir.path().join("shot.png");
        std::fs::write(&shot, png(10, 10))?;
        assert!(load(&shot)?["image"].is_string());
        Ok(())
    }
}
