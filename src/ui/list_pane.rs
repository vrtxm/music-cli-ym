use crate::app::App;
use crate::app::local::{EntryStatus, LocalLocation, LocalRowKey, LocalView};
use crate::core::types::{SourceTab, format_time_ms};
use crate::ui::art_widget::AsciiFrameWidget;
use crate::ui::hitboxes::HitAction;
use crate::ui::icons::fit_cells;
use crate::ui::terminal_graphics::{PlacementRequest, RasterSource, Surface};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph};
use unicode_width::UnicodeWidthStr;

pub fn draw(frame: &mut Frame, app: &mut App, area: Rect) {
    if app.active_tab == SourceTab::YouTube {
        super::ytm_view::draw(frame, app, area);
        return;
    }
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // Search + Sort
            Constraint::Length(1), // Thin divider
            Constraint::Min(3),    // Track / YouTube / Radio list
        ])
        .split(area);

    draw_search_and_sort(frame, app, chunks[0]);

    let divider = "─".repeat(chunks[1].width as usize);
    frame.render_widget(
        Paragraph::new(divider).style(Style::default().fg(Color::Rgb(42, 46, 56))),
        chunks[1],
    );

    match app.active_tab {
        SourceTab::Local => draw_local(frame, app, chunks[2]),
        SourceTab::YouTube => unreachable!(),
        SourceTab::Radio => draw_radio_list(frame, app, chunks[2]),
        SourceTab::Yandex => draw_yandex_list(frame, app, chunks[2]),
    }
}

fn draw_search_and_sort(frame: &mut Frame, app: &mut App, area: Rect) {
    let compact = area.width < 70;
    let right_hint = match app.active_tab {
        SourceTab::Local if compact => "сортировка".to_owned(),
        SourceTab::Local => format!(
            "сорт: {} {}",
            app.config.sort_field.label().to_lowercase(),
            app.config.sort_dir.arrow()
        ),
        SourceTab::YouTube => unreachable!(),
        SourceTab::Radio if compact => "enter · b: ★".to_string(),
        SourceTab::Radio => "enter: играть · b: ★".to_string(),
        SourceTab::Yandex if compact => "enter · b: лайки".to_string(),
        SourceTab::Yandex => {
                "enter: открыть · e: очередь · l/d: лайк/дизлайк · m: волна · t: качество · w/W: настройки"
                .to_string()
        }
    };
    let right_w = right_hint.width() as u16 + 1;

    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(10), Constraint::Length(right_w)])
        .split(area);

    app.hitboxes.add(chunks[0], HitAction::Search);
    if app.active_tab == SourceTab::Local {
        app.hitboxes.add(chunks[1], HitAction::Sort);
    }

    let placeholder = match app.active_tab {
        SourceTab::Local => "/ поиск в списке...",
        SourceTab::YouTube => "/ поиск youtube или ссылка + enter...",
        SourceTab::Radio => "/ поиск радио (жанр / url) + enter...",
        SourceTab::Yandex => "/ поиск Яндекс Музыки + enter...",
    };

    let field = app.search_field();
    let search_line = if app.search_focused {
        let (before, after) = field.visible_parts(chunks[0].width.saturating_sub(2));
        Line::from(vec![
            Span::styled(
                "/ ",
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(before, Style::default().fg(Color::White)),
            Span::styled("▌", Style::default().fg(Color::Cyan)),
            Span::styled(after, Style::default().fg(Color::White)),
        ])
    } else if field.as_str().is_empty() {
        Line::from(Span::styled(
            placeholder,
            Style::default().fg(Color::Rgb(85, 92, 108)),
        ))
    } else {
        Line::from(vec![
            Span::styled("/ ", Style::default().fg(Color::Cyan)),
            Span::styled(field.as_str(), Style::default().fg(Color::White)),
        ])
    };

    frame.render_widget(Paragraph::new(search_line), chunks[0]);
    frame.render_widget(
        Paragraph::new(right_hint).style(Style::default().fg(Color::Rgb(130, 142, 162))),
        chunks[1],
    );
}

fn draw_local(frame: &mut Frame, app: &mut App, mut area: Rect) {
    const LOCAL_TAB_GAP: u16 = 3;
    let labels = LocalView::ALL.map(|view| format!("F{} {}", view.index() + 1, view.label()));
    let tabs_width = labels.iter().map(|label| label.width()).sum::<usize>()
        + labels.len().saturating_sub(1) * usize::from(LOCAL_TAB_GAP);
    let wrap = usize::from(area.width) < tabs_width && area.height > 2;
    let mut tabs = take_line(&mut area);
    let mut x = tabs.x;
    for (i, (view, label)) in LocalView::ALL.into_iter().zip(&labels).enumerate() {
        if wrap && i == 2 {
            tabs = take_line(&mut area);
            x = tabs.x;
        }
        let style = if view == app.local.view {
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default().fg(Color::Rgb(130, 142, 162))
        };
        x = draw_local_link(
            frame,
            app,
            tabs,
            x,
            label,
            style,
            Some(HitAction::LocalTab(view)),
        ) + LOCAL_TAB_GAP;
    }

    if app.local.depth() > 0 && area.height > 1 {
        let bar = take_line(&mut area);
        let crumbs = app.local_breadcrumbs();
        let mut x = bar.x;
        let style = Style::default().fg(Color::Cyan);
        for (i, crumb) in crumbs.iter().enumerate() {
            let remaining = crumbs.len() - i;
            let cells = usize::from(bar.right().saturating_sub(x));
            let separators = (remaining - 1).min(cells.saturating_sub(remaining));
            let width = (cells.saturating_sub(separators) / remaining).max(1);
            let clipped = truncate_width(crumb, width);
            let link = (remaining > 1).then_some(HitAction::LocalBreadcrumb(i));
            x = draw_local_link(frame, app, bar, x, &clipped, style, link);
            if separators > 0 {
                x = draw_local_link(
                    frame,
                    app,
                    bar,
                    x,
                    "›",
                    Style::default().fg(Color::DarkGray),
                    None,
                );
            }
        }
    }

    if area.height > 1 && matches!(app.local.location(), Some(LocalLocation::Folder(_))) {
        let line = take_line(&mut area);
        draw_local_link(
            frame,
            app,
            line,
            line.x,
            "F5 Играть папку",
            Style::default().fg(Color::Cyan),
            Some(HitAction::PlayFolder),
        );
    }

    draw_local_list(frame, app, area);
}

fn take_line(area: &mut Rect) -> Rect {
    let line = Rect {
        height: area.height.min(1),
        ..*area
    };
    area.y += line.height;
    area.height -= line.height;
    line
}

fn draw_local_link(
    frame: &mut Frame,
    app: &mut App,
    bar: Rect,
    x: u16,
    label: &str,
    style: Style,
    action: Option<HitAction>,
) -> u16 {
    let label = truncate_width(label, usize::from(bar.right().saturating_sub(x)));
    let rect = Rect::new(x, bar.y, label.width() as u16, bar.height);
    if !rect.is_empty() {
        frame.render_widget(Paragraph::new(label).style(style), rect);
        if let Some(action) = action {
            app.hitboxes.add(rect, action);
        }
    }
    rect.right()
}

fn draw_local_list(frame: &mut Frame, app: &mut App, area: Rect) {
    if area.is_empty() {
        return;
    }
    if app.local_rows.is_empty() {
        let msg = if app.scanning {
            "сканируем папку с музыкой..."
        } else if !app.search_field().as_str().is_empty() {
            "ничего не найдено"
        } else {
            "треков не найдено · нажми o → c чтобы выбрать папку"
        };
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(""),
                Line::from(Span::styled(
                    msg,
                    Style::default().fg(Color::Rgb(100, 108, 122)),
                )),
            ]),
            area,
        );
        return;
    }

    let visible_h = area.height as usize;
    if visible_h > 0 {
        if app.selected_idx < app.list_scroll {
            app.list_scroll = app.selected_idx;
        } else if app.selected_idx >= app.list_scroll + visible_h {
            app.list_scroll = app.selected_idx + 1 - visible_h;
        }
    }

    let playing_id = app.snapshot.track_id;
    let total_w = area.width as usize;

    let items: Vec<ListItem> = app
        .local_rows
        .iter()
        .skip(app.list_scroll)
        .take(visible_h.max(1))
        .enumerate()
        .map(|(offset, row)| {
            let abs_idx = app.list_scroll + offset;
            let is_selected = abs_idx == app.selected_idx;

            if let Some(t) = row.track.and_then(|id| app.local_track(id)) {
                let is_playing = playing_id == Some(t.id);
                let prefix = if is_playing {
                    "▶ "
                } else if is_selected {
                    "> "
                } else {
                    "  "
                };
                let dur = t
                    .duration_ms
                    .map(format_time_ms)
                    .unwrap_or_else(|| "--:--".to_string());
                let badge = t.quality_badge();
                let right = format!("  {badge}  {dur}");
                let right_w = right.width();
                let left_budget = total_w.saturating_sub(right_w + 2);
                let label = if row.label.is_empty() {
                    format!("{} — {}", t.artist, t.title)
                } else {
                    row.label.clone()
                };
                let truncated = truncate_width(&label, left_budget);
                let pad = left_budget.saturating_sub(truncated.width());

                let row_style = if is_selected {
                    Style::default()
                        .bg(Color::Rgb(28, 34, 46))
                        .fg(if is_playing {
                            Color::Cyan
                        } else {
                            Color::White
                        })
                        .add_modifier(Modifier::BOLD)
                } else if is_playing {
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::Rgb(190, 198, 212))
                };

                let badge_style = if is_selected {
                    Style::default()
                        .bg(Color::Rgb(28, 34, 46))
                        .fg(Color::Rgb(125, 140, 165))
                } else {
                    Style::default().fg(Color::Rgb(90, 98, 114))
                };

                ListItem::new(Line::from(vec![
                    Span::styled(prefix, row_style),
                    Span::styled(truncated, row_style),
                    Span::styled(" ".repeat(pad), row_style),
                    Span::styled(right, badge_style),
                ]))
            } else {
                let marker = match (&row.key, row.status) {
                    (_, Some(EntryStatus::Missing)) => "Нет файла · ",
                    (_, Some(EntryStatus::Unsupported)) => "Не поддерживается · ",
                    (LocalRowKey::Back, _) => "← ",
                    (LocalRowKey::Open(LocalLocation::Folder(_)), _) => "▸ ",
                    (LocalRowKey::Open(LocalLocation::Imported(_)), _) => "≡ ",
                    _ => "› ",
                };
                let color = if row.status.is_some() {
                    Color::Yellow
                } else {
                    Color::Cyan
                };
                let mut style = Style::default().fg(color);
                if is_selected {
                    style = style
                        .bg(Color::Rgb(28, 34, 46))
                        .add_modifier(Modifier::BOLD);
                }
                let prefix = if is_selected { "> " } else { "  " };
                let label = truncate_width(&format!("{prefix}{marker}{}", row.label), total_w);
                ListItem::new(Line::from(Span::styled(label, style)))
            }
        })
        .collect();

    let hit_area = Rect {
        height: area.height.min(items.len() as u16),
        ..area
    };
    app.hitboxes.add(hit_area, HitAction::TrackList);
    let mut state = ListState::default();
    frame.render_stateful_widget(List::new(items), area, &mut state);
}

fn draw_radio_list(frame: &mut Frame, app: &mut App, area: Rect) {
    if app.radio_stations.is_empty() {
        let msg = if app.radio_busy {
            "загружаю станции с radio-browser.info..."
        } else {
            "нажми / чтобы найти радио (lofi, rock, synthwave) или вставить прямой url"
        };
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(""),
                Line::from(Span::styled(
                    msg,
                    Style::default().fg(Color::Rgb(110, 118, 134)),
                )),
            ]),
            area,
        );
        return;
    }

    let visible_h = area.height as usize;
    if visible_h > 0 {
        if app.radio_selected < app.radio_scroll {
            app.radio_scroll = app.radio_selected;
        } else if app.radio_selected >= app.radio_scroll + visible_h {
            app.radio_scroll = app.radio_selected + 1 - visible_h;
        }
    }

    let total_w = area.width as usize;
    let items: Vec<ListItem> = app
        .radio_stations
        .iter()
        .skip(app.radio_scroll)
        .take(visible_h.max(1))
        .enumerate()
        .map(|(off, st)| {
            let abs = app.radio_scroll + off;
            let is_sel = abs == app.radio_selected;
            let is_fav = app
                .config
                .favorite_stations
                .iter()
                .any(|f| f.uuid == st.uuid);
            let prefix = if is_fav {
                "★ "
            } else if is_sel {
                "> "
            } else {
                "  "
            };
            let right = if st.bitrate > 0 {
                format!("  {} {}k  {}", st.codec, st.bitrate, st.country)
            } else {
                format!("  {}  {}", st.codec, st.country)
            };
            let left_budget = total_w.saturating_sub(right.width() + 2);
            let truncated = truncate_width(&st.name, left_budget);
            let pad = left_budget.saturating_sub(truncated.width());

            let row_style = if is_sel {
                Style::default()
                    .bg(Color::Rgb(28, 34, 46))
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD)
            } else if is_fav {
                Style::default().fg(Color::Cyan)
            } else {
                Style::default().fg(Color::Rgb(190, 198, 212))
            };
            let right_style = if is_sel {
                Style::default()
                    .bg(Color::Rgb(28, 34, 46))
                    .fg(Color::Rgb(130, 145, 170))
            } else {
                Style::default().fg(Color::Rgb(90, 98, 114))
            };

            ListItem::new(Line::from(vec![
                Span::styled(prefix, row_style),
                Span::styled(truncated, row_style),
                Span::styled(" ".repeat(pad), row_style),
                Span::styled(right, right_style),
            ]))
        })
        .collect();

    let hit_area = Rect {
        height: area.height.min(items.len() as u16),
        ..area
    };
    app.hitboxes.add(hit_area, HitAction::TrackList);
    let mut state = ListState::default();
    frame.render_stateful_widget(List::new(items), area, &mut state);
}

fn truncate_width(s: &str, max_w: usize) -> String {
    if max_w == 0 {
        return String::new();
    }
    if s.width() <= max_w {
        return s.to_string();
    }
    let budget = u16::try_from(max_w - 1).unwrap_or(u16::MAX);
    format!("{}…", fit_cells(s, budget))
}

fn draw_yandex_list(frame: &mut Frame, app: &mut App, area: Rect) {
    use crate::core::yandex::model::YandexItem;
    use crate::core::yandex::worker::YandexTarget;
    use crate::core::ytm::thumbnails::{LARGE_SIDE, SMALL_SIDE};

    let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).split(area);
    let title = app.yandex.page.title.as_str();
    let account = app.yandex.account_name.as_deref().unwrap_or("не подключён");
    let subtitle = if let Some((url, code)) = &app.yandex.login_code {
        format!("вход: {url} · код {code}")
    } else if let Some(status) = &app.yandex.status {
        status.clone()
    } else if let Some(settings) = app.yandex.wave_settings {
        format!(
            "{account} · {title} · волна: {}, {}",
            settings.mood_energy.as_str(),
            settings.diversity.as_str()
        )
    } else if app.yandex.wave_settings_loading {
        format!("{account} · {title} · загрузка настроек волны…")
    } else {
        format!("{account} · {title}")
    };
    let accent = Style::default()
        .fg(Color::Rgb(255, 125, 139))
        .add_modifier(Modifier::BOLD);
    if app.yandex.target == YandexTarget::Home {
        let compact = area.width < 70;
        let (likes, likes_action, key_hint) = yandex_navigation(&app.yandex.target);
        let likes = if compact { "♥ Лайки" } else { likes };
        let likes_label = format!("{likes} [{key_hint}]");
        let wave_label = if compact {
            "≈ Волна [M]"
        } else {
            "≈ Моя волна [M]"
        };
        let likes_width = likes_label.width().min(u16::MAX as usize) as u16;
        let wave_width = wave_label.width().min(u16::MAX as usize) as u16;
        let header = Layout::horizontal([
            Constraint::Min(1),
            Constraint::Length(likes_width),
            Constraint::Length(1),
            Constraint::Length(wave_width),
        ])
        .split(rows[0]);
        frame.render_widget(
            Paragraph::new(subtitle).style(Style::default().fg(Color::Rgb(130, 142, 162))),
            header[0],
        );
        frame.render_widget(Paragraph::new(likes_label).style(accent), header[1]);
        frame.render_widget(Paragraph::new(wave_label).style(accent), header[3]);
        app.hitboxes.add(header[1], likes_action);
        app.hitboxes.add(header[3], HitAction::YandexWave);
    } else {
        let (navigation, action, key_hint) = yandex_navigation(&app.yandex.target);
        let navigation_label = format!("{navigation} [{key_hint}]");
        let navigation_width = navigation_label.width().min(u16::MAX as usize) as u16;
        let header = Layout::horizontal([Constraint::Min(1), Constraint::Length(navigation_width)])
            .split(rows[0]);
        frame.render_widget(
            Paragraph::new(subtitle).style(Style::default().fg(Color::Rgb(130, 142, 162))),
            header[0],
        );
        frame.render_widget(Paragraph::new(navigation_label).style(accent), header[1]);
        app.hitboxes.add(header[1], action);
    }

    let grid = rows[1];
    let large = grid.width >= 90 && grid.height >= 18;
    let side = if large { LARGE_SIDE } else { SMALL_SIDE };
    let cover_height = side / 2;
    let columns = (grid.width / 19).clamp(1, 5);
    let slot = (grid.width / columns).max(1);
    let show_art = grid.height >= cover_height + 3 && slot >= 12;
    let cover_height = if show_art { cover_height } else { 0 };
    let card_height = cover_height + 2;
    let stride = card_height + 1;
    let rows_visible = usize::from(grid.height / stride).max(1);
    let columns = usize::from(columns);
    let count = app.yandex.page.items.len();
    if count == 0 {
        app.yandex.thumbnails.visible(&[], &[], false);
        return;
    }
    let total_rows = count.div_ceil(columns);
    let selected_row = app.yandex.selected / columns;
    app.yandex.scroll = app
        .yandex
        .scroll
        .min(total_rows.saturating_sub(rows_visible))
        .clamp(
            (selected_row + 1).saturating_sub(rows_visible),
            selected_row,
        );
    let start = app.yandex.scroll * columns;
    let end = (start + rows_visible * columns).min(count);
    let visible = start..end;
    let urls = visible
        .clone()
        .filter_map(|index| yandex_cover_url(&app.yandex.page.items[index]))
        .collect::<Vec<_>>();
    let nearby = (end..(end + columns).min(count))
        .filter_map(|index| yandex_cover_url(&app.yandex.page.items[index]))
        .collect::<Vec<_>>();
    let covers = app.yandex.thumbnails.visible(
        &urls.iter().map(String::as_str).collect::<Vec<_>>(),
        &nearby.iter().map(String::as_str).collect::<Vec<_>>(),
        large,
    );
    let mut cover_iter = covers.iter();
    for (offset, index) in visible.enumerate() {
        let item = &app.yandex.page.items[index];
        let (title, detail, prefix) = match item {
            YandexItem::Track(track) => (
                track.title.as_str(),
                track.artist.as_str(),
                if track.liked == Some(true) {
                    "♥ "
                } else {
                    "♡ "
                },
            ),
            YandexItem::Collection(collection) => (
                collection.title.as_str(),
                collection.subtitle.as_str(),
                match collection.kind {
                    crate::core::yandex::model::YandexCollectionKind::Album => "▣ ",
                    crate::core::yandex::model::YandexCollectionKind::Artist => "♬ ",
                    crate::core::yandex::model::YandexCollectionKind::Playlist => "▤ ",
                },
            ),
        };
        let rect = Rect::new(
            grid.x + (offset % columns) as u16 * slot,
            grid.y + (offset / columns) as u16 * stride,
            slot.saturating_sub(1),
            card_height,
        );
        let cover_rect = Rect::new(
            rect.x + rect.width.saturating_sub(cover_height * 2) / 2,
            rect.y,
            cover_height * 2,
            cover_height,
        );
        let art = if show_art && yandex_cover_url(item).is_some() {
            cover_iter.next().and_then(Option::as_deref)
        } else {
            None
        };
        let ready = app.graphics.enabled()
            && art.is_some_and(|art| {
                app.graphics.request(PlacementRequest {
                    surface: Surface::Card(1, index),
                    rect: cover_rect,
                    texture_key: art.id,
                    source: RasterSource::Thumbnail(art.rgba.clone()),
                    mode: app.config.cover_mode,
                    angle: 0.0,
                })
            });
        if show_art && !ready {
            if let Some(art) = art {
                let fallback = if app.graphics.caps().effective(app.config.glyph_palette)
                    == crate::core::types::GlyphPalette::Ascii
                {
                    art.ascii_for(app.config.cover_mode)
                } else {
                    &art.half_blocks
                };
                frame.render_widget(AsciiFrameWidget { frame: fallback }, cover_rect);
            } else {
                frame.render_widget(
                    Paragraph::new("♪")
                        .centered()
                        .style(Style::default().fg(Color::Rgb(85, 92, 108))),
                    cover_rect,
                );
            }
        }
        let selected = index == app.yandex.selected;
        let style = if selected {
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Rgb(190, 198, 212))
        };
        let text_rect = Rect::new(rect.x, rect.y + cover_height, rect.width, 1);
        let sub_rect = Rect::new(rect.x, rect.y + cover_height + 1, rect.width, 1);
        frame.render_widget(
            Paragraph::new(format!(
                "{prefix}{}",
                truncate_width(title, rect.width.saturating_sub(2) as usize)
            ))
            .style(style),
            text_rect,
        );
        frame.render_widget(
            Paragraph::new(truncate_width(detail, rect.width as usize))
                .style(Style::default().fg(Color::DarkGray)),
            sub_rect,
        );
        app.hitboxes.add(rect, HitAction::YandexItem(index));
    }
}

fn yandex_navigation(
    target: &crate::core::yandex::worker::YandexTarget,
) -> (&'static str, HitAction, &'static str) {
    use crate::core::yandex::worker::YandexTarget;

    if *target == YandexTarget::Home {
        ("♥ Мне понравилось", HitAction::YandexLikes, "B")
    } else {
        ("← Библиотека", HitAction::YandexHome, "Backspace")
    }
}

fn yandex_cover_url(item: &crate::core::yandex::model::YandexItem) -> Option<String> {
    match item {
        crate::core::yandex::model::YandexItem::Track(track) => track.cover_url.clone(),
        crate::core::yandex::model::YandexItem::Collection(collection) => {
            collection.cover_url.clone()
        }
    }
}

#[cfg(test)]
mod yandex_navigation_tests {
    use super::draw_yandex_list;
    use super::yandex_navigation;
    use crate::app::App;
    use crate::config::AppConfig;
    use crate::core::yandex::worker::YandexTarget;
    use crate::ui::hitboxes::HitAction;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::layout::Rect;

    #[test]
    fn home_offers_likes_and_nested_pages_offer_library_return() {
        assert_eq!(
            yandex_navigation(&YandexTarget::Home),
            ("♥ Мне понравилось", HitAction::YandexLikes, "B")
        );
        assert_eq!(
            yandex_navigation(&YandexTarget::Playlist { uid: 1, kind: 2 }),
            ("← Библиотека", HitAction::YandexHome, "Backspace")
        );
    }

    #[test]
    fn yandex_home_exposes_likes_and_wave_as_neighboring_controls() {
        let (mut app, _, _) = App::for_test(AppConfig::default());
        let area = Rect::new(0, 0, 52, 12);
        app.hitboxes.begin_frame(area, false);
        let mut terminal = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
        terminal
            .draw(|frame| draw_yandex_list(frame, &mut app, area))
            .unwrap();

        let likes = app.hitboxes.target(&HitAction::YandexLikes).unwrap().rect;
        let wave = app.hitboxes.target(&HitAction::YandexWave).unwrap().rect;
        assert!(wave.x >= likes.right());
    }
}
