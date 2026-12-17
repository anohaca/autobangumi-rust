#[allow(clippy::module_inception)]
pub mod notification;

pub mod plugin;

pub use notification::{NotificationPoster, PostNotification, PosterRepository};
