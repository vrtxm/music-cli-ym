use crate::app::App;
use crate::core::types::{CoverMode, GlyphPalette, TransportState, format_time_ms};
use crate::ui::art_widget::AsciiFrameWidget;
use crate::ui::cover_pane::request_cover;
use crate::ui::hitboxes::HitAction;
use crate::ui::icons::{cells, fit_cells};
use crate::ui::terminal_graphics::Surface;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

pub fn draw(frame: &mut Frame, app: &mut App, area: Rect) {
    if area.width < 52 {
        draw_narrow(frame, app, area);
        return;
    }
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(area);
    let cols = Layout::horizontal([
        Constraint::Length(4),
        Constraint::Min(1),
        Constraint::Length(5),
        Constraint::Length(5),
        Constraint::Length(5),
        Constraint::Length(10),
        Constraint::Length(11),
    ])
    .split(rows[1]);
    let muted = Style::new().fg(Color::Rgb(153, 165, 187));
    let show_cover = app.config.glyph_palette == GlyphPalette::Pixel
        && app.current_track().is_some()
        && cols[0].width == 4
        && rows[0].height == 1;
    let divider = if show_cover {
        Rect::new(rows[0].x + 4, rows[0].y, rows[0].width - 4, rows[0].height)
    } else {
        rows[0]
    };
    frame.render_widget(
        Paragraph::new("─".repeat(usize::from(divider.width)))
            .style(Style::new().fg(Color::Rgb(56, 64, 82))),
        divider,
    );
    if show_cover {
        let rect = cols[0].union(Rect {
            width: cols[0].width,
            ..rows[0]
        });
        if !request_cover(app, rect, Surface::Compact, CoverMode::StaticGlow) {
            app.cover.render(
                rect.width.into(),
                rect.height.into(),
                CoverMode::StaticGlow,
                GlyphPalette::HalfBlock,
                0.0,
                None,
            );
            frame.render_widget(
                AsciiFrameWidget {
                    frame: &app.cover.frame,
                },
                rect,
            );
        }
    } else {
        frame.render_widget(
            Paragraph::new(" ♪ ")
                .style(Style::new().fg(Color::LightRed).bg(Color::Rgb(65, 34, 50))),
            cols[0],
        );
    }
    let label = app.current_track().map_or_else(
        || "Нет активного трека".to_owned(),
        |track| {
            let heart = app
                .queue
                .current()
                .and_then(|entry| match &entry.source {
                    crate::core::queue::QueueSource::Yandex(track) => {
                        Some(if track.liked == Some(true) {
                            "♥ "
                        } else {
                            "♡ "
                        })
                    }
                    _ => None,
                })
                .unwrap_or("");
            format!("{heart}{} · {}", track.title, track.artist)
        },
    );
    frame.render_widget(
        Paragraph::new(fit_cells(&label, cols[1].width))
            .style(Style::new().add_modifier(Modifier::BOLD)),
        cols[1],
    );
    let play = if app.snapshot.state == TransportState::Playing {
        " Ⅱ "
    } else {
        " ▶ "
    };
    for (rect, label, action) in [
        (cols[2], " |‹ ", HitAction::Previous),
        (cols[3], play, HitAction::PlayPause),
        (cols[4], " ›| ", HitAction::Next),
        (
            cols[5],
            &format!(" ♪ {:>3}%", (app.config.volume * 100.0).round()),
            HitAction::Volume,
        ),
        (cols[6], " Плеер ↗ ", HitAction::PlayerView),
    ] {
        frame.render_widget(Paragraph::new(label).style(muted), rect);
        app.hitboxes.add(rect, action);
    }

    let duration = app.snapshot.duration_ms.filter(|&ms| ms > 0);
    let time = if let Some(duration) = duration {
        format!(
            "{} / {}",
            format_time_ms(app.snapshot.position_ms),
            format_time_ms(duration)
        )
    } else if app.snapshot.track_id.is_some() {
        format_time_ms(app.snapshot.position_ms)
    } else {
        "–:––".into()
    };
    let time_width = (time.len() + 2) as u16;
    let [time_area, progress] =
        Layout::horizontal([Constraint::Length(time_width), Constraint::Min(0)]).areas(rows[2]);
    frame.render_widget(Paragraph::new(time).style(muted), time_area);
    let width = usize::from(progress.width);
    let filled = duration.map_or(0, |duration| {
        ((app.snapshot.position_ms.min(duration) as u128 * width as u128) / duration as u128)
            as usize
    });
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("━".repeat(filled), Style::new().fg(Color::LightRed)),
            Span::styled("─".repeat(width - filled), muted),
        ])),
        progress,
    );
    if app.snapshot.seekable && duration.is_some() {
        app.hitboxes.add(progress, HitAction::Progress);
    }
}

pub fn height_for_width(width: u16) -> u16 {
    if width < 52 { 4 } else { 3 }
}

fn draw_narrow(frame: &mut Frame, app: &mut App, area: Rect) {
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(area);
    let muted = Style::new().fg(Color::Rgb(153, 165, 187));
    frame.render_widget(
        Paragraph::new("─".repeat(usize::from(rows[0].width)))
            .style(Style::new().fg(Color::Rgb(56, 64, 82))),
        rows[0],
    );

    let label = app.current_track().map_or_else(
        || "Нет активного трека".to_owned(),
        |track| {
            let heart = app
                .queue
                .current()
                .and_then(|entry| match &entry.source {
                    crate::core::queue::QueueSource::Yandex(track) => {
                        Some(if track.liked == Some(true) {
                            "♥ "
                        } else {
                            "♡ "
                        })
                    }
                    _ => None,
                })
                .unwrap_or("");
            format!("{heart}{} · {}", track.title, track.artist)
        },
    );
    frame.render_widget(
        Paragraph::new(fit_cells(&label, rows[1].width))
            .style(Style::new().add_modifier(Modifier::BOLD)),
        rows[1],
    );

    let previous = "‹";
    let play = if app.snapshot.state == TransportState::Playing {
        "Ⅱ"
    } else {
        "▶"
    };
    let next = "›";
    let volume = format!("{}%", (app.config.volume * 100.0).round());
    let view = "Плеер";
    let prev_width = cells(previous) + 2;
    let play_width = cells(play) + 2;
    let next_width = cells(next) + 2;
    let volume_width = cells(&volume) + 2;
    let view_width = cells(view) + 2;
    let controls = Layout::horizontal([
        Constraint::Min(0),
        Constraint::Length(prev_width),
        Constraint::Length(1),
        Constraint::Length(play_width),
        Constraint::Length(1),
        Constraint::Length(next_width),
        Constraint::Length(1),
        Constraint::Length(volume_width),
        Constraint::Length(1),
        Constraint::Length(view_width),
        Constraint::Min(0),
    ])
    .split(rows[2]);
    for (rect, label, action) in [
        (controls[1], previous, HitAction::Previous),
        (controls[3], play, HitAction::PlayPause),
        (controls[5], next, HitAction::Next),
        (controls[7], volume.as_str(), HitAction::Volume),
        (controls[9], view, HitAction::PlayerView),
    ] {
        frame.render_widget(Paragraph::new(label).style(muted).centered(), rect);
        app.hitboxes.add(rect, action);
    }
    let duration = app.snapshot.duration_ms.filter(|&ms| ms > 0);
    let time = if let Some(duration) = duration {
        format!(
            "{} / {}",
            format_time_ms(app.snapshot.position_ms),
            format_time_ms(duration)
        )
    } else if app.snapshot.track_id.is_some() {
        format_time_ms(app.snapshot.position_ms)
    } else {
        "–:––".into()
    };
    let time_width = cells(&time).saturating_add(2);
    let [time_area, progress] =
        Layout::horizontal([Constraint::Length(time_width), Constraint::Min(0)]).areas(rows[3]);
    frame.render_widget(Paragraph::new(time).style(muted), time_area);
    let width = usize::from(progress.width);
    let filled = duration.map_or(0, |duration| {
        ((app.snapshot.position_ms.min(duration) as u128 * width as u128) / duration as u128)
            as usize
    });
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("━".repeat(filled), Style::new().fg(Color::LightRed)),
            Span::styled("─".repeat(width.saturating_sub(filled)), muted),
        ])),
        progress,
    );
    if app.snapshot.seekable && duration.is_some() {
        app.hitboxes.add(progress, HitAction::Progress);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;
    use crate::core::types::{AudioCommand, SourceTab};
    use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn controls_are_pinned_to_bottom_and_only_seekable_known_vod_has_a_progress_target() {
        for (width, height) in [(40, 24), (80, 24), (120, 36)] {
            let (mut app, audio, _) = App::for_test(AppConfig::default());
            app.switch_tab(SourceTab::YouTube);
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            for (seekable, duration) in [
                (false, None),
                (false, Some(90_000)),
                (true, None),
                (true, Some(90_000)),
            ] {
                app.snapshot.seekable = seekable;
                app.snapshot.duration_ms = duration;
                terminal
                    .draw(|frame| crate::ui::draw(frame, &mut app))
                    .unwrap();
                for action in [
                    HitAction::Previous,
                    HitAction::PlayPause,
                    HitAction::Next,
                    HitAction::Volume,
                    HitAction::PlayerView,
                ] {
                    assert_eq!(app.hitboxes.target(&action).unwrap().rect.y, height - 2);
                }
                assert_eq!(
                    app.hitboxes.target(&HitAction::Progress).is_some(),
                    seekable && duration.is_some()
                );
            }
            let rect = app.hitboxes.target(&HitAction::Progress).unwrap().rect;
            assert_eq!(rect.y, height - 1);
            crate::ui::input::handle_event(
                &mut app,
                Event::Mouse(MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: rect.right() - 1,
                    row: rect.y,
                    modifiers: KeyModifiers::NONE,
                }),
            );
            assert!(
                matches!(audio.try_recv().unwrap(), AudioCommand::Seek { target_ms, .. } if target_ms > 85_000 && target_ms <= 90_000)
            );
            let rect = app.hitboxes.target(&HitAction::Volume).unwrap().rect;
            crate::ui::input::handle_event(
                &mut app,
                Event::Mouse(MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: rect.right() - 1,
                    row: rect.y,
                    modifiers: KeyModifiers::NONE,
                }),
            );
            assert!(matches!(
                audio.try_recv().unwrap(),
                AudioCommand::SetVolume(1.0)
            ));
        }
    }

    #[test]
    fn narrow_compact_player_reserves_four_rows_for_title_controls_and_progress() {
        assert_eq!(height_for_width(40), 4);
        assert_eq!(height_for_width(51), 4);
        assert_eq!(height_for_width(52), 3);
    }
}
