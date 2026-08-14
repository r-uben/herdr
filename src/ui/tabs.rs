use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
    Frame,
};

use super::text::display_width_u16;
use crate::app::{AppState, TAB_ORBIT_CORNER_FRAMES, TAB_ORBIT_EDGE_FRAMES, TAB_ORBIT_FRAMES};

const MIN_TAB_WIDTH: u16 = 8;
const NEW_TAB_WIDTH: u16 = 3;
const TAB_SCROLL_BUTTON_WIDTH: u16 = 3;

/// Kagi (corner bracket) marks flanking the active tab's name.
///
/// These are the halfwidth forms, one column each, with their spacing written
/// out rather than inherited from the glyph box. The fullwidth forms draw their
/// ink in the left half of a two-column cell, so both marks push their gap to
/// the right and the name ends up off-centre between them.
///
/// Active and inactive tabs both spend [`TAB_MARK_COLUMNS`] on each side, so
/// every label starts at the same offset and focus never reflows the row.
const KAGI_MARK_OPEN: &str = "｢";
const KAGI_MARK_CLOSE: &str = "｣";
const KAGI_OPEN: &str = " ｢";
const KAGI_CLOSE: &str = "｣ ";
const TAB_MARK_COLUMNS: u16 = 2;

#[derive(Debug, Clone, Default)]
pub(crate) struct TabBarView {
    pub scroll: usize,
    pub tab_hit_areas: Vec<Rect>,
    pub scroll_left_hit_area: Rect,
    pub scroll_right_hit_area: Rect,
    pub new_tab_hit_area: Rect,
}

fn tab_width(ws: &crate::workspace::Workspace, tab_idx: usize) -> u16 {
    display_width_u16(&tab_chrome_label(ws, tab_idx))
        .saturating_add(TAB_MARK_COLUMNS.saturating_mul(2))
        .max(MIN_TAB_WIDTH)
}

fn tab_chrome_label(ws: &crate::workspace::Workspace, tab_idx: usize) -> String {
    let name = ws
        .tab_display_name(tab_idx)
        .unwrap_or_else(|| (tab_idx + 1).to_string());
    if ws.tabs.get(tab_idx).is_some_and(|tab| tab.zoomed) {
        format!("{name} Z")
    } else {
        name
    }
}

fn layout_tab_hit_areas(ws: &crate::workspace::Workspace, area: Rect, scroll: usize) -> Vec<Rect> {
    let mut rects = vec![Rect::default(); ws.tabs.len()];
    if area.width == 0 || area.height == 0 {
        return rects;
    }

    let mut x = area.x;
    let right = area.x + area.width;
    for (idx, rect) in rects.iter_mut().enumerate().skip(scroll) {
        if x >= right {
            break;
        }
        let desired = tab_width(ws, idx);
        let remaining = right.saturating_sub(x);
        let width = desired.min(remaining).max(1);
        *rect = Rect::new(x, area.y, width, area.height.max(1));
        x = x.saturating_add(width + 1);
    }
    rects
}

fn centered_tab_scroll(ws: &crate::workspace::Workspace, area: Rect) -> usize {
    let mut best_scroll = ws.active_tab;
    let mut best_distance = u16::MAX;
    let viewport_center = area.x.saturating_mul(2).saturating_add(area.width);

    for scroll in 0..=ws.active_tab {
        let rects = layout_tab_hit_areas(ws, area, scroll);
        let Some(active_rect) = rects.get(ws.active_tab).copied() else {
            continue;
        };
        if active_rect.width == 0 {
            continue;
        }

        let active_center = active_rect
            .x
            .saturating_mul(2)
            .saturating_add(active_rect.width);
        let distance = active_center.abs_diff(viewport_center);
        if distance <= best_distance {
            best_distance = distance;
            best_scroll = scroll;
        }
    }

    best_scroll
}

fn trailing_tab_controls_x(tab_hit_areas: &[Rect], fallback_x: u16) -> u16 {
    tab_hit_areas
        .iter()
        .rev()
        .find(|rect| rect.width > 0)
        .map(|rect| rect.x + rect.width)
        .unwrap_or(fallback_x)
}

fn max_tab_scroll(ws: &crate::workspace::Workspace, area: Rect) -> usize {
    (0..ws.tabs.len())
        .find(|&scroll| {
            layout_tab_hit_areas(ws, area, scroll)
                .last()
                .is_some_and(|rect| rect.width > 0)
        })
        .unwrap_or(0)
}

pub(crate) fn compute_tab_bar_view(
    ws: &crate::workspace::Workspace,
    area: Rect,
    current_scroll: usize,
    follow_active: bool,
    mouse_chrome: bool,
) -> TabBarView {
    if area.width == 0 || area.height == 0 {
        return TabBarView::default();
    }

    if !mouse_chrome {
        let max_scroll = max_tab_scroll(ws, area);
        let scroll = if follow_active {
            centered_tab_scroll(ws, area).min(max_scroll)
        } else {
            current_scroll.min(max_scroll)
        };
        return TabBarView {
            scroll,
            tab_hit_areas: layout_tab_hit_areas(ws, area, scroll),
            scroll_left_hit_area: Rect::default(),
            scroll_right_hit_area: Rect::default(),
            new_tab_hit_area: Rect::default(),
        };
    }

    let area_right = area.x + area.width;
    let all_tabs_area = Rect::new(
        area.x,
        area.y,
        area.width.saturating_sub(NEW_TAB_WIDTH),
        area.height,
    );
    let all_tabs = layout_tab_hit_areas(ws, all_tabs_area, 0);
    let overflow = all_tabs.iter().any(|rect| rect.width == 0);
    if !overflow {
        let new_tab_x = trailing_tab_controls_x(&all_tabs, area.x);
        let new_tab_hit_area = Rect::new(
            new_tab_x,
            area.y,
            area_right.saturating_sub(new_tab_x).min(NEW_TAB_WIDTH),
            area.height.max(1),
        );
        return TabBarView {
            scroll: 0,
            tab_hit_areas: all_tabs,
            scroll_left_hit_area: Rect::default(),
            scroll_right_hit_area: Rect::default(),
            new_tab_hit_area,
        };
    }

    let left_hit_area = Rect::new(
        area.x,
        area.y,
        TAB_SCROLL_BUTTON_WIDTH.min(area.width),
        area.height.max(1),
    );
    let tab_area_x = left_hit_area.x + left_hit_area.width;
    let reserved_trailing_width = NEW_TAB_WIDTH.saturating_add(TAB_SCROLL_BUTTON_WIDTH);
    let tab_area_right = area_right.saturating_sub(reserved_trailing_width);
    let tab_area = Rect::new(
        tab_area_x,
        area.y,
        tab_area_right.saturating_sub(tab_area_x),
        area.height,
    );

    let max_scroll = max_tab_scroll(ws, tab_area);
    let scroll = if follow_active {
        centered_tab_scroll(ws, tab_area).min(max_scroll)
    } else {
        current_scroll.min(max_scroll)
    };
    let tab_hit_areas = layout_tab_hit_areas(ws, tab_area, scroll);
    let trailing_x = trailing_tab_controls_x(&tab_hit_areas, tab_area_x).min(tab_area_right);
    let right_hit_area = Rect::new(
        trailing_x,
        area.y,
        area_right
            .saturating_sub(trailing_x)
            .min(TAB_SCROLL_BUTTON_WIDTH),
        area.height.max(1),
    );
    let new_tab_x = right_hit_area.x + right_hit_area.width;
    let new_tab_hit_area = Rect::new(
        new_tab_x,
        area.y,
        area_right.saturating_sub(new_tab_x).min(NEW_TAB_WIDTH),
        area.height.max(1),
    );

    TabBarView {
        scroll,
        tab_hit_areas,
        scroll_left_hit_area: left_hit_area,
        scroll_right_hit_area: right_hit_area,
        new_tab_hit_area,
    }
}

fn tab_drop_indicator_x(
    app: &AppState,
    ws: &crate::workspace::Workspace,
    insert_idx: usize,
) -> Option<u16> {
    let mut visible_tabs = app
        .view
        .tab_hit_areas
        .iter()
        .enumerate()
        .filter(|(_, rect)| rect.width > 0);
    let first_visible = visible_tabs.clone().next()?;
    let last_visible = visible_tabs.next_back().unwrap_or(first_visible);

    if insert_idx == 0 {
        return Some(if first_visible.0 == 0 {
            first_visible.1.x
        } else {
            app.view.tab_scroll_left_hit_area.x + app.view.tab_scroll_left_hit_area.width
        });
    }

    if let Some((_, rect)) = app
        .view
        .tab_hit_areas
        .iter()
        .enumerate()
        .find(|(idx, rect)| *idx == insert_idx && rect.width > 0)
    {
        return Some(rect.x.saturating_sub(1));
    }

    if insert_idx >= ws.tabs.len() {
        return Some(if last_visible.0 + 1 >= ws.tabs.len() {
            last_visible.1.x + last_visible.1.width
        } else {
            app.view.tab_scroll_right_hit_area.x.saturating_sub(1)
        });
    }

    None
}

/// Columns the tab's name occupies, excluding its marks and any width the
/// minimum-tab-width padding adds.
///
/// The switch cue is anchored to the name, not to the tab's hit area: a short
/// name in a minimum-width tab would otherwise get a bar running well past it.
pub(crate) fn tab_label_span(rect: Rect, label_width: u16) -> Option<(u16, u16)> {
    let marks = TAB_MARK_COLUMNS.saturating_mul(2);
    if rect.width <= marks || label_width == 0 {
        return None;
    }
    let start = rect.x.saturating_add(TAB_MARK_COLUMNS);
    let end = start.saturating_add(label_width).min(
        rect.x
            .saturating_add(rect.width.saturating_sub(TAB_MARK_COLUMNS)),
    );
    (end > start).then_some((start, end))
}

/// Where a mark sits on the selected tab's one-row perimeter.
///
/// The four corners of that box collapse onto the two mark columns, told apart
/// by whether the mark is underlined: the top-right and bottom-right corners
/// are the same cell, once above the line and once on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TabOrbitStep {
    /// A corner: both strokes united, at one of the mark columns.
    Corner { x: u16, opening: bool, bottom: bool },
    /// An edge run sweeping `from..=to`: an underline along the bottom, a lit
    /// run of the name along the top.
    Edge { from: u16, to: u16, bottom: bool },
}

/// Resolve a lap frame to the cells it draws.
///
/// `open_x` and `close_x` are the tab's mark columns; the name lies between
/// them. Returns `None` once the lap is over and the tab settles.
pub(crate) fn tab_orbit_step(open_x: u16, close_x: u16, frame: u16) -> Option<TabOrbitStep> {
    if frame >= TAB_ORBIT_FRAMES || close_x <= open_x {
        return None;
    }
    let (c, e) = (TAB_ORBIT_CORNER_FRAMES, TAB_ORBIT_EDGE_FRAMES);
    let inner_from = open_x + 1;
    let inner_to = close_x.saturating_sub(1);
    let span = inner_to.saturating_sub(inner_from).saturating_add(1);

    // Sweep `step` of `e` across the name, left to right.
    let sweep = |step: u16| -> (u16, u16) {
        let at = |s: u16| ((u32::from(s) * u32::from(span)) / u32::from(e)) as u16;
        let from = inner_from + at(step);
        let to = (inner_from + at(step + 1)).saturating_sub(1).max(from);
        (from, to.min(inner_to))
    };

    let step = if frame < c {
        TabOrbitStep::Corner {
            x: open_x,
            opening: true,
            bottom: false,
        }
    } else if frame < c + e {
        if span == 0 {
            return None;
        }
        let (from, to) = sweep(frame - c);
        TabOrbitStep::Edge {
            from,
            to,
            bottom: false,
        }
    } else if frame < c * 2 + e {
        TabOrbitStep::Corner {
            x: close_x,
            opening: false,
            bottom: false,
        }
    } else if frame < c * 3 + e {
        TabOrbitStep::Corner {
            x: close_x,
            opening: false,
            bottom: true,
        }
    } else if frame < c * 3 + e * 2 {
        if span == 0 {
            return None;
        }
        // The bottom leg runs the other way, so mirror the sweep.
        let (from, to) = sweep(e - 1 - (frame - (c * 3 + e)));
        TabOrbitStep::Edge {
            from,
            to,
            bottom: true,
        }
    } else {
        TabOrbitStep::Corner {
            x: open_x,
            opening: true,
            bottom: true,
        }
    };
    Some(step)
}

/// Draw one mark of the lap.
fn draw_tab_orbit_step(app: &AppState, frame: &mut Frame, clip: Rect, y: u16, step: TabOrbitStep) {
    let accent = app.palette.accent;
    let in_view = |x: u16| x >= clip.x && x < clip.x.saturating_add(clip.width);
    match step {
        TabOrbitStep::Corner { x, opening, bottom } => {
            if !in_view(x) {
                return;
            }
            let mut style = Style::default().fg(accent);
            if bottom {
                style = style
                    .add_modifier(Modifier::UNDERLINED)
                    .underline_color(accent);
            }
            frame.buffer_mut()[(x, y)]
                .set_symbol(if opening {
                    KAGI_MARK_OPEN
                } else {
                    KAGI_MARK_CLOSE
                })
                .set_style(style);
        }
        TabOrbitStep::Edge { from, to, bottom } => {
            for x in from..=to {
                if !in_view(x) {
                    continue;
                }
                let cell = &mut frame.buffer_mut()[(x, y)];
                if bottom {
                    // The bottom edge is an underline, so the name survives it.
                    let style = cell
                        .style()
                        .add_modifier(Modifier::UNDERLINED)
                        .underline_color(accent);
                    cell.set_style(style);
                } else {
                    // A cell holds one glyph, and the top edge shares its cells
                    // with the name. Underline is an attribute so the bottom
                    // edge can coexist with the text, but there is no overline
                    // modifier to match it — drawing a stroke here would evict
                    // the letter. So the top edge travels as colour instead.
                    let style = cell.style().fg(accent).add_modifier(Modifier::BOLD);
                    cell.set_style(style);
                }
            }
        }
    }
}

/// Run both marks once around the selected tab, half a lap apart.
fn render_tab_orbit(
    app: &AppState,
    ws: &crate::workspace::Workspace,
    frame: &mut Frame,
    area: Rect,
    label_y: u16,
) {
    let Some(orbit) = app.tab_orbit.as_ref() else {
        return;
    };
    let Some(rect) = app.view.tab_hit_areas.get(orbit.tab).copied() else {
        return;
    };
    let Some((label_start, label_end)) =
        tab_label_span(rect, display_width_u16(&tab_chrome_label(ws, orbit.tab)))
    else {
        return;
    };
    let (open_x, close_x) = (label_start.saturating_sub(1), label_end);

    // Half a lap apart, so they start where the settled tab draws them and
    // trade places by the end.
    for offset in [0, TAB_ORBIT_FRAMES / 2] {
        let at = (orbit.frame + offset) % TAB_ORBIT_FRAMES;
        if let Some(step) = tab_orbit_step(open_x, close_x, at) {
            draw_tab_orbit_step(app, frame, area, label_y, step);
        }
    }
}

pub(super) fn render_tab_bar(app: &AppState, frame: &mut Frame, area: Rect) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let Some(active_ws_idx) = app.active else {
        return;
    };
    let Some(ws) = app.workspaces.get(active_ws_idx) else {
        return;
    };
    let p = &app.palette;
    let label_y = area.y;
    let label_row = |rect: Rect| Rect::new(rect.x, label_y, rect.width, 1);

    frame.render_widget(
        Paragraph::new(" ".repeat(area.width as usize)).style(Style::default().bg(p.panel_bg)),
        area,
    );

    let first_visible_idx = app
        .view
        .tab_hit_areas
        .iter()
        .enumerate()
        .find(|(_, rect)| rect.width > 0)
        .map(|(idx, _)| idx);
    let last_visible_idx = app
        .view
        .tab_hit_areas
        .iter()
        .enumerate()
        .rev()
        .find(|(_, rect)| rect.width > 0)
        .map(|(idx, _)| idx);
    let can_scroll_left = app.view.tab_scroll_left_hit_area.width > 0 && app.tab_scroll > 0;
    let can_scroll_right = app.view.tab_scroll_right_hit_area.width > 0
        && last_visible_idx.is_some_and(|idx| idx + 1 < ws.tabs.len());

    if app.mouse_capture && app.view.tab_scroll_left_hit_area.width > 0 {
        let style = if can_scroll_left {
            Style::default().fg(p.overlay1)
        } else {
            Style::default().fg(p.overlay0).add_modifier(Modifier::DIM)
        };
        frame.render_widget(
            Paragraph::new(" < ").style(style),
            label_row(app.view.tab_scroll_left_hit_area),
        );
    }

    if app.mouse_capture && app.view.tab_scroll_right_hit_area.width > 0 {
        let style = if can_scroll_right {
            Style::default().fg(p.overlay1)
        } else {
            Style::default().fg(p.overlay0).add_modifier(Modifier::DIM)
        };
        frame.render_widget(
            Paragraph::new(" > ").style(style),
            label_row(app.view.tab_scroll_right_hit_area),
        );
    }

    for (idx, tab) in ws.tabs.iter().enumerate() {
        let Some(rect) = app.view.tab_hit_areas.get(idx).copied() else {
            break;
        };
        if rect.width == 0 {
            continue;
        }
        let active = idx == ws.active_tab;
        let auto_named = tab.is_auto_named();
        let (mark_style, name_style) = if active {
            let name = Style::default().fg(p.text);
            (
                Style::default().fg(p.accent),
                if auto_named {
                    name
                } else {
                    name.add_modifier(Modifier::BOLD)
                },
            )
        } else if auto_named {
            let dim = Style::default().fg(p.overlay0).add_modifier(Modifier::DIM);
            (dim, dim)
        } else {
            let quiet = Style::default().fg(p.overlay1);
            (quiet, quiet)
        };

        // While a switch is in flight the marks are in transit, so the tab they
        // are landing on must not draw a second, stationary pair.
        let (open, close) = if active && app.tab_orbit.is_none() {
            (KAGI_OPEN, KAGI_CLOSE)
        } else {
            ("  ", "  ")
        };

        let label = tab_chrome_label(ws, idx);
        let used = TAB_MARK_COLUMNS
            .saturating_mul(2)
            .saturating_add(display_width_u16(&label));
        let pad = rect.width.saturating_sub(used) as usize;
        let mut spans = vec![
            Span::styled(open, mark_style),
            Span::styled(label, name_style),
            Span::styled(close, mark_style),
        ];
        if pad > 0 {
            spans.push(Span::styled(" ".repeat(pad), name_style));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), label_row(rect));
    }

    if let Some(crate::app::state::DragState {
        target:
            crate::app::state::DragTarget::TabReorder {
                ws_idx,
                insert_idx: Some(insert_idx),
                ..
            },
    }) = &app.drag
    {
        if *ws_idx == active_ws_idx {
            if let Some(x) = tab_drop_indicator_x(app, ws, *insert_idx) {
                frame.buffer_mut()[(x.min(area.x + area.width.saturating_sub(1)), label_y)]
                    .set_symbol("│")
                    .set_style(Style::default().fg(p.accent));
            }
        }
    }

    if app.mouse_capture && app.view.new_tab_hit_area.width > 0 {
        frame.render_widget(
            Paragraph::new(" + ").style(Style::default().fg(p.overlay1)),
            label_row(app.view.new_tab_hit_area),
        );
    }

    if first_visible_idx.is_some_and(|idx| idx > 0) {
        let x = if app.mouse_capture && app.view.tab_scroll_left_hit_area.width > 0 {
            app.view.tab_scroll_left_hit_area.x + app.view.tab_scroll_left_hit_area.width
        } else {
            area.x
        };
        if x < area.x + area.width {
            frame.buffer_mut()[(x, label_y)]
                .set_symbol("…")
                .set_style(Style::default().fg(p.overlay0));
        }
    }
    if last_visible_idx.is_some_and(|idx| idx + 1 < ws.tabs.len()) {
        let x = if app.mouse_capture && app.view.tab_scroll_right_hit_area.width > 0 {
            app.view.tab_scroll_right_hit_area.x.saturating_sub(1)
        } else {
            area.x + area.width.saturating_sub(1)
        };
        if x >= area.x && x < area.x + area.width {
            frame.buffer_mut()[(x, label_y)]
                .set_symbol("…")
                .set_style(Style::default().fg(p.overlay0));
        }
    }

    render_tab_orbit(app, ws, frame, area, label_y);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::AppState;
    use crate::workspace::Workspace;
    use ratatui::{backend::TestBackend, Terminal};

    fn buffer_row_text(buffer: &ratatui::buffer::Buffer, area: Rect, row: u16) -> String {
        (area.x..area.x + area.width)
            .map(|x| buffer[(x, row)].symbol())
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    #[test]
    fn tab_bar_marks_zoomed_tabs_without_renaming_them() {
        let mut app = AppState::test_new();
        let mut ws = Workspace::test_new("test");
        ws.tabs[0].zoomed = true;
        let custom_tab = ws.test_add_tab(Some("test"));
        ws.tabs[custom_tab].zoomed = true;

        app.workspaces = vec![ws];
        app.active = Some(0);
        app.view.tab_bar_rect = Rect::new(0, 0, 30, 1);
        let view = compute_tab_bar_view(&app.workspaces[0], app.view.tab_bar_rect, 0, true, false);
        app.view.tab_hit_areas = view.tab_hit_areas;

        let backend = TestBackend::new(30, 1);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| render_tab_bar(&app, frame, app.view.tab_bar_rect))
            .unwrap();

        let buffer = terminal.backend().buffer();
        let row = buffer_row_text(buffer, app.view.tab_bar_rect, 0);
        let active = app.view.tab_hit_areas[0];
        assert_eq!(buffer[(active.x + 1, active.y)].symbol(), "｢");
        assert!(row.contains("1 Z｣"), "tab row: {row:?}");
        assert!(row.contains("test Z"), "tab row: {row:?}");
        assert_eq!(app.workspaces[0].tab_display_name(0).as_deref(), Some("1"));
        assert_eq!(
            app.workspaces[0].tab_display_name(custom_tab).as_deref(),
            Some("test")
        );
    }

    #[test]
    fn active_auto_named_tab_keeps_readable_weight() {
        let mut app = AppState::test_new();
        let ws = Workspace::test_new("test");

        app.workspaces = vec![ws];
        app.active = Some(0);
        app.view.tab_bar_rect = Rect::new(0, 0, 30, 1);
        let view = compute_tab_bar_view(&app.workspaces[0], app.view.tab_bar_rect, 0, true, false);
        app.view.tab_hit_areas = view.tab_hit_areas;

        let backend = TestBackend::new(30, 1);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| render_tab_bar(&app, frame, app.view.tab_bar_rect))
            .unwrap();

        let tab_rect = app.view.tab_hit_areas[0];
        let buffer = terminal.backend().buffer();
        // The mark carries the accent; the name stays readable text weight.
        let mark = buffer[(tab_rect.x, tab_rect.y)].style();
        let name = buffer[(tab_rect.x + TAB_MARK_COLUMNS, tab_rect.y)].style();

        assert_eq!(mark.fg, Some(app.palette.accent));
        assert_eq!(name.fg, Some(app.palette.text));
        assert!(!name.add_modifier.contains(Modifier::DIM));
        assert!(!name.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn active_tab_reads_as_quiet_text_without_a_filled_slab() {
        let mut app = AppState::test_new();
        let mut ws = Workspace::test_new("test");
        ws.tabs[0].set_custom_name("issue-tracker".into());

        app.workspaces = vec![ws];
        app.active = Some(0);
        app.view.tab_bar_rect = Rect::new(0, 0, 40, 1);
        let view = compute_tab_bar_view(&app.workspaces[0], app.view.tab_bar_rect, 0, true, false);
        app.view.tab_hit_areas = view.tab_hit_areas;

        let backend = TestBackend::new(40, 1);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| render_tab_bar(&app, frame, app.view.tab_bar_rect))
            .unwrap();

        let buffer = terminal.backend().buffer();
        let row = buffer_row_text(buffer, app.view.tab_bar_rect, 0);
        let tab_rect = app.view.tab_hit_areas[0];
        // The open mark is double-width, so assert it at the cell it occupies.
        assert_eq!(buffer[(tab_rect.x + 1, tab_rect.y)].symbol(), "｢");
        assert!(row.contains("issue-tracker｣"), "tab row: {row:?}");

        // The accent must not be painted as a background field anywhere.
        for x in tab_rect.x..tab_rect.x + tab_rect.width {
            assert_ne!(
                buffer[(x, tab_rect.y)].style().bg,
                Some(app.palette.accent),
                "column {x} still fills with the accent"
            );
        }
    }

    #[test]
    fn switch_cue_is_anchored_to_the_name_not_the_tab() {
        // A short name in a minimum-width tab must not get a bar running past it.
        let short = Rect::new(0, 0, MIN_TAB_WIDTH, 1);
        let (start, end) = tab_label_span(short, 1).expect("span exists");
        assert_eq!((start, end), (short.x + 2, short.x + 3));
        assert!(
            end < short.x + short.width - TAB_MARK_COLUMNS,
            "bar should stop short of the padded tab edge"
        );

        // A name that fills its tab spans everything between the marks.
        let full = Rect::new(0, 0, 17, 1);
        assert_eq!(tab_label_span(full, 13), Some((2, 15)));

        // Nothing to underline when the tab is all marks, or has no name.
        assert_eq!(tab_label_span(Rect::new(0, 0, 4, 1), 3), None);
        assert_eq!(tab_label_span(full, 0), None);
    }

    #[test]
    fn a_lap_visits_all_four_corners_and_both_edges() {
        // The point of the lap is watching a corner flatten into a stroke and
        // reform at the next corner, so every corner must get frames of its own.
        let (open_x, close_x) = (4u16, 18u16);
        let mut corners = Vec::new();
        let mut edges = Vec::new();
        for f in 0..TAB_ORBIT_FRAMES {
            match tab_orbit_step(open_x, close_x, f).expect("frame in the lap") {
                TabOrbitStep::Corner { x, opening, bottom } => {
                    corners.push((x, opening, bottom));
                }
                TabOrbitStep::Edge { bottom, .. } => edges.push(bottom),
            }
        }
        corners.dedup();
        assert_eq!(
            corners,
            vec![
                (open_x, true, false),   // top-left
                (close_x, false, false), // top-right
                (close_x, false, true),  // bottom-right
                (open_x, true, true),    // bottom-left
            ],
            "lap corners: {corners:?}"
        );
        edges.dedup();
        assert_eq!(edges, vec![false, true], "top edge then bottom edge");

        // Past the last frame the tab settles.
        assert_eq!(tab_orbit_step(open_x, close_x, TAB_ORBIT_FRAMES), None);
    }

    #[test]
    fn lap_edges_sweep_opposite_ways_and_cover_the_name() {
        let (open_x, close_x) = (4u16, 18u16);
        let (mut top, mut bottom) = (Vec::new(), Vec::new());
        for f in 0..TAB_ORBIT_FRAMES {
            if let Some(TabOrbitStep::Edge {
                from,
                to,
                bottom: is_bottom,
            }) = tab_orbit_step(open_x, close_x, f)
            {
                let target = if is_bottom { &mut bottom } else { &mut top };
                target.push((from, to));
            }
        }

        // The top runs left to right, the bottom comes back right to left.
        assert!(top.windows(2).all(|w| w[1].0 >= w[0].0), "top: {top:?}");
        assert!(
            bottom.windows(2).all(|w| w[1].0 <= w[0].0),
            "bottom: {bottom:?}"
        );
        // Between them they cover every cell of the name.
        for run in [&top, &bottom] {
            let covered: std::collections::HashSet<u16> =
                run.iter().flat_map(|(a, b)| *a..=*b).collect();
            assert_eq!(
                covered.len(),
                usize::from(close_x - open_x - 1),
                "a leg skipped part of the name: {run:?}"
            );
        }
    }

    #[test]
    fn the_two_marks_stay_half_a_lap_apart() {
        // They begin where the settled tab draws them, opposite corners, and
        // trade places over the lap.
        let (open_x, close_x) = (4u16, 18u16);
        let half = TAB_ORBIT_FRAMES / 2;

        assert_eq!(
            tab_orbit_step(open_x, close_x, 0),
            Some(TabOrbitStep::Corner {
                x: open_x,
                opening: true,
                bottom: false
            })
        );
        assert_eq!(
            tab_orbit_step(open_x, close_x, half),
            Some(TabOrbitStep::Corner {
                x: close_x,
                opening: false,
                bottom: true
            })
        );
    }

    #[test]
    fn no_leg_of_the_lap_erases_the_name() {
        // A cell holds one glyph. The bottom edge is an underline attribute and
        // the top edge is a colour sweep, so the name survives every frame.
        let mut app = AppState::test_new();
        let mut ws = Workspace::test_new("test");
        ws.tabs[0].set_custom_name("issue-tracker".into());

        app.workspaces = vec![ws];
        app.active = Some(0);
        app.view.tab_bar_rect = Rect::new(0, 0, 40, 1);
        let view = compute_tab_bar_view(&app.workspaces[0], app.view.tab_bar_rect, 0, true, false);
        app.view.tab_hit_areas = view.tab_hit_areas;

        for frame_idx in 0..TAB_ORBIT_FRAMES {
            app.tab_orbit = Some(crate::app::state::TabOrbit {
                tab: 0,
                frame: frame_idx,
            });

            let backend = TestBackend::new(40, 1);
            let mut terminal = Terminal::new(backend).unwrap();
            terminal
                .draw(|frame| render_tab_bar(&app, frame, app.view.tab_bar_rect))
                .unwrap();

            let row = buffer_row_text(terminal.backend().buffer(), app.view.tab_bar_rect, 0);
            assert!(
                row.contains("issue-tracker"),
                "frame {frame_idx} lost the name: {row:?}"
            );
        }
    }

    #[test]
    fn the_top_leg_lights_the_name_and_the_bottom_leg_underlines_it() {
        let mut app = AppState::test_new();
        let mut ws = Workspace::test_new("test");
        ws.tabs[0].set_custom_name("issue-tracker".into());

        app.workspaces = vec![ws];
        app.active = Some(0);
        app.view.tab_bar_rect = Rect::new(0, 0, 40, 1);
        let view = compute_tab_bar_view(&app.workspaces[0], app.view.tab_bar_rect, 0, true, false);
        app.view.tab_hit_areas = view.tab_hit_areas;
        let tab = app.view.tab_hit_areas[0];
        let (start, end) = tab_label_span(tab, 13).expect("span");

        let mut lit = false;
        let mut underlined = false;
        for frame_idx in 0..TAB_ORBIT_FRAMES {
            app.tab_orbit = Some(crate::app::state::TabOrbit {
                tab: 0,
                frame: frame_idx,
            });
            let backend = TestBackend::new(40, 1);
            let mut terminal = Terminal::new(backend).unwrap();
            terminal
                .draw(|frame| render_tab_bar(&app, frame, app.view.tab_bar_rect))
                .unwrap();
            let buffer = terminal.backend().buffer();
            for x in start..end {
                let style = buffer[(x, 0)].style();
                lit |= style.fg == Some(app.palette.accent);
                underlined |= style.add_modifier.contains(Modifier::UNDERLINED);
            }
        }

        assert!(lit, "the top leg never lit the name");
        assert!(underlined, "the bottom leg never underlined the name");
    }

    #[test]
    fn the_bottom_leg_never_erases_the_name() {
        let mut app = AppState::test_new();
        let mut ws = Workspace::test_new("test");
        ws.tabs[0].set_custom_name("issue-tracker".into());

        app.workspaces = vec![ws];
        app.active = Some(0);
        app.view.tab_bar_rect = Rect::new(0, 0, 40, 1);
        let view = compute_tab_bar_view(&app.workspaces[0], app.view.tab_bar_rect, 0, true, false);
        app.view.tab_hit_areas = view.tab_hit_areas;

        // Half-way through the lap neither mark is on the top edge, so nothing
        // is overwritten: one mark sits underlined at the closing column while
        // the other has just reached the opening one.
        app.tab_orbit = Some(crate::app::state::TabOrbit {
            tab: 0,
            frame: TAB_ORBIT_FRAMES / 2,
        });

        let backend = TestBackend::new(40, 1);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| render_tab_bar(&app, frame, app.view.tab_bar_rect))
            .unwrap();

        let buffer = terminal.backend().buffer();
        let row = buffer_row_text(buffer, app.view.tab_bar_rect, 0);
        assert!(row.contains("issue-tracker"), "row: {row:?}");

        // The mark on the bottom edge is underlined; the one above it is not.
        let tab = app.view.tab_hit_areas[0];
        let (start, end) = tab_label_span(tab, 13).expect("span");
        let underlined = |x: u16| {
            buffer[(x, 0)]
                .style()
                .add_modifier
                .contains(Modifier::UNDERLINED)
        };
        assert!(underlined(end), "closing mark should be on the bottom edge");
        assert!(
            !underlined(start - 1),
            "opening mark should be on the top edge"
        );
    }

    #[test]
    fn tab_widths_are_stable_across_focus_changes() {
        let mut ws = Workspace::test_new("test");
        ws.tabs[0].set_custom_name("issue-tracker".into());
        ws.test_add_tab(Some("logs"));
        let area = Rect::new(0, 0, 60, 1);

        let before: Vec<Rect> = layout_tab_hit_areas(&ws, area, 0);
        ws.switch_tab(1);
        let after: Vec<Rect> = layout_tab_hit_areas(&ws, area, 0);

        // Every tab reserves the mark columns, so focus never reflows the row.
        assert_eq!(before, after);
    }

    #[test]
    fn zoom_marker_counts_toward_tab_width() {
        let mut ws = Workspace::test_new("test");
        ws.tabs[0].set_custom_name("abcdefgh".into());
        ws.tabs[0].zoomed = true;

        assert_eq!(tab_width(&ws, 0), 14);
    }

    #[test]
    fn tab_width_uses_display_width_for_cjk_labels() {
        let mut ws = Workspace::test_new("test");
        ws.tabs[0].set_custom_name("提交 herdr 的反馈".into());

        assert_eq!(
            tab_width(&ws, 0),
            display_width_u16("提交 herdr 的反馈") + 4
        );
    }

    #[test]
    fn tab_bar_renders_trailing_cjk_character() {
        let mut app = AppState::test_new();
        let mut ws = Workspace::test_new("test");
        ws.tabs[0].set_custom_name("提交 herdr 的反馈".into());

        app.active = Some(0);
        app.workspaces = vec![ws];
        app.view.tab_bar_rect = Rect::new(0, 0, 30, 1);
        let view = compute_tab_bar_view(&app.workspaces[0], app.view.tab_bar_rect, 0, true, false);
        app.view.tab_hit_areas = view.tab_hit_areas;

        let backend = TestBackend::new(30, 1);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| render_tab_bar(&app, frame, app.view.tab_bar_rect))
            .unwrap();

        let row = buffer_row_text(terminal.backend().buffer(), app.view.tab_bar_rect, 0);
        assert!(row.contains('馈'), "tab row: {row:?}");
    }
}
