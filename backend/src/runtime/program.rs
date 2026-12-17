use std::fs;
use std::path::Path;

use log::{info, warn};

use crate::module::conf::POSTERS_PATH;
use crate::module::utils::cache_image;

use super::workers::ProgramState;
use super::{AppRuntime, RuntimeError, RuntimeMessage, RuntimeResult};

impl AppRuntime {
    pub fn program_status(&self) -> bool {
        self.workers
            .lock()
            .map(|workers| workers.is_healthy())
            .unwrap_or(false)
    }

    pub(super) fn program_active(&self) -> bool {
        self.workers
            .lock()
            .map(|workers| workers.state != ProgramState::Stopped)
            .unwrap_or(false)
    }

    pub fn startup_program(&self) -> RuntimeResult<RuntimeMessage> {
        info!("Starting AutoBangumi...");

        if self.database_missing {
            info!("[Core] No db file exists, create database file.");
            let _ = fs::create_dir_all("data/posters");
            return Ok(RuntimeMessage::new(
                "First run detected.",
                "检测到首次运行。",
            ));
        }

        let image_cache_missing = !Path::new(POSTERS_PATH).exists();
        if let Err(error) = fs::create_dir_all(POSTERS_PATH) {
            return Err(RuntimeError::business(
                500,
                format!("Cannot create image cache: {error}"),
                format!("无法创建图片缓存目录：{error}"),
            ));
        }
        if image_cache_missing {
            info!("[Core] No image cache exists, create image cache.");
            if let Err(error) = self.cache_existing_posters() {
                return Err(RuntimeError::business(
                    500,
                    format!("Image cache failed: {error}"),
                    format!("图片缓存失败：{error}"),
                ));
            }
        }

        self.start_program()
    }

    fn cache_existing_posters(&self) -> RuntimeResult<()> {
        let fetcher = self.request_url()?;
        let mut rows = self.bangumi.all();

        for bangumi in &mut rows {
            let Some(poster_link) = bangumi
                .poster_link
                .as_ref()
                .filter(|poster_link| !poster_link.is_empty())
                .cloned()
            else {
                continue;
            };

            let image = fetcher
                .get_content(&poster_link)
                .map_err(RuntimeError::network)?;
            let suffix = poster_link.split('.').next_back().unwrap_or("");
            bangumi.poster_link =
                Some(cache_image::save_image(&image, suffix).map_err(RuntimeError::storage)?);
        }

        self.bangumi
            .replace_all(rows)
            .map_err(RuntimeError::storage)?;
        Ok(())
    }

    pub fn start_program(&self) -> RuntimeResult<RuntimeMessage> {
        let _command = self
            .program_command
            .lock()
            .map_err(|_| RuntimeError::Lock("program command"))?;
        self.start_program_command()
    }

    fn start_program_command(&self) -> RuntimeResult<RuntimeMessage> {
        let needs_cleanup = {
            let workers = self
                .workers
                .lock()
                .map_err(|_| RuntimeError::Lock("program workers"))?;
            if workers.is_healthy() {
                return Ok(RuntimeMessage::new("Program started.", "程序启动成功。"));
            }
            workers.state != ProgramState::Stopped
                || workers.rss.is_some()
                || workers.rename.is_some()
        };
        if needs_cleanup {
            self.stop_program_command(false)?;
        }

        {
            let mut workers = self
                .workers
                .lock()
                .map_err(|_| RuntimeError::Lock("program workers"))?;
            workers.state = ProgramState::Starting;
        }
        info!("Starting program workers...");

        let (rss_enabled, rename_enabled, rss_interval, rename_interval) = self
            .settings
            .read()
            .map(|settings| {
                (
                    settings.rss_parser.enable,
                    settings.bangumi_manage.enable,
                    settings.program.rss_time.max(1) as u64,
                    settings.program.rename_time.max(1) as u64,
                )
            })
            .map_err(|_| RuntimeError::Lock("settings"))?;

        if (rss_enabled || rename_enabled) && !self.check_downloader() {
            self.workers
                .lock()
                .map_err(|_| RuntimeError::Lock("program workers"))?
                .state = ProgramState::Stopped;
            warn!("Downloader is not running.");
            info!("Please check downloader host, port and credentials.");
            return Err(RuntimeError::not_acceptable(
                "Downloader is not running.",
                "下载器未运行。请检查下载器地址、端口和登录信息。",
            ));
        }

        let stop = {
            let workers = self
                .workers
                .lock()
                .map_err(|_| RuntimeError::Lock("program workers"))?;
            workers.stop.reset();
            workers.stop.clone()
        };

        let rss = if rss_enabled {
            info!("[RSS] Starting refresh worker (interval: {rss_interval}s).");
            let runtime = self.clone();
            let stop = stop.clone();
            Some(std::thread::spawn(move || {
                while !stop.is_set() {
                    let cycle = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        runtime.refresh_rss_with_stop(None, &stop)?;
                        let eps_complete = runtime
                            .settings
                            .read()
                            .map(|settings| settings.bangumi_manage.eps_complete)
                            .unwrap_or(false);
                        if eps_complete && !stop.is_set() {
                            runtime.eps_complete_cycle_with_stop(&stop)?;
                        }
                        Ok::<(), RuntimeError>(())
                    }));
                    match cycle {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => {
                            log::warn!("[RSS] Worker cycle failed; retrying next cycle: {error}")
                        }
                        Err(_) => {
                            log::error!("[RSS] Worker cycle panicked; continuing next cycle.")
                        }
                    }
                    let interval = runtime
                        .settings
                        .read()
                        .map(|settings| settings.program.rss_time.max(1) as u64)
                        .unwrap_or(rss_interval);
                    stop.wait(interval);
                }
            }))
        } else {
            None
        };

        let rename = if rename_enabled {
            info!("[Renamer] Starting rename worker (interval: {rename_interval}s).");
            let runtime = self.clone();
            let stop = stop.clone();
            Some(std::thread::spawn(move || {
                while !stop.is_set() {
                    let cycle = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        runtime.rename_cycle_with_stop(&stop)
                    }));
                    match cycle {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => {
                            log::warn!(
                                "[Renamer] Rename cycle failed; retrying next cycle: {error}"
                            )
                        }
                        Err(_) => {
                            log::error!("[Renamer] Worker cycle panicked; continuing next cycle.")
                        }
                    }
                    let interval = runtime
                        .settings
                        .read()
                        .map(|settings| settings.program.rename_time.max(1) as u64)
                        .unwrap_or(rename_interval);
                    stop.wait(interval);
                }
            }))
        } else {
            None
        };

        {
            let mut workers = self
                .workers
                .lock()
                .map_err(|_| RuntimeError::Lock("program workers"))?;
            workers.rss = rss;
            workers.rename = rename;
            workers.rss_expected = rss_enabled;
            workers.rename_expected = rename_enabled;
            workers.state = ProgramState::Running;
        }
        info!("Program running.");
        Ok(RuntimeMessage::new("Program started.", "程序启动成功。"))
    }

    pub fn stop_program(&self) -> RuntimeResult<RuntimeMessage> {
        let _command = self
            .program_command
            .lock()
            .map_err(|_| RuntimeError::Lock("program command"))?;
        self.stop_program_command(true)
    }

    fn stop_program_command(&self, report_not_running: bool) -> RuntimeResult<RuntimeMessage> {
        let (rss, rename) = {
            let mut workers = self
                .workers
                .lock()
                .map_err(|_| RuntimeError::Lock("program workers"))?;
            if workers.state == ProgramState::Stopped
                && workers.rss.is_none()
                && workers.rename.is_none()
            {
                return if report_not_running {
                    Err(RuntimeError::not_acceptable(
                        "Program is not running.",
                        "程序未运行。",
                    ))
                } else {
                    Ok(RuntimeMessage::new("Program stopped.", "程序停止成功。"))
                };
            }

            workers.state = ProgramState::Stopping;
            workers.stop.stop();
            workers.rss_expected = false;
            workers.rename_expected = false;
            (workers.rss.take(), workers.rename.take())
        };

        for (name, thread) in [("RSS", rss), ("Renamer", rename)] {
            if let Some(thread) = thread {
                if thread.join().is_err() {
                    log::error!("[{name}] Worker thread panicked while stopping.");
                }
            }
        }

        if let Err(error) = self.reset_download_client() {
            warn!("[Downloader] Failed to close cached session: {error}");
        }

        self.workers
            .lock()
            .map_err(|_| RuntimeError::Lock("program workers"))?
            .state = ProgramState::Stopped;
        info!("Program stopped.");
        Ok(RuntimeMessage::new("Program stopped.", "程序停止成功。"))
    }

    pub fn restart_program(&self) -> RuntimeResult<RuntimeMessage> {
        info!("Restarting program...");
        let _command = self
            .program_command
            .lock()
            .map_err(|_| RuntimeError::Lock("program command"))?;
        self.stop_program_command(false)?;
        self.start_program_command()?;
        Ok(RuntimeMessage::new("Program restarted.", "程序重启成功。"))
    }
}
