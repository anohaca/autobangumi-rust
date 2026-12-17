use std::sync::atomic::Ordering;

use crate::module::downloader::download_client::{DefaultTorrentPathPolicy, DownloadClient};

use super::{AppRuntime, RuntimeError, RuntimeResult};

fn invalidate_matching_generation<T>(cached: &mut Option<(u64, T)>, generation: u64) -> bool {
    if cached
        .as_ref()
        .is_some_and(|(current_generation, _)| *current_generation == generation)
    {
        cached.take();
        true
    } else {
        false
    }
}

impl AppRuntime {
    fn build_download_client(&self) -> RuntimeResult<DownloadClient> {
        let (downloader, group_tag) = self
            .settings
            .read()
            .map(|settings| {
                (
                    settings.downloader.clone(),
                    settings.bangumi_manage.group_tag,
                )
            })
            .map_err(|_| RuntimeError::Lock("settings"))?;

        DownloadClient::from_downloader(
            &downloader,
            self.request_url()?,
            DefaultTorrentPathPolicy::new(group_tag),
        )
        .map_err(RuntimeError::downloader)
    }

    pub(super) fn reset_download_client(&self) -> RuntimeResult<()> {
        let mut cached = self
            .download_client
            .lock()
            .map_err(|_| RuntimeError::Lock("download client"))?;
        if let Some((_, mut client)) = cached.take() {
            client.exit().map_err(RuntimeError::downloader)?;
        }
        Ok(())
    }

    pub(super) fn invalidate_download_client(&self) -> RuntimeResult<()> {
        self.download_client
            .lock()
            .map_err(|_| RuntimeError::Lock("download client"))?
            .take();
        Ok(())
    }

    pub(super) fn with_download_client<T, F>(&self, operation: F) -> RuntimeResult<T>
    where
        F: FnOnce(&mut DownloadClient) -> RuntimeResult<T>,
    {
        let (generation, mut client) = {
            let mut cached = self
                .download_client
                .lock()
                .map_err(|_| RuntimeError::Lock("download client"))?;

            if cached.is_none() {
                let mut client = self.build_download_client()?;
                client.enter().map_err(RuntimeError::downloader)?;
                let generation = self
                    .download_client_generation
                    .fetch_add(1, Ordering::Relaxed)
                    .wrapping_add(1);
                *cached = Some((generation, client));
            }

            let (generation, client) = cached.as_ref().expect("initialized above");
            (*generation, client.clone())
        };

        let result = operation(&mut client);
        if result.is_err() {
            let mut cached = self
                .download_client
                .lock()
                .map_err(|_| RuntimeError::Lock("download client"))?;
            invalidate_matching_generation(&mut cached, generation);
        }

        result
    }

    pub fn check_downloader(&self) -> bool {
        self.with_download_client(|client| {
            if client.check_host().map_err(RuntimeError::downloader)? {
                Ok(())
            } else {
                Err(RuntimeError::downloader("cannot connect to downloader"))
            }
        })
        .is_ok()
    }

    pub(super) fn path_policy(&self) -> DefaultTorrentPathPolicy {
        self.settings
            .read()
            .map(|settings| DefaultTorrentPathPolicy::new(settings.bangumi_manage.group_tag))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::invalidate_matching_generation;

    #[test]
    fn stale_download_client_failure_cannot_invalidate_new_generation() {
        let mut cache = Some((2_u64, "new"));
        assert!(!invalidate_matching_generation(&mut cache, 1));
        assert_eq!(cache, Some((2, "new")));
        assert!(invalidate_matching_generation(&mut cache, 2));
        assert!(cache.is_none());
    }
}
