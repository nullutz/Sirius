//! Direct2D rendering for the immersive Music Player panel:
//! heavily frosted album-art backdrop, rotating vinyl record with circular cover
//! and tonearm, centered title + dynamically scaling multi-line synced lyrics,
//! and sleek bottom transport dock with live scrubbable progress bar.
use super::*;
use crate::{Icon, MediaHit, MediaView};
use sirius_i18n::t;
use windows::Win32::Graphics::Direct2D::{
    Common::{D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN},
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL, D2D1_BITMAP_BRUSH_PROPERTIES, D2D1_BRUSH_PROPERTIES,
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_ROUNDED_RECT, D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows_numerics::Vector2;

impl Canvas {
    /// Paint a heavily frosted album-art backdrop seamlessly across the entire
    /// rounded Music Player panel surface, with a theme-aware glass scrim.
    pub(super) fn draw_media_backdrop(
        &mut self,
        v: &View<'_>,
        l: &Layout,
        p: &Palette,
        art: Icon<'_>,
        radius: i32,
    ) {
        let Some(bitmap) = self.ensure_bitmap(art) else {
            return;
        };
        let panel_alpha = (f32::from(v.opacity) / 255.0).clamp(0.32, 1.0);
        let bounds = [1, 1, l.width - 1, l.height - 1];
        let bw = (bounds[2] - bounds[0]).max(1) as f32;
        let bh = (bounds[3] - bounds[1]).max(1) as f32;
        let (aw, ah) = (art.width as f32, art.height as f32);
        // Cover-fit the blurred bitmap across the panel without distortion.
        let scale = (bw / aw).max(bh / ah);
        let draw_w = aw * scale;
        let draw_h = ah * scale;
        let tx = bounds[0] as f32 + (bw - draw_w) * 0.5;
        let ty = bounds[1] as f32 + (bh - draw_h) * 0.5;
        let transform = Matrix3x2::scale(scale, scale) * Matrix3x2::translation(tx, ty);

        let brush_props = D2D1_BITMAP_BRUSH_PROPERTIES {
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
        };
        let base_props = D2D1_BRUSH_PROPERTIES {
            opacity: panel_alpha,
            transform,
        };
        let rounded = D2D1_ROUNDED_RECT {
            rect: rect(bounds),
            radiusX: radius as f32,
            radiusY: radius as f32,
        };
        unsafe {
            if let Ok(brush) =
                self.target
                    .CreateBitmapBrush(&bitmap, Some(&brush_props), Some(&base_props))
            {
                self.target.FillRoundedRectangle(&rounded, &brush);
            }
        }

        // Theme-matched frosted glass veil for crisp readability
        let veil = if v.dark {
            rgba(0x0b0f17, 0.56 * panel_alpha)
        } else {
            rgba(0xf4f7fc, 0.72 * panel_alpha)
        };
        self.surface(bounds, radius, Some(veil), Some(p.border));
    }

    pub(super) fn media(&mut self, v: &View<'_>, l: &Layout, p: &Palette, m: &MediaView<'_>) {
        let Some(ml) = &l.media else { return };
        let dip = |d| px(v.dpi, d);
        let has_bg = m.backdrop_artwork.is_some();

        // Sleek floating glass dock at the bottom of the panel
        if ml.dock_rect[3] > ml.dock_rect[1] {
            let dock_bg = if v.dark {
                rgba(0x070a10, if has_bg { 0.36 } else { 0.18 })
            } else {
                rgba(0xffffff, if has_bg { 0.42 } else { 0.28 })
            };
            let dock_border = if v.dark {
                rgba(0xffffff, if has_bg { 0.10 } else { 0.08 })
            } else {
                p.border
            };
            let dock_card = [
                ml.dock_rect[0] + dip(2),
                ml.dock_rect[1],
                ml.dock_rect[2] - dip(2),
                ml.dock_rect[3],
            ];
            self.surface(dock_card, dip(11), Some(dock_bg), Some(dock_border));
        }

        // 1. Left / Top: Rotating Vinyl Record with Synced Circular Cover & Tonearm
        self.draw_vinyl(v, p, m, ml);

        // 2. Right / Center: Track Title & Artist
        let title_ink = if m.has_session {
            if has_bg && v.dark {
                rgba(0xffffff, 0.96)
            } else {
                p.foreground
            }
        } else {
            p.muted
        };
        let sub_ink = if has_bg && v.dark {
            rgba(0xe5ecf8, 0.72)
        } else {
            p.muted
        };
        let title = if m.title.is_empty() {
            t("未在播放")
        } else {
            m.title
        };
        self.text(ml.title_rect, Font::BoldCenter, title, title_ink);

        if let Some(ar) = ml.artist_rect {
            let sub = if !m.artist.is_empty() {
                m.artist
            } else if !m.has_session {
                t("等待音乐播放器…")
            } else {
                m.album
            };
            self.text(ar, Font::SmallCenter, sub, sub_ink);
        }

        // 3. Right / Middle: Dynamically-Scaling Multi-Line Synced Lyrics
        if let Some(lr) = ml.lyrics_rect {
            self.draw_lyrics_column(v, p, m, lr, has_bg);
        }

        // 4. Bottom Dock: Source Pill + Lyrics Toggle + Transport Buttons + Draggable Progress Bar
        if let Some(sr) = ml.source_rect {
            let hovered = v.hover == Some(Hit::Media(MediaHit::Source));
            let pill_bg = if hovered {
                p.selection
            } else if has_bg && v.dark {
                rgba(0xffffff, 0.10)
            } else {
                p.hover
            };
            self.surface(sr, dip(11), Some(pill_bg), Some(p.border));
            let label = if m.sources_count > 1 {
                format!("{} ▾", m.source)
            } else {
                m.source.to_owned()
            };
            let pill_ink = if has_bg && v.dark {
                rgba(0xf4f7ff, 0.88)
            } else if hovered {
                p.accent
            } else {
                p.muted
            };
            self.text(inset(sr, dip(2)), Font::SmallCenter, &label, pill_ink);
        }

        if let Some(lt) = ml.lyrics_toggle {
            let hovered = v.hover == Some(Hit::Media(MediaHit::LyricsToggle));
            let fill = if hovered {
                Some(p.selection)
            } else if m.show_lyrics {
                Some(Color {
                    a: if v.dark { 0.28 } else { 0.16 },
                    ..p.accent
                })
            } else if has_bg && v.dark {
                Some(rgba(0xffffff, 0.08))
            } else {
                Some(p.hover)
            };
            let border = if m.show_lyrics {
                Some(p.accent)
            } else {
                Some(p.border)
            };
            self.surface(lt, dip(7), fill, border);
            self.text(
                lt,
                Font::SmallCenter,
                t("词"),
                if m.show_lyrics {
                    if has_bg && v.dark {
                        mix(p.accent, rgba(0xffffff, 1.0), 0.35)
                    } else {
                        p.accent
                    }
                } else {
                    sub_ink
                },
            );
        }

        // Transport Controls: Previous / Play-Pause / Next
        self.media_button(
            ml.prev_rect,
            "\u{e892}",
            false,
            m.can_prev,
            v.hover == Some(Hit::Media(MediaHit::Prev)),
            has_bg,
            v.dark,
            p,
        );
        self.media_button(
            ml.play_rect,
            if m.playing { "\u{e769}" } else { "\u{e768}" },
            true,
            m.can_toggle,
            v.hover == Some(Hit::Media(MediaHit::PlayPause)),
            has_bg,
            v.dark,
            p,
        );
        self.media_button(
            ml.next_rect,
            "\u{e893}",
            false,
            m.can_next,
            v.hover == Some(Hit::Media(MediaHit::Next)),
            has_bg,
            v.dark,
            p,
        );

        // Draggable Progress Bar & Timestamps
        if let Some(pr) = ml.progress_rect {
            let radius = ((pr[3] - pr[1]) / 2).max(1);
            let track_bg = if has_bg && v.dark {
                rgba(0xffffff, 0.22)
            } else {
                p.border
            };
            self.surface(pr, radius, Some(track_bg), None);

            let frac = if m.duration_ms > 0 {
                (m.position_ms as f64 / m.duration_ms as f64).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let fill_w = ((pr[2] - pr[0]) as f64 * frac).round() as i32;
            let bar_color = if has_bg && v.dark {
                mix(p.accent, rgba(0xffffff, 1.0), 0.25)
            } else {
                p.accent
            };
            if fill_w > 0 {
                self.surface(
                    [pr[0], pr[1], pr[0] + fill_w, pr[3]],
                    radius.min(fill_w / 2),
                    Some(bar_color),
                    None,
                );
            }

            // Only draw the draggable scrub thumb when the active player supports seeking
            if m.can_seek {
                let active_scrub =
                    m.scrubbing || matches!(v.hover, Some(Hit::Media(MediaHit::Progress(_))));
                let knob_x = (pr[0] + fill_w).clamp(pr[0], pr[2]) as f32;
                let knob_y = (pr[1] + pr[3]) as f32 * 0.5;
                let kr = dip(if m.scrubbing {
                    6
                } else if active_scrub {
                    5
                } else {
                    3
                }) as f32;
                unsafe {
                    if active_scrub {
                        self.brush.SetColor(&Color {
                            a: if m.scrubbing { 0.34 } else { 0.22 },
                            ..bar_color
                        });
                        self.target.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 {
                                    x: knob_x,
                                    y: knob_y,
                                },
                                radiusX: kr + dip(4) as f32,
                                radiusY: kr + dip(4) as f32,
                            },
                            &self.brush,
                        );
                    }
                    self.brush.SetColor(&if v.dark {
                        rgba(0xffffff, 0.96)
                    } else {
                        bar_color
                    });
                    self.target.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 {
                                x: knob_x,
                                y: knob_y,
                            },
                            radiusX: kr,
                            radiusY: kr,
                        },
                        &self.brush,
                    );
                    if v.dark {
                        self.brush.SetColor(&bar_color);
                        self.target.DrawEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 {
                                    x: knob_x,
                                    y: knob_y,
                                },
                                radiusX: kr,
                                radiusY: kr,
                            },
                            &self.brush,
                            1.2,
                            None,
                        );
                    }
                }
            }

            if let Some(tl) = ml.time_left {
                self.text(tl, Font::Small, &format_time(m.position_ms), sub_ink);
            }
            if let Some(tr) = ml.time_right {
                self.text(tr, Font::SmallCenter, &format_time(m.duration_ms), sub_ink);
            }
        }

        // Brief transient inline notice pill (e.g. when a player does not expose SMTC seek)
        if !m.notice.is_empty() && ml.dock_rect[1] > l.body[1] + dip(26) {
            let max_w = (ml.dock_rect[2] - ml.dock_rect[0] - dip(24)).max(dip(80));
            let pill_w = (m.notice.chars().count() as i32 * dip(11) + dip(24))
                .clamp(dip(120), max_w);
            let mid_x = (ml.dock_rect[0] + ml.dock_rect[2]) / 2;
            let pill = [
                mid_x - pill_w / 2,
                ml.dock_rect[1] - dip(25),
                mid_x + pill_w / 2,
                ml.dock_rect[1] - dip(4),
            ];
            let pill_bg = if v.dark {
                rgba(0x141923, 0.90)
            } else {
                rgba(0xffffff, 0.92)
            };
            self.surface(pill, dip(10), Some(pill_bg), Some(p.border));
            self.text(pill, Font::SmallCenter, m.notice, p.foreground);
        }
    }

    fn draw_lyrics_column(
        &self,
        v: &View<'_>,
        p: &Palette,
        m: &MediaView<'_>,
        lr: [i32; 4],
        has_bg: bool,
    ) {
        let dip = |d| px(v.dpi, d);
        let lh = (lr[3] - lr[1]).max(1);
        let inner_l = lr[0] + dip(4);
        let inner_r = (lr[2] - dip(4)).max(inner_l + 1);

        if m.lyric_lines.is_empty() {
            let hint_ink = if has_bg && v.dark {
                rgba(0xe0e8f5, 0.56)
            } else {
                p.muted
            };
            self.text(
                [inner_l, lr[1], inner_r, lr[3]],
                Font::SmallCenter,
                if m.has_session {
                    t("暂无同步歌词")
                } else {
                    t("播放音乐后将自动显示歌词")
                },
                hint_ink,
            );
            return;
        }

        // Dynamically choose how many lines fit in the current resized height!
        let base_step = dip(25).max(16);
        let visible = ((lh / base_step) as usize).clamp(1, 11);
        let step = (lh / visible as i32).max(dip(16));
        let total_h = step * visible as i32;
        let top_y = lr[1] + (lh - total_h) / 2;

        // Place current line around the upper-middle sweet spot (like QQ Music full view)
        let anchor = if visible <= 2 {
            0
        } else {
            ((visible * 36) / 100).clamp(1, visible - 2)
        };
        let cur_idx = m.lyric_current.unwrap_or(0).min(m.lyric_lines.len() - 1);

        let active_ink = if has_bg && v.dark {
            mix(p.accent, rgba(0xffffff, 1.0), 0.42)
        } else {
            p.accent
        };
        let other_base = if has_bg && v.dark {
            rgba(0xf0f4fc, 1.0)
        } else {
            p.foreground
        };

        unsafe {
            self.target
                .PushAxisAlignedClip(&rect(lr), D2D1_ANTIALIAS_MODE_ALIASED);
        }
        for slot in 0..visible {
            let signed_index = cur_idx as isize + (slot as isize - anchor as isize);
            if signed_index < 0 || signed_index as usize >= m.lyric_lines.len() {
                continue;
            }
            let text = m.lyric_lines[signed_index as usize];
            if text.is_empty() {
                continue;
            }
            let dist = slot.abs_diff(anchor);
            let y0 = top_y + slot as i32 * step;
            let row = [inner_l, y0, inner_r, y0 + step];
            if dist == 0 {
                self.text(row, Font::BoldCenter, text, active_ink);
            } else {
                let alpha = match dist {
                    1 => if v.dark { 0.68 } else { 0.62 },
                    2 => if v.dark { 0.48 } else { 0.44 },
                    3 => if v.dark { 0.32 } else { 0.30 },
                    _ => if v.dark { 0.20 } else { 0.18 },
                };
                self.text(
                    row,
                    if dist == 1 && step >= dip(22) {
                        Font::Center
                    } else {
                        Font::SmallCenter
                    },
                    text,
                    Color {
                        a: alpha,
                        ..other_base
                    },
                );
            }
        }
        unsafe {
            self.target.PopAxisAlignedClip();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn media_button(
        &self,
        bounds: [i32; 4],
        glyph: &str,
        primary: bool,
        enabled: bool,
        hovered: bool,
        has_bg: bool,
        dark: bool,
        p: &Palette,
    ) {
        let cx = (bounds[0] + bounds[2]) as f32 * 0.5;
        let cy = (bounds[1] + bounds[3]) as f32 * 0.5;
        let r = ((bounds[2] - bounds[0]).min(bounds[3] - bounds[1]) as f32) * 0.5;
        let ellipse = D2D1_ELLIPSE {
            point: Vector2 { x: cx, y: cy },
            radiusX: r,
            radiusY: r,
        };
        let fill = if primary {
            let base = if hovered && enabled {
                mix(p.accent, rgba(0xffffff, 1.0), 0.18)
            } else {
                p.accent
            };
            Some(if enabled {
                base
            } else {
                Color { a: 0.42, ..base }
            })
        } else if hovered && enabled {
            Some(if has_bg && dark {
                rgba(0xffffff, 0.20)
            } else {
                p.selection
            })
        } else if has_bg && dark {
            Some(rgba(0xffffff, 0.08))
        } else {
            Some(p.hover)
        };
        unsafe {
            if let Some(color) = fill {
                self.brush.SetColor(&color);
                self.target.FillEllipse(&ellipse, &self.brush);
            }
            if !primary {
                self.brush.SetColor(&if has_bg && dark {
                    rgba(0xffffff, 0.16)
                } else {
                    p.border
                });
                self.target.DrawEllipse(&ellipse, &self.brush, 1.0, None);
            }
        }
        let ink = if primary {
            super::widget::button_ink(p.accent)
        } else if enabled {
            if has_bg && dark {
                rgba(0xffffff, 0.92)
            } else {
                p.foreground
            }
        } else {
            Color {
                a: p.muted.a * 0.55,
                ..p.muted
            }
        };
        self.text(
            bounds,
            if primary { Font::Glyph } else { Font::SmallGlyph },
            glyph,
            ink,
        );
    }

    fn draw_vinyl(
        &mut self,
        v: &View<'_>,
        p: &Palette,
        m: &MediaView<'_>,
        ml: &crate::media::MediaLayout,
    ) {
        let dip = |d| px(v.dpi, d) as f32;
        let cx = ml.vinyl_center.0;
        let cy = ml.vinyl_center.1;
        let r = ml.vinyl_radius;
        let center = Vector2 { x: cx, y: cy };
        let angle = m.vinyl_angle_deg;

        unsafe {
            // Soft outer halo & drop shadow under the vinyl record
            let halo = D2D1_ELLIPSE {
                point: Vector2 {
                    x: cx,
                    y: cy + dip(2),
                },
                radiusX: r + dip(4),
                radiusY: r + dip(4),
            };
            self.brush
                .SetColor(&rgba(0x000000, if v.dark { 0.38 } else { 0.18 }));
            self.target.FillEllipse(&halo, &self.brush);

            // Translucent glass ring around the vinyl platter
            self.brush.SetColor(&rgba(0xffffff, if v.dark { 0.10 } else { 0.35 }));
            self.target.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: center,
                    radiusX: r + dip(2),
                    radiusY: r + dip(2),
                },
                &self.brush,
                dip(2).max(1.5),
                None,
            );

            // Matte vinyl LP body
            let disc = D2D1_ELLIPSE {
                point: center,
                radiusX: r,
                radiusY: r,
            };
            self.brush
                .SetColor(&rgba(if v.dark { 0x0e1016 } else { 0x161a22 }, 0.98));
            self.target.FillEllipse(&disc, &self.brush);

            // Outer rim bevel
            self.brush.SetColor(&rgba(0xffffff, 0.18));
            self.target.DrawEllipse(&disc, &self.brush, 1.0, None);

            // Concentric pressed vinyl grooves
            for (i, frac) in [0.92f32, 0.86, 0.80, 0.74, 0.68, 0.63].into_iter().enumerate() {
                let alpha = if i % 2 == 0 { 0.09 } else { 0.045 };
                self.brush.SetColor(&rgba(0xffffff, alpha));
                self.target.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: center,
                        radiusX: r * frac,
                        radiusY: r * frac,
                    },
                    &self.brush,
                    1.0,
                    None,
                );
            }

            // Static diagonal glossy light sheen across the spinning grooves
            if let Ok(factory) = self.target.GetFactory() {
                for (a0, a1) in [(-58.0f32, -16.0f32), (122.0f32, 164.0f32)] {
                    if let Ok(path) = factory.CreatePathGeometry()
                        && let Ok(sink) = path.Open()
                    {
                        let sheen_r = r * 0.79;
                        let rad0 = a0.to_radians();
                        let rad1 = a1.to_radians();
                        sink.BeginFigure(
                            Vector2 {
                                x: cx + sheen_r * rad0.cos(),
                                y: cy + sheen_r * rad0.sin(),
                            },
                            D2D1_FIGURE_BEGIN_HOLLOW,
                        );
                        sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: Vector2 {
                                x: cx + sheen_r * rad1.cos(),
                                y: cy + sheen_r * rad1.sin(),
                            },
                            size: D2D_SIZE_F {
                                width: sheen_r,
                                height: sheen_r,
                            },
                            rotationAngle: 0.0,
                            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                            arcSize: D2D1_ARC_SIZE_SMALL,
                        });
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        if sink.Close().is_ok() {
                            self.brush.SetColor(&rgba(0xffffff, 0.09));
                            self.target.DrawGeometry(&path, &self.brush, r * 0.22, None);
                        }
                    }
                }
            }

            // Subtle rotating groove highlight marker
            let marker_rad = angle.to_radians();
            let mr = r * 0.83;
            self.brush.SetColor(&Color { a: 0.34, ..p.accent });
            self.target.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        x: cx + mr * marker_rad.cos(),
                        y: cy + mr * marker_rad.sin(),
                    },
                    radiusX: (r * 0.032).max(1.5),
                    radiusY: (r * 0.032).max(1.5),
                },
                &self.brush,
            );
        }

        // Center circular album art label (58% of vinyl radius)
        let label_r = (r * 0.58).max(dip(14));
        let label_ellipse = D2D1_ELLIPSE {
            point: center,
            radiusX: label_r,
            radiusY: label_r,
        };
        let drew_art = m
            .artwork
            .is_some_and(|art| self.fill_rotated_art(art, center, label_r, angle));

        unsafe {
            if !drew_art {
                self.brush
                    .SetColor(&mix(p.accent, rgba(0x181c26, 1.0), 0.35));
                self.target.FillEllipse(&label_ellipse, &self.brush);
                self.brush.SetColor(&rgba(0xffffff, 0.16));
                self.target.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: center,
                        radiusX: label_r * 0.72,
                        radiusY: label_r * 0.72,
                    },
                    &self.brush,
                    1.0,
                    None,
                );
                self.target
                    .SetTransform(&Matrix3x2::rotation_around(angle, center));
                let box_r = (label_r * 0.72) as i32;
                self.text(
                    [
                        cx as i32 - box_r,
                        cy as i32 - box_r,
                        cx as i32 + box_r,
                        cy as i32 + box_r,
                    ],
                    Font::LargeGlyph,
                    "\u{e8d6}",
                    super::widget::button_ink(p.accent),
                );
                self.target.SetTransform(&Matrix3x2::identity());
            }

            // Crisp ring framing the album cover label
            self.brush.SetColor(&Color { a: 0.70, ..p.accent });
            self.target
                .DrawEllipse(&label_ellipse, &self.brush, dip(1).max(1.0), None);

            // Classic vinyl center spindle hole (only over real cover art)
            if drew_art {
                let spindle_r = (r * 0.09).clamp(dip(3), dip(7));
                let spindle = D2D1_ELLIPSE {
                    point: center,
                    radiusX: spindle_r,
                    radiusY: spindle_r,
                };
                self.brush
                    .SetColor(&rgba(if v.dark { 0x161920 } else { 0xf4f7fb }, 0.96));
                self.target.FillEllipse(&spindle, &self.brush);
                self.brush.SetColor(&rgba(0xffffff, 0.35));
                self.target.DrawEllipse(&spindle, &self.brush, 1.0, None);
            }

            // Minimalist turntable tonearm
            if r >= dip(30) {
                let pivot = Vector2 {
                    x: cx + r * 0.88,
                    y: cy - r * 0.76,
                };
                let arm_deg: f32 = if m.playing { 108.0 } else { 84.0 };
                let arm_rad = arm_deg.to_radians();
                let elbow = Vector2 {
                    x: pivot.x + r * 0.74 * arm_rad.cos(),
                    y: pivot.y + r * 0.74 * arm_rad.sin(),
                };
                let head_rad = (arm_deg + 24.0).to_radians();
                let tip = Vector2 {
                    x: elbow.x + r * 0.24 * head_rad.cos(),
                    y: elbow.y + r * 0.24 * head_rad.sin(),
                };
                let arm_w = (r * 0.045).clamp(1.6, 3.2);
                self.brush
                    .SetColor(&rgba(if v.dark { 0xdce4f0 } else { 0x5c6678 }, 0.86));
                self.target.DrawLine(pivot, elbow, &self.brush, arm_w, None);
                self.brush.SetColor(&p.accent);
                self.target
                    .DrawLine(elbow, tip, &self.brush, arm_w * 1.45, None);
                let pivot_r = (r * 0.105).clamp(3.0, 7.5);
                self.brush
                    .SetColor(&rgba(if v.dark { 0x262b36 } else { 0x3b4252 }, 0.96));
                self.target.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: pivot,
                        radiusX: pivot_r,
                        radiusY: pivot_r,
                    },
                    &self.brush,
                );
                self.brush.SetColor(&rgba(0xffffff, 0.35));
                self.target.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: pivot,
                        radiusX: pivot_r,
                        radiusY: pivot_r,
                    },
                    &self.brush,
                    1.0,
                    None,
                );
            }
        }
    }

    fn fill_rotated_art(
        &mut self,
        art: Icon<'_>,
        center: Vector2,
        radius: f32,
        angle_deg: f32,
    ) -> bool {
        let Some(bitmap) = self.ensure_bitmap(art) else {
            return false;
        };
        let (w, h) = (art.width as f32, art.height as f32);
        let side = w.min(h).max(1.0);
        let scale = (radius * 2.0) / side;
        let transform = Matrix3x2::translation(-w * 0.5, -h * 0.5)
            * Matrix3x2::scale(scale, scale)
            * Matrix3x2::rotation(angle_deg)
            * Matrix3x2::translation(center.x, center.y);

        let brush_props = D2D1_BITMAP_BRUSH_PROPERTIES {
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
        };
        let base_props = D2D1_BRUSH_PROPERTIES {
            opacity: 1.0,
            transform,
        };
        unsafe {
            let Ok(brush) =
                self.target
                    .CreateBitmapBrush(&bitmap, Some(&brush_props), Some(&base_props))
            else {
                return false;
            };
            self.target.FillEllipse(
                &D2D1_ELLIPSE {
                    point: center,
                    radiusX: radius,
                    radiusY: radius,
                },
                &brush,
            );
            true
        }
    }
}

fn format_time(ms: u64) -> String {
    let total_secs = ms / 1000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins:02}:{secs:02}")
}
