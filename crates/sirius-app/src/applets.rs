//! Ephemeral runtime state and services for specialized Sirius applet panels
//! (Music Player and Perpetual Calendar). Kept strictly outside `Workspace`
//! so live playback, vinyl animation, lyrics, and calendar sync never trigger
//! workspace JSON writes or pollute the layout undo stack.
pub mod calendar;
pub mod ics;
pub mod lunar;
pub mod lyrics;
pub mod media;
pub mod ui;

use crate::{
    jobs::Sink,
    model::{Id, Kind, Workspace},
};
use sirius_core::IconPixels;
use std::{collections::HashMap, path::PathBuf, sync::Arc};

pub enum AppletEvent {
    MediaState(media::MediaSnapshot),
    MediaLyrics {
        track_key: String,
        lyrics: lyrics::ParsedLyrics,
        fallback_art: Option<(u32, u32, Arc<IconPixels>)>,
    },
    CalendarSynced {
        updates: Vec<(String, Option<String>, Option<String>, Vec<ics::ParsedIcsEvent>)>,
        errors: Vec<String>,
    },
}

pub struct Applets {
    pub media: media::MediaService,
    pub calendar: calendar::CalendarService,
    pub calendar_states: HashMap<Id, calendar::PanelCalendarState>,
    pub media_timer_active: bool,
    pub calendar_sync_armed: bool,
}

impl Applets {
    pub fn new(root: PathBuf) -> Self {
        Self {
            media: media::MediaService::default(),
            calendar: calendar::CalendarService::new(root),
            calendar_states: HashMap::new(),
            media_timer_active: false,
            calendar_sync_armed: false,
        }
    }

    pub fn sync_services(&mut self, workspace: &Workspace, root: &PathBuf, sink: &Sink, diagnostic: bool) {
        if diagnostic {
            return;
        }
        let media_cfg = workspace.panels.iter().find_map(|p| match &p.kind {
            Kind::MediaPlayer(cfg) => Some(cfg),
            _ => None,
        });
        if let Some(cfg) = media_cfg {
            self.media
                .ensure_started(root.clone(), sink.clone(), cfg.preferred_source.clone());
        } else {
            self.media.stop();
        }

        let has_calendar = workspace
            .panels
            .iter()
            .any(|p| matches!(p.kind, Kind::Calendar(_)));
        if has_calendar {
            self.calendar.ensure_loaded();
        }
        self.calendar_states
            .retain(|id, _| workspace.panel(*id).is_some_and(|p| matches!(p.kind, Kind::Calendar(_))));
    }

    pub fn calendar_state_mut(&mut self, id: Id) -> &mut calendar::PanelCalendarState {
        self.calendar_states.entry(id).or_default()
    }

    pub fn stop(&mut self) {
        self.media.stop();
    }
}
