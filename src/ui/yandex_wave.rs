use crate::app::App;
use crate::ui::hitboxes::{HitAction, HitLayer};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

pub(super) fn draw_wave_menu(frame: &mut Frame, app: &mut App, area: Rect) {
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let Some(cell) = frame.buffer_mut().cell_mut((x, y)) {
                cell.set_style(Style::default().add_modifier(Modifier::DIM));
            }
        }
    }
    let width = area.width.saturating_sub(4).min(58);
    let height = area.height.saturating_sub(2).min(19);
    if width < 24 || height < 5 {
        return;
    }
    let popup = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    let block = Block::bordered()
        .title(" Моя волна ")
        .title_bottom(" ↑↓ · Enter · Esc ")
        .border_style(Style::default().fg(Color::Rgb(115, 135, 160)));
    let inner = block.inner(popup);
    frame.render_widget(Clear, popup);
    frame.render_widget(block, popup);

    let mut rows: Vec<(Option<usize>, String)> = Vec::new();
    rows.push((None, "НАСТРОЕНИЕ".into()));
    if let Some(settings) = app.yandex.wave_settings {
        for (index, (value, label)) in [
            (yamuse::MoodEnergy::All, "Любое"),
            (yamuse::MoodEnergy::Fun, "Весёлое"),
            (yamuse::MoodEnergy::Active, "Бодрое"),
            (yamuse::MoodEnergy::Calm, "Спокойное"),
            (yamuse::MoodEnergy::Sad, "Грустное"),
        ]
        .into_iter()
        .enumerate()
        {
            rows.push((
                Some(index),
                format!(
                    "{} {label}",
                    if settings.mood_energy == value {
                        "●"
                    } else {
                        "○"
                    }
                ),
            ));
        }
        rows.push((None, "РАЗНООБРАЗИЕ".into()));
        for (index, (value, label)) in [
            (yamuse::Diversity::Default, "По умолчанию"),
            (yamuse::Diversity::Favorite, "Любимое"),
            (yamuse::Diversity::Popular, "Популярное"),
            (yamuse::Diversity::Discover, "Новое"),
        ]
        .into_iter()
        .enumerate()
        {
            rows.push((
                Some(index + 5),
                format!(
                    "{} {label}",
                    if settings.diversity == value {
                        "●"
                    } else {
                        "○"
                    }
                ),
            ));
        }
    } else {
        rows.push((None, "загружаю настройки…".into()));
        rows.push((None, "РАЗНООБРАЗИЕ".into()));
        rows.push((None, "загружаю настройки…".into()));
    }
    rows.push((Some(9), "Встряхнуть Мою волну".into()));
    rows.push((Some(10), "Закрыть".into()));

    let hovered = app.hitboxes.hovered(true).cloned();
    let focus_row = rows
        .iter()
        .position(|(action, _)| *action == Some(app.wave_menu_focus))
        .unwrap_or(0);
    let visible_height = usize::from(inner.height);
    let start = if rows.len() <= visible_height {
        0
    } else {
        focus_row
            .saturating_sub(visible_height / 2)
            .min(rows.len().saturating_sub(visible_height))
    };
    for (offset, (action, label)) in rows
        .iter()
        .skip(start)
        .take(inner.height.into())
        .enumerate()
    {
        let row = Rect::new(inner.x, inner.y + offset as u16, inner.width, 1);
        let focused = *action == Some(app.wave_menu_focus);
        let hover = action.is_some_and(|index| hovered == Some(HitAction::YandexWaveMenu(index)));
        let heading = action.is_none();
        let style = if heading {
            Style::default()
                .fg(Color::Rgb(150, 161, 181))
                .add_modifier(Modifier::BOLD)
        } else if focused || hover {
            Style::default()
                .fg(Color::White)
                .bg(Color::Rgb(39, 49, 65))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Gray)
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(label.as_str(), style))),
            row,
        );
        if let Some(index) = action {
            app.hitboxes.register(
                row,
                popup,
                HitAction::YandexWaveMenu(*index),
                HitLayer::Modal,
            );
        }
    }
}
