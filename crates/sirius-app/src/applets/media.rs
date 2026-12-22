//! Event-driven WinRT SMTC media backend with QQ Music specialization,
//! WIC album-art decoding, synced lyrics integration, and zero idle wakeups.
use super::lyrics::{self, ParsedLyrics};
use super::AppletEvent;
use crate::jobs::{Reply, Sink};
use sirius_core::IconPixels;
use sirius_i18n::{t as tr, tf};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Foundation::TypedEventHandler,
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as SmtcSession,
        GlobalSystemMediaTransportControlsSessionManager as SmtcManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
    },
    Storage::Streams::{DataReader, IRandomAccessStreamReference},
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM},
        Graphics::Imaging::*,
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
            SystemInformation::GetSystemTimeAsFileTime,
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
            WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        },
        UI::{
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::{
                EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
                IsWindowVisible,
            },
        },
    },
    core::{BOOL, Interface, PWSTR},
};

#[derive(Clone, Debug)]
pub struct MediaSnapshot {
    pub has_session: bool,
    pub source_id: String,
    pub source_name: String,
    pub available_sources: Vec<(String, String)>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub can_prev: bool,
    pub can_next: bool,
    pub can_toggle: bool,
    pub can_seek: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub timeline_live: bool,
    pub captured_at: Instant,
    pub artwork: Option<(u32, u32, Arc<IconPixels>)>,
    pub backdrop_artwork: Option<(u32, u32, Arc<IconPixels>)>,
    pub track_key: String,
}

impl Default for MediaSnapshot {
    fn default() -> Self {
        Self {
            has_session: false,
            source_id: String::new(),
            source_name: String::new(),
            available_sources: Vec::new(),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            playing: false,
            can_prev: false,
            can_next: false,
            can_toggle: false,
            can_seek: false,
            position_ms: 0,
            duration_ms: 0,
            timeline_live: false,
            captured_at: Instant::now(),
            artwork: None,
            backdrop_artwork: None,
            track_key: String::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum MediaAction {
    TogglePlayPause,
    Previous,
    Next,
    SeekPermille(u16),
    SelectSource(Option<String>),
    RefreshLyrics,
}

enum WorkerCmd {
    Refresh,
    Action(MediaAction),
    Quit,
}

pub struct MediaService {
    tx: Option<Sender<WorkerCmd>>,
    worker: Option<thread::JoinHandle<()>>,
    pub snapshot: MediaSnapshot,
    pub lyrics: ParsedLyrics,
    pub lyrics_track: String,
    // Local fallback clock for players like some QQ Music versions whose SMTC
    // timeline stays at 0 while playing.
    local_track: String,
    local_accum_ms: u64,
    local_started_at: Option<Instant>,
    // Hold an optimistic seek target briefly until async SMTC confirms the new timeline.
    pending_seek: Option<(Instant, u64)>,
    notice: Option<(Instant, String)>,
    pub vinyl_angle_deg: f32,
    vinyl_last_tick: Option<Instant>,
}

impl Default for MediaService {
    fn default() -> Self {
        Self {
            tx: None,
            worker: None,
            snapshot: MediaSnapshot::default(),
            lyrics: ParsedLyrics::default(),
            lyrics_track: String::new(),
            local_track: String::new(),
            local_accum_ms: 0,
            local_started_at: None,
            pending_seek: None,
            notice: None,
            vinyl_angle_deg: 0.0,
            vinyl_last_tick: None,
        }
    }
}

impl MediaService {
    pub fn ensure_started(&mut self, root: PathBuf, sink: Sink, preferred: Option<String>) {
        if self.tx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let event_tx = tx.clone();
        let handle = thread::Builder::new()
            .name("sirius-media".into())
            .spawn(move || run_worker(root, sink, event_tx, rx, preferred))
            .ok();
        if handle.is_some() {
            self.tx = Some(tx);
            self.worker = handle;
        }
    }

    pub fn stop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(WorkerCmd::Quit);
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        self.vinyl_last_tick = None;
    }

    pub fn send(&self, action: MediaAction) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(WorkerCmd::Action(action));
        }
    }

    pub fn apply_snapshot(&mut self, mut snap: MediaSnapshot) {
        let now = Instant::now();
        if self.local_track != snap.track_key {
            self.local_track.clone_from(&snap.track_key);
            self.local_accum_ms = snap.position_ms;
            self.local_started_at = snap.playing.then_some(now);
            self.pending_seek = None;
            if self.lyrics_track != snap.track_key {
                self.lyrics = ParsedLyrics::default();
            }
        } else {
            // Reconcile pending SMTC seek so stale pre-seek snapshots during async
            // audio buffering never snap the progress bar back prematurely.
            if let Some((seek_at, target_ms)) = self.pending_seek {
                let expected = if snap.playing {
                    target_ms.saturating_add(seek_at.elapsed().as_millis() as u64)
                } else {
                    target_ms
                };
                if snap.position_ms.abs_diff(expected) <= 2_500 {
                    self.pending_seek = None;
                } else if seek_at.elapsed() < Duration::from_millis(1_500) {
                    snap.position_ms = if snap.duration_ms > 0 {
                        expected.min(snap.duration_ms)
                    } else {
                        expected
                    };
                    snap.captured_at = now;
                } else {
                    self.pending_seek = None;
                }
            }
            if snap.timeline_live {
                self.local_accum_ms = snap.position_ms;
                self.local_started_at = snap.playing.then_some(now);
            } else {
                // Accumulate local elapsed time smoothly when SMTC position is frozen.
                if let Some(started) = self.local_started_at.take() {
                    self.local_accum_ms = self
                        .local_accum_ms
                        .saturating_add(started.elapsed().as_millis() as u64);
                }
                if snap.playing {
                    self.local_started_at = Some(now);
                }
            }
        }
        if !snap.playing {
            self.vinyl_last_tick = None;
        }
        self.snapshot = snap;
    }

    pub fn apply_lyrics(
        &mut self,
        track_key: String,
        lyrics: ParsedLyrics,
        fallback_art: Option<(u32, u32, Arc<IconPixels>)>,
    ) {
        if self.snapshot.track_key == track_key {
            self.lyrics_track = track_key;
            self.lyrics = lyrics;
            if self.snapshot.artwork.is_none()
                && let Some((w, h, px)) = fallback_art
            {
                let bg = build_frosted_backdrop(w, h, &px);
                self.snapshot.artwork = Some((w, h, px));
                self.snapshot.backdrop_artwork = Some(bg);
            }
        }
    }

    pub fn apply_local_seek(&mut self, permille: u16) {
        if self.snapshot.duration_ms == 0 || !self.snapshot.can_seek {
            return;
        }
        let target_ms =
            (self.snapshot.duration_ms as u128 * u128::from(permille.min(1000)) / 1000) as u64;
        let now = Instant::now();
        self.pending_seek = Some((now, target_ms));
        self.snapshot.position_ms = target_ms;
        self.snapshot.captured_at = now;
        self.local_accum_ms = target_ms;
        self.local_started_at = self.snapshot.playing.then_some(now);
    }

    pub fn show_seek_unsupported_notice(&mut self) {
        let source = if self.snapshot.source_name.is_empty() {
            tr("音乐播放器").to_owned()
        } else {
            self.snapshot.source_name.clone()
        };
        self.notice = Some((
            Instant::now() + Duration::from_millis(3_500),
            tf!("{}未开放系统进度拖动", source),
        ));
    }

    pub fn active_notice(&mut self) -> String {
        if let Some((until, msg)) = &self.notice {
            if Instant::now() < *until {
                return msg.clone();
            }
            self.notice = None;
        }
        String::new()
    }

    pub fn notice_remaining_ms(&self) -> Option<u32> {
        let (until, _) = self.notice.as_ref()?;
        let now = Instant::now();
        (*until > now).then(|| (until.saturating_duration_since(now).as_millis() as u32).max(50))
    }

    pub fn effective_position_ms(&self) -> u64 {
        let pos = if self.snapshot.timeline_live {
            if self.snapshot.playing {
                self.snapshot
                    .position_ms
                    .saturating_add(self.snapshot.captured_at.elapsed().as_millis() as u64)
            } else {
                self.snapshot.position_ms
            }
        } else {
            let mut ms = self.local_accum_ms;
            if let Some(started) = self.local_started_at {
                ms = ms.saturating_add(started.elapsed().as_millis() as u64);
            }
            ms
        };
        if self.snapshot.duration_ms > 0 {
            pos.min(self.snapshot.duration_ms)
        } else {
            pos
        }
    }

    pub fn advance_vinyl(&mut self, low_power: bool) -> bool {
        if !self.snapshot.playing || low_power {
            self.vinyl_last_tick = None;
            return false;
        }
        let now = Instant::now();
        let dt = self
            .vinyl_last_tick
            .replace(now)
            .map_or(0.033, |prev| prev.elapsed().as_secs_f32().min(0.25));
        // Smooth, unhurried vinyl rotation (~28 deg/s ≈ 12.8s per revolution).
        self.vinyl_angle_deg = (self.vinyl_angle_deg + dt * 28.0) % 360.0;
        true
    }
}

impl Drop for MediaService {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn friendly_source_name(aumid: &str) -> String {
    let lower = aumid.to_ascii_lowercase();
    if lower.contains("qqmusic") {
        "QQ音乐".into()
    } else if lower.contains("cloudmusic") {
        "网易云音乐".into()
    } else if lower.contains("kugou") {
        "酷狗音乐".into()
    } else if lower.contains("kuwo") {
        "酷我音乐".into()
    } else if lower.contains("soda") || lower.contains("qishui") {
        "汽水音乐".into()
    } else if lower.contains("spotify") {
        "Spotify".into()
    } else if lower.contains("applemusic") || lower.contains("appleinc.applemusic") {
        "Apple Music".into()
    } else if lower.contains("foobar") {
        "Foobar2000".into()
    } else if lower.contains("musicbee") {
        "MusicBee".into()
    } else if lower.contains("aimp") {
        "AIMP".into()
    } else if lower.contains("potplayer") {
        "PotPlayer".into()
    } else if lower.contains("vlc") {
        "VLC".into()
    } else if lower.contains("zunemusic") || lower.contains("mediaplayer") {
        "Media Player".into()
    } else if lower.contains("msedge") {
        "Edge".into()
    } else if lower.contains("chrome") {
        "Chrome".into()
    } else if lower.contains("firefox") {
        "Firefox".into()
    } else {
        aumid
            .rsplit(['\\', '/', '!'])
            .next()
            .unwrap_or(aumid)
            .strip_suffix(".exe")
            .or_else(|| {
                aumid
                    .rsplit(['\\', '/', '!'])
                    .next()
                    .and_then(|s| s.strip_suffix(".EXE"))
            })
            .unwrap_or(aumid)
            .chars()
            .take(18)
            .collect()
    }
}

fn music_app_priority(aumid: &str) -> u8 {
    let lower = aumid.to_ascii_lowercase();
    if lower.contains("qqmusic") {
        4
    } else if lower.contains("cloudmusic")
        || lower.contains("spotify")
        || lower.contains("applemusic")
        || lower.contains("foobar")
        || lower.contains("musicbee")
        || lower.contains("kugou")
        || lower.contains("kuwo")
        || lower.contains("soda")
        || lower.contains("aimp")
        || lower.contains("zunemusic")
    {
        3
    } else if lower.contains("potplayer") || lower.contains("vlc") {
        2
    } else {
        1
    }
}

fn run_worker(
    root: PathBuf,
    sink: Sink,
    event_tx: Sender<WorkerCmd>,
    rx: mpsc::Receiver<WorkerCmd>,
    mut preferred: Option<String>,
) {
    let com_ok = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
    let manager = SmtcManager::RequestAsync()
        .ok()
        .and_then(|op| op.join().ok());

    let mut manager_tokens = Vec::new();
    if let Some(mgr) = &manager {
        let tx1 = event_tx.clone();
        if let Ok(tok) = mgr.SessionsChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx1.send(WorkerCmd::Refresh);
            Ok(())
        })) {
            manager_tokens.push((0u8, tok));
        }
        let tx2 = event_tx.clone();
        if let Ok(tok) = mgr.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx2.send(WorkerCmd::Refresh);
            Ok(())
        })) {
            manager_tokens.push((1u8, tok));
        }
    }

    let mut attached_id = String::new();
    let mut attached_session: Option<SmtcSession> = None;
    let mut session_tokens = (None, None, None);
    let mut last_track_key = String::new();
    let mut cached_art_track = String::new();
    let mut cached_art: Option<(u32, u32, Arc<IconPixels>)> = None;
    let mut cached_backdrop: Option<(u32, u32, Arc<IconPixels>)> = None;

    let detach = |sess: &mut Option<SmtcSession>, tokens: &mut (Option<i64>, Option<i64>, Option<i64>)| {
        if let Some(s) = sess.take() {
            if let Some(t) = tokens.0.take() {
                let _ = s.RemoveMediaPropertiesChanged(t);
            }
            if let Some(t) = tokens.1.take() {
                let _ = s.RemovePlaybackInfoChanged(t);
            }
            if let Some(t) = tokens.2.take() {
                let _ = s.RemoveTimelinePropertiesChanged(t);
            }
        }
    };

    let mut refresh = |preferred: &Option<String>, force_lyrics: bool| {
        let mut snap = MediaSnapshot::default();
        let mut active: Option<SmtcSession> = None;

        if let Some(mgr) = &manager
            && let Ok(list) = mgr.GetSessions()
        {
            let count = list.Size().unwrap_or(0);
            let mut candidates: Vec<(SmtcSession, String, String, bool, u8)> = Vec::new();
            for i in 0..count {
                let Ok(s) = list.GetAt(i) else { continue };
                let id = s
                    .SourceAppUserModelId()
                    .map(|h| h.to_string_lossy())
                    .unwrap_or_default();
                if id.is_empty() {
                    continue;
                }
                let name = friendly_source_name(&id);
                let playing = s
                    .GetPlaybackInfo()
                    .and_then(|info| info.PlaybackStatus())
                    .is_ok_and(|st| st == PlaybackStatus::Playing);
                let prio = music_app_priority(&id);
                candidates.push((s, id, name, playing, prio));
            }
            snap.available_sources = candidates
                .iter()
                .map(|(_, id, name, _, _)| (id.clone(), name.clone()))
                .collect();

            // Select preferred session, else playing music app, else playing any, else highest-priority app.
            let chosen_idx = preferred
                .as_deref()
                .and_then(|pref| candidates.iter().position(|(_, id, _, _, _)| id == pref))
                .or_else(|| {
                    candidates
                        .iter()
                        .enumerate()
                        .max_by_key(|(_, (_, _, _, playing, prio))| (*playing, *prio))
                        .map(|(idx, _)| idx)
                });

            if let Some(idx) = chosen_idx {
                let (sess, id, name, playing, _) = candidates.swap_remove(idx);
                if attached_id != id {
                    detach(&mut attached_session, &mut session_tokens);
                    let tx1 = event_tx.clone();
                    session_tokens.0 = sess
                        .MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                            let _ = tx1.send(WorkerCmd::Refresh);
                            Ok(())
                        }))
                        .ok();
                    let tx2 = event_tx.clone();
                    session_tokens.1 = sess
                        .PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                            let _ = tx2.send(WorkerCmd::Refresh);
                            Ok(())
                        }))
                        .ok();
                    let tx3 = event_tx.clone();
                    session_tokens.2 = sess
                        .TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                            let _ = tx3.send(WorkerCmd::Refresh);
                            Ok(())
                        }))
                        .ok();
                    attached_id = id.clone();
                    attached_session = Some(sess.clone());
                }

                snap.has_session = true;
                snap.source_id = id;
                snap.source_name = name;
                snap.playing = playing;

                let mut seek_enabled = false;
                if let Ok(info) = sess.GetPlaybackInfo()
                    && let Ok(ctrl) = info.Controls()
                {
                    snap.can_toggle = ctrl.IsPlayPauseToggleEnabled().unwrap_or(true);
                    snap.can_prev = ctrl.IsPreviousEnabled().unwrap_or(true);
                    snap.can_next = ctrl.IsNextEnabled().unwrap_or(true);
                    seek_enabled = ctrl.IsPlaybackPositionEnabled().unwrap_or(false);
                } else {
                    snap.can_toggle = true;
                    snap.can_prev = true;
                    snap.can_next = true;
                }

                if let Ok(tl) = sess.GetTimelineProperties() {
                    let mut pos = tl
                        .Position()
                        .map(|t| (t.duration.max(0) / 10_000) as u64)
                        .unwrap_or(0);
                    let end = tl
                        .EndTime()
                        .map(|t| (t.duration.max(0) / 10_000) as u64)
                        .unwrap_or(0);
                    let min_seek = tl.MinSeekTime().map(|t| t.duration.max(0)).unwrap_or(0);
                    let max_seek = tl.MaxSeekTime().map(|t| t.duration.max(0)).unwrap_or(0);
                    // Compensate SMTC Position by (now - LastUpdatedTime) while playing so
                    // mid-song attach and lyrics stay synced to the millisecond.
                    if playing
                        && end > 0
                        && let Ok(updated) = tl.LastUpdatedTime()
                        && updated.universal_time > 0
                    {
                        let now_ft = now_utc_filetime_100ns();
                        if now_ft > updated.universal_time {
                            let delta_ms = ((now_ft - updated.universal_time) / 10_000) as u64;
                            if delta_ms <= end.max(3_600_000) {
                                pos = pos.saturating_add(delta_ms).min(end);
                            }
                        }
                    }
                    snap.position_ms = pos;
                    snap.duration_ms = end;
                    snap.can_seek = seek_enabled && (max_seek > min_seek || end > 0);
                    snap.timeline_live = end > 0 && (pos > 0 || !playing);
                }

                if let Ok(op) = sess.TryGetMediaPropertiesAsync()
                    && let Ok(props) = op.join()
                {
                    snap.title = props.Title().map(|h| h.to_string_lossy()).unwrap_or_default();
                    snap.artist = props.Artist().map(|h| h.to_string_lossy()).unwrap_or_default();
                    snap.album = props
                        .AlbumTitle()
                        .map(|h| h.to_string_lossy())
                        .unwrap_or_default();
                    snap.track_key = format!("{}|{}|{}", snap.source_id, snap.title, snap.artist);

                    if cached_art_track == snap.track_key && cached_art.is_some() {
                        snap.artwork = cached_art.clone();
                        snap.backdrop_artwork = cached_backdrop.clone();
                    } else if let Ok(thumb) = props.Thumbnail()
                        && let Some((aw, ah, apx)) = read_thumbnail_wic(&thumb)
                    {
                        let bg = build_frosted_backdrop(aw, ah, &apx);
                        let art = (aw, ah, apx);
                        cached_art_track = snap.track_key.clone();
                        cached_art = Some(art.clone());
                        cached_backdrop = Some(bg.clone());
                        snap.artwork = Some(art);
                        snap.backdrop_artwork = Some(bg);
                    }
                }
                active = Some(sess);
            }
        }

        // QQ Music fallback when SMTC exposes no sessions (e.g. legacy QQ Music / SMTC disabled)
        if !snap.has_session
            && let Some((title, artist)) = probe_qqmusic_window()
        {
            snap.has_session = true;
            snap.source_id = "QQMusic.Window".into();
            snap.source_name = "QQ音乐".into();
            snap.title = title;
            snap.artist = artist;
            snap.can_toggle = true;
            snap.can_prev = true;
            snap.can_next = true;
            snap.track_key = format!("qqwin|{}|{}", snap.title, snap.artist);
            if cached_art_track == snap.track_key {
                snap.artwork = cached_art.clone();
                snap.backdrop_artwork = cached_backdrop.clone();
            }
        }

        snap.captured_at = Instant::now();
        let track_changed = !snap.title.is_empty() && snap.track_key != last_track_key;
        if track_changed || force_lyrics {
            last_track_key = snap.track_key.clone();
            let f_root = root.clone();
            let f_sink = sink.clone();
            let f_key = snap.track_key.clone();
            let f_title = snap.title.clone();
            let f_artist = snap.artist.clone();
            let f_dur = snap.duration_ms;
            let need_cover = snap.artwork.is_none();
            thread::Builder::new()
                .name("sirius-lyrics".into())
                .spawn(move || {
                    let res = lyrics::fetch_or_load(
                        &f_root,
                        &f_title,
                        &f_artist,
                        f_dur,
                        need_cover,
                        force_lyrics,
                    );
                    let fallback_art = res.cover_bytes.as_deref().and_then(decode_bytes_wic);
                    f_sink.send(Reply::Applet(AppletEvent::MediaLyrics {
                        track_key: f_key,
                        lyrics: res.lyrics,
                        fallback_art,
                    }));
                })
                .ok();
        }

        sink.send(Reply::Applet(AppletEvent::MediaState(snap)));
        active
    };

    let mut current_session = refresh(&preferred, false);
    let mut verify_seek_at: Option<Instant> = None;

    loop {
        // Block with 0 wakeups when SMTC session exists, unless waiting on a
        // post-seek verification check or polling for QQ Music window fallback.
        let timeout = if let Some(deadline) = verify_seek_at {
            Some(deadline.saturating_duration_since(Instant::now()))
        } else if current_session.is_none() {
            Some(Duration::from_secs(4))
        } else {
            None
        };
        let cmd = match timeout {
            Some(wait) => match rx.recv_timeout(wait) {
                Ok(c) => c,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    verify_seek_at = None;
                    WorkerCmd::Refresh
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            },
            None => match rx.recv() {
                Ok(c) => c,
                Err(_) => break,
            },
        };

        // Drain burst refreshes into one read
        let mut do_refresh = matches!(cmd, WorkerCmd::Refresh);
        let mut force_lyrics = false;
        let mut actions = Vec::new();
        match cmd {
            WorkerCmd::Quit => break,
            WorkerCmd::Refresh => {}
            WorkerCmd::Action(a) => actions.push(a),
        }
        while let Ok(next) = rx.try_recv() {
            match next {
                WorkerCmd::Quit => {
                    detach(&mut attached_session, &mut session_tokens);
                    if com_ok {
                        unsafe { RoUninitialize() };
                    }
                    return;
                }
                WorkerCmd::Refresh => do_refresh = true,
                WorkerCmd::Action(a) => actions.push(a),
            }
        }

        for action in actions {
            match action {
                MediaAction::TogglePlayPause => {
                    if let Some(s) = &current_session {
                        let _ = s.TryTogglePlayPauseAsync().and_then(|op| op.join());
                    } else {
                        send_media_key(VK_MEDIA_PLAY_PAUSE);
                    }
                    do_refresh = true;
                }
                MediaAction::Previous => {
                    if let Some(s) = &current_session {
                        let _ = s.TrySkipPreviousAsync().and_then(|op| op.join());
                    } else {
                        send_media_key(VK_MEDIA_PREV_TRACK);
                    }
                    do_refresh = true;
                }
                MediaAction::Next => {
                    if let Some(s) = &current_session {
                        let _ = s.TrySkipNextAsync().and_then(|op| op.join());
                    } else {
                        send_media_key(VK_MEDIA_NEXT_TRACK);
                    }
                    do_refresh = true;
                }
                MediaAction::SeekPermille(permille) => {
                    if let Some(s) = &current_session
                        && let Ok(tl) = s.GetTimelineProperties()
                    {
                        let min_seek = tl.MinSeekTime().map(|t| t.duration.max(0)).unwrap_or(0);
                        let max_seek = tl.MaxSeekTime().map(|t| t.duration.max(0)).unwrap_or(0);
                        let (base, span) = if max_seek > min_seek {
                            (min_seek, max_seek - min_seek)
                        } else {
                            let start = tl.StartTime().map(|t| t.duration.max(0)).unwrap_or(0);
                            let end = tl.EndTime().map(|t| t.duration.max(0)).unwrap_or(0);
                            (start, end.saturating_sub(start))
                        };
                        if span > 0 {
                            let target = base
                                + (span as i128 * i128::from(permille.min(1000)) / 1000) as i64;
                            let _ = s
                                .TryChangePlaybackPositionAsync(target)
                                .and_then(|op| op.join());
                            // Let SMTC TimelinePropertiesChanged confirm the seek naturally,
                            // with a 400ms fallback verification refresh instead of an immediate stale read.
                            verify_seek_at = Some(Instant::now() + Duration::from_millis(400));
                        }
                    }
                }
                MediaAction::SelectSource(src) => {
                    preferred = src;
                    do_refresh = true;
                }
                MediaAction::RefreshLyrics => {
                    force_lyrics = true;
                    do_refresh = true;
                }
            }
        }

        if do_refresh {
            verify_seek_at = None;
            current_session = refresh(&preferred, force_lyrics);
        }
    }

    detach(&mut attached_session, &mut session_tokens);
    if let Some(mgr) = &manager {
        for (kind, tok) in manager_tokens {
            if kind == 0 {
                let _ = mgr.RemoveSessionsChanged(tok);
            } else {
                let _ = mgr.RemoveCurrentSessionChanged(tok);
            }
        }
    }
    if com_ok {
        unsafe { RoUninitialize() };
    }
}

fn now_utc_filetime_100ns() -> i64 {
    let ft = unsafe { GetSystemTimeAsFileTime() };
    ((u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)) as i64
}

fn read_thumbnail_wic(thumb: &IRandomAccessStreamReference) -> Option<(u32, u32, Arc<IconPixels>)> {
    let stream = thumb.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > 8 * 1024 * 1024 {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    let loaded = reader.LoadAsync(size as u32).ok()?.join().ok()?;
    if loaded == 0 {
        return None;
    }
    let mut bytes = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    decode_bytes_wic(&bytes)
}

pub fn decode_bytes_wic(bytes: &[u8]) -> Option<(u32, u32, Arc<IconPixels>)> {
    if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 {
        return None;
    }
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = factory.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let mut w = 0u32;
        let mut h = 0u32;
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 || w > 8192 || h > 8192 {
            return None;
        }
        const MAX_DIM: u32 = 256;
        let (out_w, out_h, source): (u32, u32, IWICBitmapSource) = if w > MAX_DIM || h > MAX_DIM {
            let scale = (MAX_DIM as f32 / w.max(h) as f32).min(1.0);
            let nw = ((w as f32 * scale).round() as u32).max(1);
            let nh = ((h as f32 * scale).round() as u32).max(1);
            let scaler = factory.CreateBitmapScaler().ok()?;
            scaler
                .Initialize(&frame, nw, nh, WICBitmapInterpolationModeHighQualityCubic)
                .ok()?;
            (nw, nh, scaler.cast().ok()?)
        } else {
            (w, h, frame.cast().ok()?)
        };
        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &source,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        let stride = out_w.checked_mul(4)?;
        let total = (stride as usize).checked_mul(out_h as usize)?;
        let mut pixels = vec![0u8; total];
        converter
            .CopyPixels(std::ptr::null(), stride, &mut pixels)
            .ok()?;
        Some((out_w, out_h, Arc::new(IconPixels::from(pixels))))
    }
}

/// Generate a lightweight 48x48 heavily Gaussian-blurred (3-pass separable box blur)
/// frosted cover backdrop ONCE per track change. Upsampled smoothly with Direct2D
/// linear interpolation for zero per-frame blur shader overhead on both GPU & CPU.
pub fn build_frosted_backdrop(w: u32, h: u32, pixels: &[u8]) -> (u32, u32, Arc<IconPixels>) {
    const N: usize = 48;
    let sw = w.max(1) as usize;
    let sh = h.max(1) as usize;
    let mut buf = vec![[0.0f32; 3]; N * N];
    if pixels.len() >= sw * sh * 4 {
        for y in 0..N {
            let sy0 = y * sh / N;
            let sy1 = ((y + 1) * sh / N).max(sy0 + 1).min(sh);
            for x in 0..N {
                let sx0 = x * sw / N;
                let sx1 = ((x + 1) * sw / N).max(sx0 + 1).min(sw);
                let mut sum = [0.0f32; 3];
                let mut cnt = 0.0f32;
                for sy in sy0..sy1 {
                    for sx in sx0..sx1 {
                        let i = (sy * sw + sx) * 4;
                        sum[0] += pixels[i] as f32;
                        sum[1] += pixels[i + 1] as f32;
                        sum[2] += pixels[i + 2] as f32;
                        cnt += 1.0;
                    }
                }
                let inv = 1.0 / cnt.max(1.0);
                // Slight saturation vibrancy boost so frosted colors stay rich like QQ Music
                let (b, g, r) = (sum[0] * inv, sum[1] * inv, sum[2] * inv);
                let luma = 0.114 * b + 0.587 * g + 0.299 * r;
                let sat = 1.24;
                buf[y * N + x] = [
                    (luma + (b - luma) * sat).clamp(0.0, 255.0),
                    (luma + (g - luma) * sat).clamp(0.0, 255.0),
                    (luma + (r - luma) * sat).clamp(0.0, 255.0),
                ];
            }
        }
    }

    // 3-pass separable box blur (radius 6 on 48x48 ≈ ~45px Gaussian sigma on full panel)
    let mut tmp = vec![[0.0f32; 3]; N * N];
    let radius: isize = 6;
    for _ in 0..3 {
        // Horizontal
        for y in 0..N {
            for x in 0..N {
                let mut acc = [0.0f32; 3];
                let mut cnt = 0.0f32;
                for dx in -radius..=radius {
                    let nx = (x as isize + dx).clamp(0, (N - 1) as isize) as usize;
                    let p = buf[y * N + nx];
                    acc[0] += p[0];
                    acc[1] += p[1];
                    acc[2] += p[2];
                    cnt += 1.0;
                }
                tmp[y * N + x] = [acc[0] / cnt, acc[1] / cnt, acc[2] / cnt];
            }
        }
        // Vertical
        for y in 0..N {
            for x in 0..N {
                let mut acc = [0.0f32; 3];
                let mut cnt = 0.0f32;
                for dy in -radius..=radius {
                    let ny = (y as isize + dy).clamp(0, (N - 1) as isize) as usize;
                    let p = tmp[ny * N + x];
                    acc[0] += p[0];
                    acc[1] += p[1];
                    acc[2] += p[2];
                    cnt += 1.0;
                }
                buf[y * N + x] = [acc[0] / cnt, acc[1] / cnt, acc[2] / cnt];
            }
        }
    }

    let mut out = Vec::with_capacity(N * N * 4);
    for p in buf {
        out.push(p[0].round().clamp(0.0, 255.0) as u8);
        out.push(p[1].round().clamp(0.0, 255.0) as u8);
        out.push(p[2].round().clamp(0.0, 255.0) as u8);
        out.push(255);
    }
    (N as u32, N as u32, Arc::new(IconPixels::from(out)))
}

fn send_media_key(vk: VIRTUAL_KEY) {
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    ..Default::default()
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: KEYEVENTF_KEYUP,
                    ..Default::default()
                },
            },
        },
    ];
    unsafe {
        let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

fn probe_qqmusic_window() -> Option<(String, String)> {
    struct Probe {
        found: Option<(String, String)>,
    }
    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            let probe = &mut *(lparam.0 as *mut Probe);
            if probe.found.is_some() || !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            let len = GetWindowTextLengthW(hwnd);
            if !(3..=256).contains(&len) {
                return BOOL(1);
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 {
                return BOOL(1);
            }
            let Ok(proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return BOOL(1);
            };
            let mut path_buf = [0u16; 512];
            let mut size = path_buf.len() as u32;
            let is_qq = QueryFullProcessImageNameW(
                proc,
                PROCESS_NAME_WIN32,
                PWSTR(path_buf.as_mut_ptr()),
                &mut size,
            )
            .is_ok()
                && String::from_utf16_lossy(&path_buf[..size as usize])
                    .to_ascii_lowercase()
                    .ends_with("qqmusic.exe");
            let _ = CloseHandle(proc);
            if !is_qq {
                return BOOL(1);
            }
            let mut buf = vec![0u16; len as usize + 1];
            let n = GetWindowTextW(hwnd, &mut buf);
            let title = String::from_utf16_lossy(&buf[..n as usize]);
            if let Some(parsed) = parse_qqmusic_title(&title) {
                probe.found = Some(parsed);
                return BOOL(0);
            }
            BOOL(1)
        }
    }
    let mut probe = Probe { found: None };
    unsafe {
        let _ = EnumWindows(Some(callback), LPARAM((&raw mut probe) as isize));
    }
    probe.found
}

fn parse_qqmusic_title(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "QQ音乐" || trimmed.eq_ignore_ascii_case("QQMusic") {
        return None;
    }
    let stripped = trimmed
        .strip_suffix(" - QQ音乐")
        .or_else(|| trimmed.strip_suffix(" - QQMusic"))
        .unwrap_or(trimmed);
    if let Some((song, artist)) = stripped.split_once(" - ") {
        let song = song.trim();
        let artist = artist.trim();
        if !song.is_empty() {
            return Some((song.to_owned(), artist.to_owned()));
        }
    }
    (!stripped.is_empty()).then(|| (stripped.to_owned(), String::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_qqmusic_and_parses_window_title_fallback() {
        assert_eq!(friendly_source_name("QQMusic.exe"), "QQ音乐");
        assert_eq!(friendly_source_name("Tencent.QQMusic_123!App"), "QQ音乐");
        assert_eq!(friendly_source_name("Spotify.exe"), "Spotify");
        assert_eq!(
            parse_qqmusic_title("晴天 - 周杰伦 - QQ音乐"),
            Some(("晴天".into(), "周杰伦".into()))
        );
        assert_eq!(parse_qqmusic_title("QQ音乐"), None);
    }

    #[test]
    fn pending_seek_suppresses_stale_snapback_until_confirmed_or_track_changes() {
        let mut svc = MediaService::default();
        let base = MediaSnapshot {
            has_session: true,
            source_id: "Spotify.exe".into(),
            source_name: "Spotify".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            playing: false,
            can_seek: true,
            position_ms: 30_000,
            duration_ms: 200_000,
            timeline_live: true,
            track_key: "Spotify.exe|Song|Artist".into(),
            ..Default::default()
        };
        svc.apply_snapshot(base.clone());
        svc.apply_local_seek(500); // target = 100_000ms
        assert_eq!(svc.effective_position_ms(), 100_000);

        // Stale pre-seek SMTC snapshot arriving immediately must NOT snap back to 30_000ms
        svc.apply_snapshot(base.clone());
        assert_eq!(svc.effective_position_ms(), 100_000);

        // Confirmed seek snapshot near target clears pending_seek cleanly
        let mut confirmed = base.clone();
        confirmed.position_ms = 100_400;
        svc.apply_snapshot(confirmed);
        assert_eq!(svc.effective_position_ms(), 100_400);
        assert!(svc.pending_seek.is_none());

        // Non-seekable session ignores local seek
        let mut qq = base;
        qq.can_seek = false;
        qq.position_ms = 40_000;
        svc.apply_snapshot(qq);
        svc.apply_local_seek(750);
        assert_eq!(svc.effective_position_ms(), 40_000);
    }
}
