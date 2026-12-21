//! Decode on the authenticated transport thread. Send the local path to the terminal.
use super::{Action, Request};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{ImageFormat, ImageReader, Limits};
use std::io::Cursor;
use tempfile::TempPath;

const MAX_BYTES: usize = 1536 * 1024;
const MAX_SIDE: u32 = 2400;

fn save(encoded: &str) -> Result<TempPath> {
    ensure!(encoded.len() <= MAX_BYTES / 3 * 4, "Image is too large");
    let bytes = STANDARD.decode(encoded).context("Invalid image data")?;
    let mut reader = ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Jpeg);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(48 * 1024 * 1024);
    reader.limits(limits);
    reader
        .decode()
        .context("Expected a JPEG up to 2400 pixels per side")?;
    crate::input_images::temporary_jpeg(&bytes)
}

pub(super) fn prepare(request: &mut Request, retained: usize) -> Result<Vec<TempPath>> {
    if request.images.is_empty() {
        return Ok(Vec::new());
    }
    use crate::input_images::{MAX_ATTACHED, MAX_STORED};
    ensure!(
        request.images.len() <= MAX_ATTACHED,
        "Send up to {MAX_ATTACHED} images at once"
    );
    ensure!(retained + request.images.len() <= MAX_STORED, "Image storage is full. Restart desktop sharing after the agents finish reading the images.");
    let input = match &mut request.action {
        Action::Terminal { text, key, .. } if matches!(key.as_deref(), None | Some("enter")) => {
            text.get_or_insert_with(String::new)
        }
        Action::Message { body, .. } | Action::TeamMessage { body, .. } => body,
        Action::Launch {
            goal: Some(goal), ..
        } if !goal.trim().is_empty() => goal,
        _ => bail!("Images require terminal input, a message or a team goal"),
    };
    let mut files = Vec::new();
    for encoded in request.images.drain(..) {
        let file = save(&encoded)?;
        crate::input_images::append_path(input, &file);
        files.push(file);
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn jpeg(width: u32) -> String {
        let mut buf = Cursor::new(Vec::new());
        image::RgbImage::new(width, 2)
            .write_to(&mut buf, ImageFormat::Jpeg)
            .unwrap();
        STANDARD.encode(buf.into_inner())
    }

    #[test]
    fn paths_live_only_as_long_as_the_session_and_do_not_press_enter() -> Result<()> {
        let mut request: Request = serde_json::from_value(json!({"op":"terminal","project":2,
            "name":"codex-1","text":"Inspect", "images":[jpeg(2), jpeg(4)]}))?;
        let files = prepare(&mut request, 0)?;
        let Action::Terminal {
            text: Some(text),
            key: None,
            ..
        } = request.action
        else {
            panic!()
        };
        assert_eq!(
            text,
            format!(
                "Inspect \"{}\" \"{}\"",
                files[0].display(),
                files[1].display()
            )
        );
        let path = files[0].to_path_buf();
        assert_eq!(std::fs::read(&path)?, STANDARD.decode(jpeg(2))?);
        drop(files);
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn rejects_unsupported_commands_malformed_and_oversized_images() -> Result<()> {
        let message = |images: Vec<String>| {
            serde_json::from_value::<Request>(json!({
                "op":"message","project":1,"name":"worker","body":"Review", "images":images
            }))
        };
        for images in [
            vec![jpeg(2401)],
            vec![jpeg(2); crate::input_images::MAX_ATTACHED + 1],
            vec!["bad".into()],
            vec![STANDARD.encode("text")],
        ] {
            assert!(prepare(&mut message(images)?, 0).is_err());
        }
        assert!(prepare(&mut message(vec![jpeg(2); 20])?, 0).is_ok());
        let stored = crate::input_images::MAX_STORED;
        assert!(prepare(&mut message(vec![jpeg(2)])?, stored).is_err());
        let mut other =
            serde_json::from_value(json!({"op":"select","project":1,"images":[jpeg(2)]}))?;
        assert!(prepare(&mut other, 0).is_err());
        Ok(())
    }
}
