//! Bounded local image import. Unsaved selections only live in memory.
use std::{
    fs::{self, File, OpenOptions},
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
};

use image::{ImageFormat, ImageReader};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_EDGE: u32 = 4096;

pub(super) struct Artwork {
    pub name: String,
    pub preview: Image,
    pub cover_uri: String,
    bytes: Vec<u8>,
}

fn safe_frame(dir: &Path, filename: &str) -> Option<PathBuf> {
    if filename.is_empty() || filename.starts_with('.') || filename.contains(['\\', '/', ':']) {
        return None;
    }
    let location = dir.join(filename);
    if fs::symlink_metadata(&location).is_ok_and(|m| m.is_symlink()) {
        return None;
    }
    Some(location)
}

pub(super) fn preview(dir: &Path, filename: &str) -> Option<Artwork> {
    safe_frame(dir, filename).and_then(|path| Artwork::load(&path).ok())
}

impl Artwork {
    pub fn load(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("无法打开图片（{e}）"))?;
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("图片读取失败（{e}）"))?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err("请选择不超过 8 MB 的图片".into());
        }
        let format = image::guess_format(&bytes).map_err(|_| "图片格式无法识别")?;
        let extension = match format {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg => "jpg",
            ImageFormat::WebP => "webp",
            _ => return Err("请选择 PNG、JPEG 或 WebP 图片".into()),
        };
        let (width, height) = ImageReader::with_format(Cursor::new(&bytes), format)
            .into_dimensions()
            .map_err(|_| "无法解析图片尺寸")?;
        if width == 0 || height == 0 || width > MAX_EDGE || height > MAX_EDGE {
            return Err("请选择宽高均不超过 4096 像素的图片".into());
        }
        let decoded =
            image::load_from_memory_with_format(&bytes, format).map_err(|_| "图片已损坏")?;
        let cover_uri =
            zhouzhou_domain::walkman_svg::encode_cover(&decoded).ok_or("无法处理唱片封面")?;
        let thumbnail = decoded.thumbnail(192, 192).into_rgba8();
        let preview = Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
            thumbnail.as_raw(),
            thumbnail.width(),
            thumbnail.height(),
        ));
        let name = format!(
            "art_{}_{}.{extension}",
            crate::unix_time_ms(),
            std::process::id()
        );
        Ok(Self {
            name,
            preview,
            cover_uri,
            bytes,
        })
    }

    pub fn store(&self, dir: &Path) -> Result<(), String> {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let path = dir.join(&self.name);
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => file,
            Err(e)
                if e.kind() == std::io::ErrorKind::AlreadyExists
                    && fs::read(&path).ok().as_deref() == Some(self.bytes.as_slice()) =>
            {
                return Ok(())
            }
            Err(e) => return Err(format!("无法创建唱片图片（{e}）")),
        };
        if let Err(error) = file.write_all(&self.bytes).and_then(|()| file.sync_all()) {
            drop(file);
            let _ = fs::remove_file(path);
            return Err(format!("图片保存失败（{error}）"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_access_outside_frames() {
        for name in [
            "..",
            "../file.png",
            "..\\file.png",
            r"C:\art.png",
            "image.png:secret",
            "",
        ] {
            assert!(safe_frame(Path::new("frames"), name).is_none());
        }
        assert_eq!(
            safe_frame(Path::new("frames"), "图片.png"),
            Some(PathBuf::from("frames").join("图片.png"))
        );
    }

    #[test]
    fn read_and_save_an_actual_png_preserving_bytes() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/deco/note.png");
        let dir = std::env::temp_dir().join(format!(
            "zhouzhou-art-{}-{}",
            std::process::id(),
            crate::unix_time_ms()
        ));
        let item = Artwork::load(&source).unwrap();
        assert!(!dir.exists());
        assert!(item.preview.size().width <= 192);
        assert_eq!(
            Some(&item.cover_uri),
            zhouzhou_domain::walkman_svg::cover_uri(&item.bytes).as_ref()
        );
        item.store(&dir).unwrap();
        item.store(&dir).unwrap();
        let saved = dir.join(item.name);
        assert_eq!(fs::read(&saved).unwrap(), fs::read(source).unwrap());
        fs::remove_file(saved).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
