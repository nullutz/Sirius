//! Pixel correctness and paired timings. The timers include view assembly
//! and submission, not the Shell worker or physical screen presentation.
use super::*;
use sirius_core::IconPixels;
use std::time::Instant;

#[test]
fn dimensions_and_replacements_must_have_different_texture_keys() {
    let pixels = IconPixels::from(SWATCH.to_le_bytes().repeat(16 * 16));
    let expected = Icon::new(16, 16, &pixels).texture_key();
    assert_eq!(Icon::cached(16, 16, &pixels).texture_key(), expected);
    assert_ne!(Icon::cached(8, 32, &pixels).texture_key(), expected);
    let changed = IconPixels::from((SWATCH + 1).to_le_bytes().repeat(16 * 16));
    assert_ne!(Icon::cached(16, 16, &changed).texture_key(), expected);
}

#[test]
#[ignore = "paired Direct2D submissions on a non-input desktop"]
fn private_cached_icon_scroll() -> Result<()> {
    isolated(|| {
        let win = Window::create()?;
        let names: Vec<_> = (0..100).map(|i| format!("设计归档 {i}.pdf")).collect();
        for (dpi, icon_size, width, height) in [(96, 36, 330, 274), (192, 72, 1060, 804)] {
            let side = icon_size * dpi / 96;
            let images: Vec<_> = (0..100)
                .map(|i| {
                    let img =
                        IconPixels::from((SWATCH + i).to_le_bytes().repeat((side * side) as usize));
                    img.fingerprint();
                    img
                })
                .collect();
            let view = View {
                width,
                height,
                icon_size,
                dpi,
                title: "文档",
                total_items: names.len(),
                ..Default::default()
            };
            let layout = view.layout();
            for hardware in [true, false] {
                let mut render = Renderer::default();
                for (trial, cached) in [false, true, true, false].into_iter().enumerate() {
                    let mut times = Vec::new();
                    for tick in 0..100 {
                        let viewport = View {
                            scroll: tick * layout.row_height / 7 % layout.max_scroll,
                            ..view
                        };
                        let start = Instant::now();
                        let range = viewport.layout().visible();
                        let offset = range.start;
                        let items: Vec<_> = range
                            .map(|i| Item {
                                name: &names[i],
                                icon: Some(if cached {
                                    Icon::cached(side, side, &images[i])
                                } else {
                                    Icon::new(side, side, &images[i])
                                }),
                                ..Default::default()
                            })
                            .collect();
                        let frame = View {
                            items: &items,
                            items_offset: offset,
                            ..viewport
                        };
                        render.paint(win.0, &frame, hardware)?;
                        let elapsed = start.elapsed();
                        assert_eq!(render.hardware(), hardware);
                        if tick >= 10 {
                            times.push(elapsed.as_nanos());
                        }
                    }
                    times.sort_unstable();
                    eprintln!(
                        "SIRIUS_TEXTURE dpi={dpi} gpu={hardware} trial={trial} cached={cached} n={} median_ns={} p95_ns={}",
                        times.len(),
                        times[44],
                        times[85]
                    );
                }
            }
        }
        Ok(())
    })
}
