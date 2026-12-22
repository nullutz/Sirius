//! Adaptive layout and hit geometry for the specialized Music Player panel:
//! Left rotating vinyl disc, heavily frosted album-art backdrop, right title +
//! dynamically-scaling multi-line synced lyrics, and bottom transport/progress dock.
use crate::{Icon, layout::px};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaHit {
    Vinyl,
    Source,
    Prev,
    PlayPause,
    Next,
    Progress(u16), // 0..=1000 permille (when can_seek is true)
    ProgressReadOnly,
    LyricsToggle,
}

#[derive(Clone, Copy, Default)]
pub struct MediaView<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
    pub source: &'a str,
    pub sources_count: usize,
    pub playing: bool,
    pub has_session: bool,
    pub vinyl_angle_deg: f32,
    pub artwork: Option<Icon<'a>>,
    pub backdrop_artwork: Option<Icon<'a>>,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub can_seek: bool,
    pub scrubbing: bool,
    pub notice: &'a str,
    pub show_lyrics: bool,
    pub lyric_lines: &'a [&'a str],
    pub lyric_current: Option<usize>,
    pub can_prev: bool,
    pub can_next: bool,
    pub can_toggle: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct MediaLayout {
    pub dock_rect: [i32; 4],
    pub vinyl_center: (f32, f32),
    pub vinyl_radius: f32,
    pub source_rect: Option<[i32; 4]>,
    pub title_rect: [i32; 4],
    pub artist_rect: Option<[i32; 4]>,
    pub lyrics_rect: Option<[i32; 4]>,
    pub progress_rect: Option<[i32; 4]>,
    pub progress_hit: Option<[i32; 4]>,
    pub can_seek: bool,
    pub time_left: Option<[i32; 4]>,
    pub time_right: Option<[i32; 4]>,
    pub prev_rect: [i32; 4],
    pub play_rect: [i32; 4],
    pub next_rect: [i32; 4],
    pub lyrics_toggle: Option<[i32; 4]>,
}

impl MediaLayout {
    pub fn compute(body: [i32; 4], dpi: u32, view: &MediaView<'_>) -> Self {
        let dip = |d| px(dpi, d);
        let pad_x = dip(14);
        let area = [
            body[0] + pad_x,
            body[1] + dip(4),
            (body[2] - pad_x).max(body[0] + pad_x + 1),
            (body[3] - dip(4)).max(body[1] + dip(4) + 1),
        ];
        let w = (area[2] - area[0]).max(1);
        let h = (area[3] - area[1]).max(1);
        let scale = dpi.clamp(48, 768) as i32;
        let w_dip = w * 96 / scale;
        let h_dip = h * 96 / scale;

        // 1. Bottom Control Dock (spans full width: transport buttons + draggable progress bar)
        let compact_dock = h_dip < 150;
        let has_duration = view.duration_ms > 0;
        let play_d = dip(if compact_dock { 32 } else { 38 });
        let side_d = dip(if compact_dock { 26 } else { 30 });
        let btn_gap = dip(if w_dip < 260 { 8 } else { 14 });
        let prog_band = if has_duration { dip(20) } else { dip(4) };
        let dock_h = play_d + prog_band + dip(if compact_dock { 8 } else { 14 });
        let dock_top = (area[3] - dock_h).max(area[1] + dip(36));
        let dock_rect = [body[0], dock_top, body[2], body[3]];

        let ctrl_y = dock_top + dip(if compact_dock { 4 } else { 7 });
        let mid_x = (area[0] + area[2]) / 2;
        let play_rect = [
            mid_x - play_d / 2,
            ctrl_y,
            mid_x + play_d / 2,
            ctrl_y + play_d,
        ];
        let side_y = ctrl_y + (play_d - side_d) / 2;
        let prev_rect = [
            play_rect[0] - btn_gap - side_d,
            side_y,
            play_rect[0] - btn_gap,
            side_y + side_d,
        ];
        let next_rect = [
            play_rect[2] + btn_gap,
            side_y,
            play_rect[2] + btn_gap + side_d,
            side_y + side_d,
        ];

        // Subtle left source pill & right lyrics toggle on the bottom dock
        let pill_h = dip(22);
        let pill_y = ctrl_y + (play_d - pill_h) / 2;
        let left_room = prev_rect[0] - area[0] - dip(8);
        let source_rect = (!view.source.is_empty() && left_room >= dip(54)).then_some([
            area[0],
            pill_y,
            area[0] + left_room.min(dip(106)),
            pill_y + pill_h,
        ]);
        let right_room = area[2] - next_rect[2] - dip(8);
        let lyrics_toggle = (right_room >= dip(26)).then_some([
            area[2] - dip(28),
            pill_y,
            area[2],
            pill_y + pill_h,
        ]);

        // Draggable progress bar row at the bottom of the dock
        let (progress_rect, progress_hit, time_left, time_right) = if has_duration {
            let py = ctrl_y + play_d + dip(if compact_dock { 7 } else { 10 });
            let bar_h = dip(4).max(3);
            let show_times = w_dip >= 220;
            let time_w = if show_times { dip(40) } else { 0 };
            let bar_l = area[0] + if show_times { time_w + dip(6) } else { dip(2) };
            let bar_r = (area[2] - if show_times { time_w + dip(6) } else { dip(2) })
                .max(bar_l + dip(24));
            let pr = [bar_l, py, bar_r, py + bar_h];
            let ph = [bar_l - dip(6), py - dip(8), bar_r + dip(6), py + bar_h + dip(8)];
            let tl = show_times.then_some([area[0], py - dip(6), area[0] + time_w, py + dip(10)]);
            let tr = show_times.then_some([area[2] - time_w, py - dip(6), area[2], py + dip(10)]);
            (Some(pr), Some(ph), tl, tr)
        } else {
            (None, None, None, None)
        };

        // 2. Main Stage (above the bottom dock)
        let stage = [area[0], area[1], area[2], (dock_top - dip(6)).max(area[1] + 1)];
        let sw = (stage[2] - stage[0]).max(1);
        let sh = (stage[3] - stage[1]).max(1);
        let sh_dip = sh * 96 / scale;

        // Narrow tall layout -> Vinyl centered on top, title + dynamic lyrics below
        let stacked = w_dip < 285 && sh_dip >= 125;
        if stacked {
            let max_d = if view.show_lyrics && sh_dip >= 195 {
                (sw - dip(24)).min(sh * 38 / 100).clamp(dip(56), dip(136))
            } else {
                (sw - dip(24)).min(sh * 58 / 100).clamp(dip(56), dip(160))
            };
            let r = max_d as f32 * 0.5;
            let cx = (stage[0] + stage[2]) as f32 * 0.5;
            let cy = stage[1] as f32 + dip(4) as f32 + r;
            let mut y = (cy + r).round() as i32 + dip(8);

            let title_h = dip(22);
            let title_rect = [stage[0], y, stage[2], (y + title_h).min(stage[3])];
            y += title_h;

            let artist_h = dip(17);
            let artist_rect = (y + artist_h <= stage[3]).then(|| {
                let r = [stage[0], y, stage[2], y + artist_h];
                y += artist_h + dip(4);
                r
            });

            let lyrics_rect = (view.show_lyrics && stage[3] - y >= dip(22))
                .then_some([stage[0], y + dip(2), stage[2], stage[3]]);

            return Self {
                dock_rect,
                vinyl_center: (cx, cy),
                vinyl_radius: r,
                source_rect,
                title_rect,
                artist_rect,
                lyrics_rect,
                progress_rect,
                progress_hit,
                can_seek: view.can_seek,
                time_left,
                time_right,
                prev_rect,
                play_rect,
                next_rect,
                lyrics_toggle,
            };
        }

        // 3. Signature Immersive Split Stage (matching reference design):
        //    Left: Spinning Vinyl Record | Right: Centered Title + Artist + Multi-Line Scrolling Lyrics
        let left_w = (sw * 43 / 100).clamp(dip(84), dip(270));
        let max_vinyl = (left_w - dip(16))
            .min(sh - dip(8))
            .clamp(dip(52), dip(236));
        let r = max_vinyl as f32 * 0.5;
        let cx = stage[0] as f32 + (left_w as f32) * 0.5;
        let cy = (stage[1] + stage[3]) as f32 * 0.5;

        let right_l = stage[0] + left_w + dip(8);
        let right_r = stage[2];
        let title_h = dip(if sh_dip >= 180 { 26 } else { 22 });
        let artist_h = dip(18);
        let header_h = title_h + artist_h + dip(4);

        let want_lyrics = view.show_lyrics && sh - header_h >= dip(26);
        let (title_rect, artist_rect, lyrics_rect) = if want_lyrics {
            let top_pad = dip(if sh_dip >= 220 { 10 } else { 2 });
            let y0 = stage[1] + top_pad;
            let tr = [right_l, y0, right_r, y0 + title_h];
            let ar = [right_l, tr[3], right_r, tr[3] + artist_h];
            let ly_top = ar[3] + dip(if sh_dip >= 190 { 10 } else { 4 });
            let lr = (stage[3] - ly_top >= dip(18))
                .then_some([right_l, ly_top, right_r, stage[3]]);
            (tr, Some(ar), lr)
        } else {
            // Vertically center title + artist cleanly when lyrics are hidden or panel is very short
            let y0 = (stage[1] + stage[3] - header_h) / 2;
            let tr = [right_l, y0, right_r, y0 + title_h];
            let ar = (tr[3] + artist_h <= stage[3] + dip(2))
                .then_some([right_l, tr[3] + dip(2), right_r, tr[3] + dip(2) + artist_h]);
            (tr, ar, None)
        };

        Self {
            dock_rect,
            vinyl_center: (cx, cy),
            vinyl_radius: r,
            source_rect,
            title_rect,
            artist_rect,
            lyrics_rect,
            progress_rect,
            progress_hit,
            can_seek: view.can_seek,
            time_left,
            time_right,
            prev_rect,
            play_rect,
            next_rect,
            lyrics_toggle,
        }
    }

    pub fn progress_permille(&self, x: i32) -> Option<u16> {
        let pr = self.progress_rect?;
        let span = (pr[2] - pr[0]).max(1);
        let frac = ((x - pr[0]).clamp(0, span) as u32 * 1000 / span as u32).min(1000);
        Some(frac as u16)
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<MediaHit> {
        let in_rect = |r: [i32; 4]| (r[0]..r[2]).contains(&x) && (r[1]..r[3]).contains(&y);
        let in_circle = |r: [i32; 4]| {
            let cx = (r[0] + r[2]) as f32 * 0.5;
            let cy = (r[1] + r[3]) as f32 * 0.5;
            let rad = ((r[2] - r[0]).min(r[3] - r[1]) as f32) * 0.5 + 2.0;
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            dx * dx + dy * dy <= rad * rad
        };

        if in_circle(self.play_rect) {
            return Some(MediaHit::PlayPause);
        }
        if in_circle(self.prev_rect) {
            return Some(MediaHit::Prev);
        }
        if in_circle(self.next_rect) {
            return Some(MediaHit::Next);
        }
        if let Some(ph) = self.progress_hit
            && in_rect(ph)
        {
            if self.can_seek {
                return self.progress_permille(x).map(MediaHit::Progress);
            }
            return Some(MediaHit::ProgressReadOnly);
        }
        if let Some(sr) = self.source_rect
            && in_rect(sr)
        {
            return Some(MediaHit::Source);
        }
        if let Some(lt) = self.lyrics_toggle
            && in_rect(lt)
        {
            return Some(MediaHit::LyricsToggle);
        }
        let dx = x as f32 - self.vinyl_center.0;
        let dy = y as f32 - self.vinyl_center.1;
        if dx * dx + dy * dy <= self.vinyl_radius * self.vinyl_radius {
            return Some(MediaHit::Vinyl);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_layout_scales_lyrics_dynamically_and_exposes_scrub_permille() {
        let lines = ["行1", "行2", "行3", "行4", "行5", "行6", "行7"];
        let view = MediaView {
            title: "大风吹 (Live)",
            artist: "刘惜君/王赫野",
            source: "QQ音乐",
            playing: true,
            has_session: true,
            position_ms: 42_000,
            duration_ms: 223_000,
            can_seek: true,
            show_lyrics: true,
            lyric_lines: &lines,
            lyric_current: Some(2),
            can_prev: true,
            can_next: true,
            can_toggle: true,
            ..Default::default()
        };
        let small = MediaLayout::compute([0, 36, 380, 220], 96, &view);
        let large = MediaLayout::compute([0, 36, 720, 440], 96, &view);
        let sl = small.lyrics_rect.unwrap();
        let ll = large.lyrics_rect.unwrap();
        assert!(ll[3] - ll[1] > sl[3] - sl[1], "lyrics height must grow when panel grows");
        assert!(large.vinyl_radius > small.vinyl_radius, "vinyl must scale with panel size");

        // Progress bar hit & permille clamping
        let pr = large.progress_rect.unwrap();
        assert_eq!(large.progress_permille(pr[0] - 50), Some(0));
        assert_eq!(large.progress_permille(pr[2] + 50), Some(1000));
        let mid_x = (pr[0] + pr[2]) / 2;
        let mid_y = (pr[1] + pr[3]) / 2;
        assert!(matches!(
            large.hit(mid_x, mid_y),
            Some(MediaHit::Progress(495..=505))
        ));
    }
}
