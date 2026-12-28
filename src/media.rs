use crate::Island;

#[cfg(not(windows))]
pub fn bind(ui: &Island) {
    ui.set_media_available(false);
}

#[cfg(windows)]
pub use win::bind;

#[cfg(windows)]
mod win {
    use super::Island;
    use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};
    use std::{
        cell::RefCell,
        sync::{
            Arc, Weak,
            atomic::{AtomicBool, Ordering},
            mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
        },
        time::{Duration, SystemTime, UNIX_EPOCH},
    };
    use windows::{
        Foundation::TypedEventHandler,
        Graphics::Imaging::{
            BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform,
            ColorManagementMode, ExifOrientationMode,
        },
        Media::Control::{
            GlobalSystemMediaTransportControlsSession as Session,
            GlobalSystemMediaTransportControlsSessionManager as Manager,
            GlobalSystemMediaTransportControlsSessionMediaProperties as Properties,
            GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
        },
        Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        core::Result,
    };

    pub fn bind(ui: &Island) {
        let weak = ui.as_weak();
        let worker = RefCell::new(None::<Arc<SyncSender<i32>>>);
        ui.on_media_command(move |action| {
            let Some(ui) = weak.upgrade() else { return };
            let mut worker = worker.borrow_mut();
            match action {
                // -1: expanded player. -3: compact, event-only media title.
                -1 | -3 => {
                    *worker = None;
                    clear(&ui);
                    let compact = action == -3;
                    let (tx, rx) = mpsc::sync_channel(4);
                    let tx = Arc::new(tx);
                    let active = Arc::downgrade(&tx);
                    let target = ui.as_weak();
                    if std::thread::Builder::new()
                        .name("island-media".into())
                        .spawn(move || run(target, active, rx, compact))
                        .is_ok()
                    {
                        *worker = Some(tx);
                    }
                }
                -2 => {
                    *worker = None;
                    clear(&ui);
                }
                0..=2 if ui.get_expanded() => {
                    if let Some(tx) = worker.as_ref() {
                        let _ = tx.try_send(action);
                    }
                }
                _ => {}
            }
        });
    }

    fn clear(ui: &Island) {
        ui.set_media_available(false);
        ui.set_media_title(Default::default());
        ui.set_media_artist(Default::default());
        ui.set_media_art(Image::default());
        ui.set_media_playing(false);
        ui.set_media_seconds(0);
        ui.set_media_duration(0);
    }

    fn run(
        ui: slint::Weak<Island>,
        active: Weak<SyncSender<i32>>,
        rx: Receiver<i32>,
        compact: bool,
    ) {
        // SAFETY: this dedicated thread owns the apartment. All WinRT objects
        // are released by watch before the matching uninitialization.
        if active.strong_count() != 0 && unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok() {
            if compact {
                let _ = watch_title(ui, active, rx);
            } else {
                let _ = watch(ui, active, rx);
            }
            unsafe { RoUninitialize() };
        }
    }

    // No timer, artwork decoding or playback commands while the island is collapsed.
    // All callbacks hold weak senders so dropping the UI worker disconnects recv().
    fn watch_title(
        ui: slint::Weak<Island>,
        active: Weak<SyncSender<i32>>,
        rx: Receiver<i32>,
    ) -> Result<()> {
        let manager = Manager::RequestAsync()?.join()?;
        let tx = active.clone();
        let token = manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            if let Some(sender) = tx.upgrade() {
                let _ = sender.try_send(0);
            }
            Ok(())
        }))?;
        let mut observed: Option<Session> = None;
        let mut info = None;
        let mut media = None;
        let detach = |session: &Session, info: &mut Option<i64>, media: &mut Option<i64>| {
            if let Some(t) = info.take() {
                let _ = session.RemovePlaybackInfoChanged(t);
            }
            if let Some(t) = media.take() {
                let _ = session.RemoveMediaPropertiesChanged(t);
            }
        };
        while active.strong_count() > 0 {
            let session = manager.GetCurrentSession().ok();
            if session != observed {
                if let Some(old) = observed.take() {
                    detach(&old, &mut info, &mut media);
                }
                if let Some(current) = session {
                    let tx = active.clone();
                    info = current
                        .PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                            if let Some(sender) = tx.upgrade() {
                                let _ = sender.try_send(0);
                            }
                            Ok(())
                        }))
                        .ok();
                    let tx = active.clone();
                    media = current
                        .MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                            if let Some(sender) = tx.upgrade() {
                                let _ = sender.try_send(0);
                            }
                            Ok(())
                        }))
                        .ok();
                    observed = Some(current);
                }
            }
            let track = observed.as_ref().and_then(|session| {
                if session.GetPlaybackInfo().ok()?.PlaybackStatus().ok()? != Status::Playing {
                    return None;
                }
                let props = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
                Some((
                    props.Title().ok()?.to_string_lossy(),
                    props.Artist().unwrap_or_default().to_string_lossy(),
                ))
            });
            let generation = active.clone();
            if ui
                .upgrade_in_event_loop(move |ui| {
                    if generation.strong_count() > 0 && !ui.get_expanded() {
                        ui.set_media_playing(track.is_some());
                        let (title, artist) = track.unwrap_or_default();
                        ui.set_media_title(title.into());
                        ui.set_media_artist(artist.into());
                    }
                })
                .is_err()
                || rx.recv().is_err()
            {
                break;
            }
            while rx.try_recv().is_ok() {}
        }
        if let Some(old) = observed {
            detach(&old, &mut info, &mut media);
        }
        manager.RemoveCurrentSessionChanged(token)
    }

    fn watch(
        ui: slint::Weak<Island>,
        active: Weak<SyncSender<i32>>,
        rx: Receiver<i32>,
    ) -> Result<()> {
        let manager = Manager::RequestAsync()?.join()?;
        let mut current: Option<Current> = None;
        let mut last = None;
        while active.strong_count() != 0 {
            let update = manager.GetCurrentSession().ok().and_then(|session| {
                if current.as_ref().is_none_or(|c| c.session != session) {
                    current = Some(Current::new(session));
                }
                current.as_ref()?.read()
            });
            if update.is_none() {
                current = None;
            }
            let state = update.as_ref().map(|u| (u.playing, u.seconds, u.duration));
            if state != last || update.as_ref().is_some_and(|u| u.track.is_some()) {
                last = state;
                // A late completion from an earlier expansion must not replace a
                // newly opened island's data.
                let generation = active.clone();
                if ui
                    .upgrade_in_event_loop(move |ui| {
                        if generation.strong_count() != 0 && ui.get_expanded() {
                            match update {
                                Some(update) => update.apply(&ui),
                                None => clear(&ui),
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
            match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(action) => {
                    if active.strong_count() != 0
                        && let Some(c) = &current
                        && manager.GetCurrentSession().is_ok_and(|s| s == c.session)
                    {
                        let _ = c.command(action);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        Ok(())
    }

    struct Current {
        session: Session,
        changed: Arc<AtomicBool>,
        token: Option<i64>,
    }

    impl Drop for Current {
        fn drop(&mut self) {
            if let Some(token) = self.token {
                let _ = self.session.RemoveMediaPropertiesChanged(token);
            }
        }
    }

    impl Current {
        fn new(session: Session) -> Self {
            let changed = Arc::new(AtomicBool::new(true));
            let dirty = changed.clone();
            let token = session
                .MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                    dirty.store(true, Ordering::Relaxed);
                    Ok(())
                }))
                .ok();
            Self {
                session,
                changed,
                token,
            }
        }

        fn command(&self, action: i32) -> Result<bool> {
            match action {
                0 => self.session.TrySkipPreviousAsync()?,
                1 => self.session.TryTogglePlayPauseAsync()?,
                2 => self.session.TrySkipNextAsync()?,
                _ => return Ok(false),
            }
            .join()
        }

        fn read(&self) -> Option<Update> {
            let info = self.session.GetPlaybackInfo().ok()?;
            let status = info.PlaybackStatus().ok()?;
            if status == Status::Closed {
                return None;
            }
            let playing = status == Status::Playing;
            let rate = if playing {
                info.PlaybackRate().and_then(|r| r.Value()).unwrap_or(1.0)
            } else {
                0.0
            };
            let (seconds, duration) = timeline(&self.session, rate).unwrap_or_default();
            // Keep the previous image in Slint until Windows announces a change.
            let track = if self.token.is_none() || self.changed.swap(false, Ordering::Relaxed) {
                let props = self
                    .session
                    .TryGetMediaPropertiesAsync()
                    .ok()?
                    .join()
                    .ok()?;
                Some(Track {
                    title: props.Title().ok()?.to_string_lossy(),
                    artist: props.Artist().unwrap_or_default().to_string_lossy(),
                    art: thumbnail(&props),
                })
            } else {
                None
            };
            Some(Update {
                playing,
                seconds,
                duration,
                track,
            })
        }
    }

    struct Update {
        playing: bool,
        seconds: i32,
        duration: i32,
        track: Option<Track>,
    }

    struct Track {
        title: String,
        artist: String,
        art: Option<SharedPixelBuffer<Rgba8Pixel>>,
    }

    impl Update {
        fn apply(self, ui: &Island) {
            if let Some(track) = self.track {
                ui.set_media_title(track.title.into());
                ui.set_media_artist(track.artist.into());
                ui.set_media_art(track.art.map(Image::from_rgba8).unwrap_or_default());
            }
            ui.set_media_playing(self.playing);
            ui.set_media_seconds(self.seconds);
            ui.set_media_duration(self.duration);
            ui.set_media_available(true);
        }
    }

    // WinRT dates count 100 ns ticks since 1601. Some players only publish a
    // timeline snapshot on play, pause or seek.
    const TICKS: i64 = 10_000_000;
    fn timeline(session: &Session, rate: f64) -> Result<(i32, i32)> {
        let t = session.GetTimelineProperties()?;
        let start = t.StartTime()?.Duration;
        let duration = t.EndTime()?.Duration.saturating_sub(start);
        let position = t.Position()?.Duration.saturating_sub(start);
        let updated = t
            .LastUpdatedTime()
            .map(|d| d.UniversalTime)
            .unwrap_or_default();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let now = 11_644_473_600 * TICKS + (now.as_nanos() / 100) as i64;
        let elapsed = if updated > 0 {
            (now - updated).max(0)
        } else {
            0
        };
        Ok(progress(position, duration, elapsed, rate))
    }

    fn progress(position: i64, duration: i64, elapsed: i64, rate: f64) -> (i32, i32) {
        let duration = i32::try_from(duration.max(0) / TICKS).unwrap_or_default();
        let position = position.saturating_add((elapsed as f64 * rate) as i64);
        let limit = if duration > 0 { duration } else { i32::MAX };
        ((position / TICKS).clamp(0, limit as i64) as i32, duration)
    }

    fn dimensions(w: u32, h: u32) -> Option<(u32, u32)> {
        if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) || w * h > 4096 * 4096 {
            return None;
        }
        let longest = w.max(h).max(128);
        let scale = |v: u32| ((v * 128) / longest).max(1);
        Some((scale(w), scale(h)))
    }

    fn thumbnail(props: &Properties) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
        let stream = props.Thumbnail().ok()?.OpenReadAsync().ok()?.join().ok()?;
        if !(1..=4 * 1024 * 1024).contains(&stream.Size().ok()?) {
            return None;
        }
        let decoder = BitmapDecoder::CreateAsync(&stream).ok()?.join().ok()?;
        let (w, h) = dimensions(decoder.PixelWidth().ok()?, decoder.PixelHeight().ok()?)?;
        let transform = BitmapTransform::new().ok()?;
        transform.SetScaledWidth(w).ok()?;
        transform.SetScaledHeight(h).ok()?;
        let pixels = decoder
            .GetPixelDataTransformedAsync(
                BitmapPixelFormat::Rgba8,
                BitmapAlphaMode::Straight,
                &transform,
                ExifOrientationMode::IgnoreExifOrientation,
                ColorManagementMode::DoNotColorManage,
            )
            .ok()?
            .join()
            .ok()?
            .DetachPixelData()
            .ok()?;
        (pixels.len() == (w * h * 4) as usize)
            .then(|| SharedPixelBuffer::clone_from_slice(&pixels, w, h))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn thumbnail_bounds() {
            assert_eq!(dimensions(2400, 1800), Some((128, 96)));
            assert_eq!(dimensions(16, 32), Some((16, 32)));
            assert_eq!(dimensions(0, 100), None);
            assert_eq!(dimensions(5000, 5000), None);
            assert_eq!(dimensions(u32::MAX, 2), None);
            assert_eq!(dimensions(1, 1_000_000), None);
        }

        #[test]
        fn timeline_bounds_and_rate() {
            assert_eq!(progress(2 * TICKS, 9 * TICKS, 2 * TICKS, 1.5), (5, 9));
            assert_eq!(progress(2 * TICKS, 9 * TICKS, 20 * TICKS, 0.0), (2, 9));
            assert_eq!(progress(2 * TICKS, 9 * TICKS, 20 * TICKS, 1.0), (9, 9));
            assert_eq!(progress(-TICKS, 0, 0, 0.0), (0, 0));
            assert_eq!(progress(5 * TICKS, i64::MAX, 0, 0.0), (5, 0));
        }
    }
}
