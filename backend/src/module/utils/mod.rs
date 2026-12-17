use std::error::Error;

pub mod cache_image;
pub mod path;

pub type BoxError = Box<dyn Error + Send + Sync + 'static>;

pub trait ImageStore: Send + Sync {
    fn save_image(&self, bytes: &[u8], suffix: &str) -> Result<String, BoxError>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FileImageStore;

impl ImageStore for FileImageStore {
    fn save_image(&self, bytes: &[u8], suffix: &str) -> Result<String, BoxError> {
        cache_image::save_image(bytes, suffix).map_err(|error| Box::new(error) as BoxError)
    }
}
