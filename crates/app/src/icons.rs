//! Embed file type icons for Folder view. Use bundled icons for everything else.
use crate::theme;
use gpui_kit::assets::{icon_assets, Assets, IconName};
use gpui_kit::{AssetSource, SharedString};
use std::borrow::Cow;
use store_code_core::tree::FileKind;

icon_assets!(
    ExtraIcons,
    [
        FileCode,
        FileBraces,
        FileKey,
        FileCog,
        FileType,
        FileImage,
        Paperclip,
        FileLock,
        FileTerminal,
        Database,
        GitBranch,
        ListFilter,
        ArrowDownWideNarrow,
        Pencil,
        Settings,
        SlidersHorizontal,
        Undo2,
        Redo2,
        CloudCheck,
        CloudUpload
    ]
);

/// Check embedded icons first.
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

/// Match the icon and color to the file type.
pub fn file_icon(kind: FileKind) -> (IconName, u32) {
    match kind {
        FileKind::Rust => (IconName::FileCode, 0xdea584),
        FileKind::JavaScript => (IconName::FileCode, 0xe8d44d),
        FileKind::TypeScript => (IconName::FileCode, 0x3b8eea),
        FileKind::React => (IconName::FileCode, 0x61dafb),
        FileKind::Python => (IconName::FileCode, 0x4b8bbe),
        FileKind::Json => (IconName::FileBraces, 0xcbcb41),
        FileKind::Markdown => (IconName::FileText, 0x519aba),
        FileKind::Env => (IconName::FileKey, 0xe6b450),
        FileKind::Config => (IconName::FileCog, 0x8a9aa8),
        FileKind::Style => (IconName::FileType, 0xa074c4),
        FileKind::Html => (IconName::FileCode, 0xe37933),
        FileKind::Image => (IconName::FileImage, 0xa074c4),
        FileKind::Lock => (IconName::FileLock, theme::TEXT_FAINT),
        FileKind::Git => (IconName::GitBranch, 0xf14e32),
        FileKind::Shell => (IconName::FileTerminal, 0x89e051),
        FileKind::Sql => (IconName::Database, 0xe38c00),
        FileKind::Text => (IconName::FileText, theme::TEXT_MUTED),
        FileKind::Other => (IconName::File, theme::TEXT_MUTED),
    }
}

/// Load an icon missing from the component set.
pub fn extra(name: IconName) -> gpui_kit::component::Icon {
    gpui_kit::component::Icon::new(name)
}

/// Use our pencil icon for edits.
pub fn pencil() -> gpui_kit::component::Icon {
    extra(IconName::Pencil)
}

/// Pick the open or closed folder icon.
pub fn folder_icon(open: bool) -> IconName {
    if open {
        IconName::FolderOpen
    } else {
        IconName::Folder
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_the_tree_uses_is_bundled() {
        let kinds = [
            FileKind::Rust,
            FileKind::JavaScript,
            FileKind::TypeScript,
            FileKind::React,
            FileKind::Python,
            FileKind::Json,
            FileKind::Markdown,
            FileKind::Env,
            FileKind::Config,
            FileKind::Style,
            FileKind::Html,
            FileKind::Image,
            FileKind::Lock,
            FileKind::Git,
            FileKind::Shell,
            FileKind::Sql,
            FileKind::Text,
            FileKind::Other,
        ];
        let icons = kinds
            .into_iter()
            .map(|k| file_icon(k).0)
            .chain([folder_icon(true), folder_icon(false)])
            .chain([
                IconName::ListFilter,
                IconName::ArrowDownWideNarrow,
                IconName::Undo2,
                IconName::Redo2,
                IconName::CloudCheck,
                IconName::CloudUpload,
            ]);
        for icon in icons {
            let path = gpui_kit::assets::IconNamed::path(icon);
            assert!(
                AppAssets.load(&path).unwrap().is_some(),
                "missing icon asset {path}"
            );
        }
    }
}
