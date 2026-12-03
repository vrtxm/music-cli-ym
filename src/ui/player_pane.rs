use crate::app::App;
use crate::core::types::{RepeatMode, TransportState, format_time_ms};
use crate::ui::cover_pane;
use crate::ui::hitboxes::HitAction;
use crate::ui::icons::{ControlIcons, cells};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

pub fn draw(frame: &mut Frame, app: &mut App, area: Rect) {
    let buttons = cover_pane::mode_buttons(app, "Tab:вид".into());
    let modes_height = cover_pane::mode_bar_height(&buttons, area.width);
    let spacer = u16::from(area.height >= 24);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(modes_height), // View and art controls
            Constraint::Min(8),               // ASCII cover art (+ optional orbit rays)
            Constraint::Length(spacer),       // Spacer
            Constraint::Length(1),            // Artist
            Constraint::Length(1),            // Title + quality badge
            Constraint::Length(spacer),       // Spacer
            Constraint::Length(1),            // Transport controls: -10  |◀  ▶/||  ▶|  +10
            Constraint::Length(spacer),       // Spacer
            Constraint::Length(1),            // Shuffle, repeat, volume
            Constraint::Length(spacer),       // Spacer
            Constraint::Length(1),            // Progress bar: 0:00 ━━●━━ 1:50
            Constraint::Length(1),            // Bottom breathing space
        ])
        .split(area);

    cover_pane::draw_mode_bar(frame, app, chunks[0], &buttons);
    cover_pane::draw(frame, app, chunks[1]);
    draw_track_info(frame, app, chunks[3], chunks[4]);
    draw_controls(frame, app, chunks[6], chunks[8]);
    draw_progress(frame, app, chunks[10]);
}

fn draw_track_info(frame: &mut Frame, app: &App, artist_area: Rect, title_area: Rect) {
    let (artist, title, badge) = match app.current_track() {
        Some(t) => (t.artist.as_str(), t.title.as_str(), t.quality_badge()),
        None => ("ничего не играет", "выбери трек справа", String::new()),
    };

    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            artist,
            Style::default().fg(Color::Rgb(135, 145, 165)),
        )))
        .alignment(Alignment::Center),
        artist_area,
    );

    let mut spans = vec![Span::styled(
        title,
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD),
    )];
    if !badge.is_empty() {
        spans.push(Span::raw("  "));
        spans.push(Span::styled(
            badge,
            Style::default().fg(Color::Rgb(110, 130, 155)),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)).alignment(Alignment::Center),
        title_area,
    );
}

fn draw_controls(frame: &mut Frame, app: &mut App, btn_area: Rect, aux_area: Rect) {
    let icons = ControlIcons::for_set(app.config.icon_set);
    let is_playing = app.snapshot.state == TransportState::Playing;
    let play_glyph = if is_playing { "||" } else { icons.play };
    let current_yandex_like = app.queue.current().and_then(|entry| match &entry.source {
        crate::core::queue::QueueSource::Yandex(track) => track.liked,
        _ => None,
    });
    let is_yandex = app
        .queue
        .current()
        .is_some_and(|entry| matches!(entry.source, crate::core::queue::QueueSource::Yandex(_)));
    let compact = btn_area.width < 42;
    let gap = if compact { 1 } else { 2 };
    let padding = if compact { 0 } else { 2 };
    let w_like = if compact { 1 } else { cells("♥ L") };
    let w_dislike = if compact { 1 } else { cells("↓ D") };
    let w_seek = cells("-10") + padding;
    let w_prev = cells(icons.previous) + padding;
    let w_next = cells(icons.next) + padding;
    let w_play = cells(icons.play).max(cells("||")) + padding;
    let total_w = w_like + w_dislike + 2 * w_seek + w_prev + w_play + w_next + 6 * gap;
    let left_pad = btn_area.width.saturating_sub(total_w) / 2;

    let btns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(left_pad),
            Constraint::Length(w_like), // Like current Yandex track
            Constraint::Length(gap),
            Constraint::Length(w_seek), // -10
            Constraint::Length(gap),
            Constraint::Length(w_prev), // |◀
            Constraint::Length(gap),
            Constraint::Length(w_play), // ▶ / ||
            Constraint::Length(gap),
            Constraint::Length(w_next), // ▶|
            Constraint::Length(gap),
            Constraint::Length(w_seek), // +10
            Constraint::Length(gap),
            Constraint::Length(w_dislike), // Dislike current Yandex track
            Constraint::Min(0),
        ])
        .split(btn_area);

    if is_yandex {
        app.hitboxes.add(btns[1], HitAction::YandexLikeCurrent);
        app.hitboxes.add(btns[13], HitAction::YandexDislikeCurrent);
    }
    app.hitboxes.add(btns[3], HitAction::Back10);
    app.hitboxes.add(btns[5], HitAction::Previous);
    app.hitboxes.add(btns[7], HitAction::PlayPause);
    app.hitboxes.add(btns[9], HitAction::Next);
    app.hitboxes.add(btns[11], HitAction::Forward10);

    let normal = Style::default().fg(Color::Rgb(185, 195, 210));
    let dim = Style::default().fg(Color::Rgb(85, 92, 108));
    let primary = Style::default()
        .fg(Color::White)
        .add_modifier(Modifier::BOLD);
    let like_style = if !is_yandex {
        dim
    } else if current_yandex_like == Some(true) {
        Style::default()
            .fg(Color::LightRed)
            .add_modifier(Modifier::BOLD)
    } else {
        normal
    };
    let yandex_like = if is_yandex {
        let heart = if current_yandex_like == Some(true) {
            "♥"
        } else {
            "♡"
        };
        if compact {
            heart.to_owned()
        } else {
            format!("{heart} L")
        }
    } else {
        String::new()
    };
    let yandex_dislike = if is_yandex {
        if compact { "↓" } else { "↓ D" }
    } else {
        ""
    };

    frame.render_widget(
        Paragraph::new(yandex_like)
            .style(like_style)
            .alignment(Alignment::Center),
        btns[1],
    );
    frame.render_widget(
        Paragraph::new("-10")
            .style(normal)
            .alignment(Alignment::Center),
        btns[3],
    );
    frame.render_widget(
        Paragraph::new(icons.previous)
            .style(normal)
            .alignment(Alignment::Center),
        btns[5],
    );
    frame.render_widget(
        Paragraph::new(play_glyph)
            .style(primary)
            .alignment(Alignment::Center),
        btns[7],
    );
    frame.render_widget(
        Paragraph::new(icons.next)
            .style(normal)
            .alignment(Alignment::Center),
        btns[9],
    );
    frame.render_widget(
        Paragraph::new("+10")
            .style(normal)
            .alignment(Alignment::Center),
        btns[11],
    );
    frame.render_widget(
        Paragraph::new(yandex_dislike)
            .style(if is_yandex { normal } else { dim })
            .alignment(Alignment::Center),
        btns[13],
    );

    draw_aux_controls(frame, app, aux_area, &icons);
}

const AUX_GAP: u16 = 2;

pub fn aux_controls_width(icons: &ControlIcons) -> u16 {
    icons.aux_widths().into_iter().sum::<u16>() + 2 * AUX_GAP
}

pub fn draw_aux_controls(frame: &mut Frame, app: &mut App, aux_area: Rect, icons: &ControlIcons) {
    let aux_total = aux_controls_width(icons);
    if aux_area.width < aux_total || aux_area.height == 0 {
        return;
    }
    let vol_pct = (app.config.volume.clamp(0.0, 1.0) * 100.0).round() as u32;
    let [shuf_w, rep_w, vol_w] = icons.aux_widths();
    let aux_pad = aux_area.width.saturating_sub(aux_total) / 2;

    let aux = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(aux_pad),
            Constraint::Length(shuf_w),
            Constraint::Length(AUX_GAP),
            Constraint::Length(rep_w),
            Constraint::Length(AUX_GAP),
            Constraint::Length(vol_w),
            Constraint::Min(0),
        ])
        .split(aux_area);

    app.hitboxes.add(aux[1], HitAction::Shuffle);
    app.hitboxes.add(aux[3], HitAction::Repeat);
    app.hitboxes.add(aux[5], HitAction::Volume);

    let dim = Style::default().fg(Color::Rgb(85, 92, 108));
    let active = Style::default()
        .fg(Color::Cyan)
        .add_modifier(Modifier::BOLD);

    let shuf_style = if app.config.shuffle { active } else { dim };
    let rep_style = if app.config.repeat == RepeatMode::Off {
        dim
    } else {
        active
    };

    frame.render_widget(
        Paragraph::new(icons.shuffle(app.config.shuffle))
            .style(shuf_style)
            .alignment(Alignment::Center),
        aux[1],
    );
    frame.render_widget(
        Paragraph::new(icons.repeat(app.config.repeat))
            .style(rep_style)
            .alignment(Alignment::Center),
        aux[3],
    );
    frame.render_widget(
        Paragraph::new(icons.volume(vol_pct))
            .style(Style::default().fg(Color::Rgb(150, 160, 178)))
            .alignment(Alignment::Center),
        aux[5],
    );
}

#[cfg(test)]
mod yandex_transport_tests {
    use super::*;
    use crate::config::AppConfig;
    use crate::core::queue::{QueueSource, yandex_track_id};
    use crate::core::yandex::model::YandexTrack;
    use crate::ui::hitboxes::HitAction;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    #[test]
    fn yandex_like_buttons_sit_outside_the_seek_controls() {
        let (mut app, _, _) = App::for_test(AppConfig::default());
        app.queue.replace(
            vec![(
                yandex_track_id("42:9"),
                QueueSource::Yandex(YandexTrack {
                    id: "42:9".into(),
                    title: "track".into(),
                    artist: "artist".into(),
                    album: "album".into(),
                    duration_ms: Some(180_000),
                    cover_url: None,
                    liked: Some(false),
                    available: true,
                    radio_batch_id: None,
                }),
            )],
            0,
            false,
        );
        let area = Rect::new(0, 0, 52, 40);
        app.hitboxes.begin_frame(area, false);
        let mut terminal = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
        terminal.draw(|frame| draw(frame, &mut app, area)).unwrap();

        let like = app
            .hitboxes
            .target(&HitAction::YandexLikeCurrent)
            .unwrap()
            .rect;
        let back = app.hitboxes.target(&HitAction::Back10).unwrap().rect;
        let forward = app.hitboxes.target(&HitAction::Forward10).unwrap().rect;
        let dislike = app
            .hitboxes
            .target(&HitAction::YandexDislikeCurrent)
            .unwrap()
            .rect;
        assert!(like.right() <= back.x);
        assert!(dislike.x >= forward.right());
    }
}

fn draw_progress(frame: &mut Frame, app: &mut App, area: Rect) {
    let pos_ms = app.snapshot.position_ms;
    let dur_ms = app.snapshot.duration_ms.unwrap_or(0);
    let left_txt = format!("{} ", format_time_ms(pos_ms));
    let right_txt = format!(" {}", format_time_ms(dur_ms));

    let lw = cells(&left_txt);
    let rw = cells(&right_txt);
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(lw),
            Constraint::Min(4),
            Constraint::Length(rw),
        ])
        .split(area);

    app.hitboxes.add(chunks[1], HitAction::Progress);

    let time_style = Style::default().fg(Color::Rgb(125, 135, 152));
    frame.render_widget(Paragraph::new(left_txt).style(time_style), chunks[0]);
    frame.render_widget(Paragraph::new(right_txt).style(time_style), chunks[2]);

    let bar_w = chunks[1].width as usize;
    if bar_w == 0 {
        return;
    }
    let ratio = if dur_ms > 0 {
        (pos_ms as f64 / dur_ms as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let knob = ((bar_w.saturating_sub(1)) as f64 * ratio).round() as usize;
    let filled = "━".repeat(knob);
    let rest = "─".repeat(bar_w.saturating_sub(knob + 1));

    let line = Line::from(vec![
        Span::styled(filled, Style::default().fg(Color::White)),
        Span::styled(
            "●",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(rest, Style::default().fg(Color::Rgb(55, 62, 76))),
    ]);
    frame.render_widget(Paragraph::new(line), chunks[1]);
}
