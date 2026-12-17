use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

pub const DATA_ROOT: &str = "data";
pub const POSTERS_DIR: &str = "posters";

/// 对应 Python `save_image(img, suffix)`。
///
/// - 使用 MD5 hex 前 8 位
/// - 实际文件：data/posters/<hash>.<suffix>
/// - 返回路径：posters/<hash>.<suffix>
///
/// 返回值始终使用 `/`，不受 Windows/Unix Path separator 影响。
pub fn save_image(img: &[u8], suffix: &str) -> Result<String, CacheImageError> {
    save_image_at(Path::new(DATA_ROOT), img, suffix)
}

pub fn save_image_at(
    data_root: impl AsRef<Path>,
    img: &[u8],
    suffix: &str,
) -> Result<String, CacheImageError> {
    validate_suffix(suffix)?;

    let digest = format!("{:x}", md5::compute(img));
    let short_hash = &digest[..8];

    let file_name = format!("{short_hash}.{suffix}");

    let poster_dir = data_root.as_ref().join(POSTERS_DIR);

    fs::create_dir_all(&poster_dir).map_err(CacheImageError::Io)?;

    let image_path = poster_dir.join(&file_name);

    fs::write(&image_path, img).map_err(CacheImageError::Io)?;

    Ok(format!("{POSTERS_DIR}/{file_name}"))
}

/// 对应 Python `load_image(img_path)`。
///
/// None 对应 Python falsy/None 路径时返回 None。
pub fn load_image(img_path: Option<&str>) -> Result<Option<Vec<u8>>, CacheImageError> {
    load_image_at(Path::new(DATA_ROOT), img_path)
}

pub fn load_image_at(
    data_root: impl AsRef<Path>,
    img_path: Option<&str>,
) -> Result<Option<Vec<u8>>, CacheImageError> {
    let Some(img_path) = img_path else {
        return Ok(None);
    };

    if img_path.is_empty() {
        return Ok(None);
    }

    let relative = Path::new(img_path);

    validate_relative_image_path(relative)?;

    let full_path = data_root.as_ref().join(relative);

    let bytes = fs::read(full_path).map_err(CacheImageError::Io)?;

    Ok(Some(bytes))
}

fn validate_suffix(suffix: &str) -> Result<(), CacheImageError> {
    if suffix.is_empty()
        || suffix.contains('/')
        || suffix.contains('\\')
        || suffix == "."
        || suffix == ".."
    {
        return Err(CacheImageError::InvalidSuffix(suffix.to_owned()));
    }

    Ok(())
}

fn validate_relative_image_path(path: &Path) -> Result<(), CacheImageError> {
    if path.is_absolute() {
        return Err(CacheImageError::InvalidImagePath(path.to_path_buf()));
    }

    for component in path.components() {
        match component {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(CacheImageError::InvalidImagePath(path.to_path_buf()));
            }
        }
    }

    Ok(())
}

#[derive(Debug)]
pub enum CacheImageError {
    Io(io::Error),
    InvalidSuffix(String),
    InvalidImagePath(PathBuf),
}

impl fmt::Display for CacheImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => {
                write!(f, "image cache I/O error: {error}")
            }
            Self::InvalidSuffix(suffix) => {
                write!(f, "invalid image suffix {suffix:?}")
            }
            Self::InvalidImagePath(path) => {
                write!(
                    f,
                    "image cache path must stay below the data directory: {}",
                    path.display()
                )
            }
        }
    }
}

impl Error for CacheImageError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_data_root(name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        env::temp_dir().join(format!(
            "autobangumi-cache-image-{name}-{}-{nonce}",
            std::process::id()
        ))
    }

    #[test]
    fn save_image_uses_first_eight_md5_hex_characters() {
        let root = temp_data_root("save");

        let relative = save_image_at(&root, b"hello", "jpg").unwrap();

        // md5("hello") =
        // 5d41402abc4b2a76b9719d911017c592
        assert_eq!(relative, "posters/5d41402a.jpg");

        let full = root.join("posters").join("5d41402a.jpg");

        assert_eq!(fs::read(full).unwrap(), b"hello");

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn saved_image_can_be_loaded() {
        let root = temp_data_root("roundtrip");
        let image = b"\x89PNG\r\n\x1a\nsample";

        let relative = save_image_at(&root, image, "png").unwrap();

        let loaded = load_image_at(&root, Some(&relative)).unwrap().unwrap();

        assert_eq!(loaded, image);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn none_or_empty_image_path_returns_none() {
        let root = temp_data_root("none");

        assert_eq!(load_image_at(&root, None).unwrap(), None);

        assert_eq!(load_image_at(&root, Some("")).unwrap(), None);
    }

    #[test]
    fn returned_path_is_platform_independent() {
        let root = temp_data_root("separator");

        let relative = save_image_at(&root, b"data", "webp").unwrap();

        assert!(relative.starts_with("posters/"));
        assert!(!relative.contains('\\'));

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn parent_directory_escape_is_rejected() {
        let root = temp_data_root("escape");

        assert!(matches!(
            load_image_at(&root, Some("../secret.bin")),
            Err(CacheImageError::InvalidImagePath(_))
        ));
    }
}
