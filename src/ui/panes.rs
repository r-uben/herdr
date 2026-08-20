use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph},
    Frame,
};

use super::scrollbar::{render_pane_scrollbar, should_show_scrollbar};
#[cfg(test)]
use super::text::display_width;
use super::text::truncate_end;
use super::widgets::panel_contrast_fg;
use crate::app::state::Palette;
use crate::app::{AppState, Mode, PANE_ORBIT_CORNER_FRAMES, PANE_ORBIT_EDGE_FRAMES};
use crate::layout::PaneInfo;
use crate::popup_size::resolve_popup_geometry;
use crate::terminal::{TerminalRuntime, TerminalRuntimeRegistry};

pub(crate) fn pane_is_scrolled_back(rt: &TerminalRuntime) -> bool {
    rt.scroll_metrics()
        .is_some_and(|metrics| metrics.offset_from_bottom > 0)
}

fn pane_border_title(label: &str, pane_width: u16, _focused: bool) -> Option<String> {
    let label = label.trim();
    if label.is_empty() || pane_width <= 4 {
        return None;
    }
    let max_label_width = pane_width.saturating_sub(4) as usize;
    Some(format!(" {} ", truncate_end(label, max_label_width)))
}

// Full view computation reaches this helper for active and background panes.
// Keep terminal queries narrow, allocation-free, and short under the core lock.
fn terminal_inner_rect(rt: &TerminalRuntime, pane_inner: Rect, pane_scrollbars: bool) -> Rect {
    if !pane_scrollbars || pane_inner.width <= 4 || rt.alternate_screen_active() {
        return pane_inner;
    }

    Rect::new(
        pane_inner.x,
        pane_inner.y,
        pane_inner.width.saturating_sub(1),
        pane_inner.height,
    )
}

pub(crate) fn pane_inner_rect(area: Rect, borders: Borders) -> Rect {
    if borders.is_empty() {
        area
    } else {
        Block::default().borders(borders).inner(area)
    }
}

fn ranges_overlap(a_start: u16, a_len: u16, b_start: u16, b_len: u16) -> bool {
    a_start < b_start.saturating_add(b_len) && b_start < a_start.saturating_add(a_len)
}

fn pane_to_right<'a>(info: &PaneInfo, panes: &'a [PaneInfo]) -> Option<&'a PaneInfo> {
    let right = info.rect.x.saturating_add(info.rect.width);
    panes.iter().find(|other| {
        other.id != info.id
            && other.rect.x == right
            && ranges_overlap(
                info.rect.y,
                info.rect.height,
                other.rect.y,
                other.rect.height,
            )
    })
}

fn pane_below<'a>(info: &PaneInfo, panes: &'a [PaneInfo]) -> Option<&'a PaneInfo> {
    let bottom = info.rect.y.saturating_add(info.rect.height);
    panes.iter().find(|other| {
        other.id != info.id
            && other.rect.y == bottom
            && ranges_overlap(info.rect.x, info.rect.width, other.rect.x, other.rect.width)
    })
}

fn shrink_for_one_cell_gap(size: u16) -> u16 {
    if size > 1 {
        size - 1
    } else {
        size
    }
}

fn outer_bounds(panes: &[PaneInfo]) -> (u16, u16, u16, u16) {
    let outer_left = panes.iter().map(|info| info.rect.x).min().unwrap_or(0);
    let outer_top = panes.iter().map(|info| info.rect.y).min().unwrap_or(0);
    let outer_right = panes
        .iter()
        .map(|info| info.rect.x.saturating_add(info.rect.width))
        .max()
        .unwrap_or(0);
    let outer_bottom = panes
        .iter()
        .map(|info| info.rect.y.saturating_add(info.rect.height))
        .max()
        .unwrap_or(0);
    (outer_left, outer_top, outer_right, outer_bottom)
}

pub(crate) fn apply_pane_chrome(
    panes: Vec<PaneInfo>,
    pane_borders: bool,
    pane_gaps: bool,
    pane_outer_borders: bool,
) -> Vec<PaneInfo> {
    let multi_pane = panes.len() > 1;
    let (outer_left, outer_top, outer_right, outer_bottom) = outer_bounds(&panes);
    panes
        .iter()
        .cloned()
        .map(|mut info| {
            let right_neighbor = multi_pane.then(|| pane_to_right(&info, &panes)).flatten();
            let below_neighbor = multi_pane.then(|| pane_below(&info, &panes)).flatten();

            if multi_pane && pane_gaps && !pane_borders {
                if right_neighbor.is_some() {
                    info.rect.width = shrink_for_one_cell_gap(info.rect.width);
                }
                if below_neighbor.is_some() {
                    info.rect.height = shrink_for_one_cell_gap(info.rect.height);
                }
            }

            info.borders = if !multi_pane || !pane_borders {
                Borders::NONE
            } else {
                let mut borders = Borders::ALL;
                if !pane_gaps {
                    if right_neighbor.is_some() {
                        borders.remove(Borders::RIGHT);
                    }
                    if below_neighbor.is_some() {
                        borders.remove(Borders::BOTTOM);
                    }
                }
                if !pane_outer_borders {
                    if info.rect.x == outer_left {
                        borders.remove(Borders::LEFT);
                    }
                    if info.rect.y == outer_top {
                        borders.remove(Borders::TOP);
                    }
                    if info.rect.x.saturating_add(info.rect.width) == outer_right {
                        borders.remove(Borders::RIGHT);
                    }
                    if info.rect.y.saturating_add(info.rect.height) == outer_bottom {
                        borders.remove(Borders::BOTTOM);
                    }
                }
                borders
            };
            info
        })
        .collect()
}

fn runtime_for_tab_pane<'a>(
    terminal_runtimes: &'a TerminalRuntimeRegistry,
    tab: &'a crate::workspace::Tab,
    pane_id: crate::layout::PaneId,
) -> Option<(&'a crate::terminal::TerminalId, &'a TerminalRuntime)> {
    let terminal_id = tab.terminal_id(pane_id)?;
    #[cfg(test)]
    if let Some(runtime) = tab.runtimes.get(&pane_id) {
        return Some((terminal_id, runtime));
    }
    terminal_runtimes
        .get(terminal_id)
        .map(|runtime| (terminal_id, runtime))
}

fn stable_scrollbar_gutter(
    rt: &TerminalRuntime,
    pane_inner: Rect,
    pane_scrollbars: bool,
) -> (Rect, Option<Rect>) {
    let inner_rect = terminal_inner_rect(rt, pane_inner, pane_scrollbars);
    if inner_rect == pane_inner {
        return (inner_rect, None);
    }
    let gutter = Rect::new(
        pane_inner.x + pane_inner.width.saturating_sub(1),
        pane_inner.y,
        1,
        pane_inner.height,
    );
    let scrollbar_rect = rt
        .scroll_metrics()
        .filter(|metrics| should_show_scrollbar(*metrics))
        .map(|_| gutter);

    (inner_rect, scrollbar_rect)
}

/// Resize every visible runtime in a tab to the geometry it would receive if the tab were selected.
pub(super) fn resize_tab_panes(
    app: &AppState,
    terminal_runtimes: &TerminalRuntimeRegistry,
    tab: &crate::workspace::Tab,
    area: Rect,
    cell_size: crate::kitty_graphics::HostCellSize,
) {
    let multi_pane = tab.layout.pane_count() > 1;

    if tab.zoomed {
        let focused_id = tab.layout.focused();
        if let Some((terminal_id, rt)) = runtime_for_tab_pane(terminal_runtimes, tab, focused_id) {
            let borders = if multi_pane && app.pane_borders && app.pane_outer_borders {
                Borders::ALL
            } else {
                Borders::NONE
            };
            let pane_inner = pane_inner_rect(area, borders);
            let inner_rect = terminal_inner_rect(rt, pane_inner, app.pane_scrollbars);
            if !app.direct_attach_resize_locks.contains(terminal_id) {
                rt.resize(
                    inner_rect.height,
                    inner_rect.width,
                    cell_size.width_px,
                    cell_size.height_px,
                );
            }
        }
        return;
    }

    for info in apply_pane_chrome(
        tab.layout.panes(area),
        app.pane_borders,
        app.pane_gaps,
        app.pane_outer_borders,
    ) {
        let pane_inner = pane_inner_rect(info.rect, info.borders);

        if let Some((terminal_id, rt)) = runtime_for_tab_pane(terminal_runtimes, tab, info.id) {
            let inner_rect = terminal_inner_rect(rt, pane_inner, app.pane_scrollbars);
            if !app.direct_attach_resize_locks.contains(terminal_id) {
                rt.resize(
                    inner_rect.height,
                    inner_rect.width,
                    cell_size.width_px,
                    cell_size.height_px,
                );
            }
        }
    }
}

/// Compute pane layout info and optionally resize pane runtimes to match.
pub(super) fn compute_pane_infos(
    app: &AppState,
    terminal_runtimes: &TerminalRuntimeRegistry,
    area: Rect,
    resize_panes: bool,
    cell_size: crate::kitty_graphics::HostCellSize,
) -> Vec<PaneInfo> {
    let Some(ws_idx) = app.active else {
        return Vec::new();
    };
    let Some(ws) = app.workspaces.get(ws_idx) else {
        return Vec::new();
    };

    let multi_pane = ws.layout.pane_count() > 1;

    if ws.zoomed {
        let focused_id = ws.layout.focused();
        let borders = if multi_pane && app.pane_borders && app.pane_outer_borders {
            Borders::ALL
        } else {
            Borders::NONE
        };
        let pane_inner = pane_inner_rect(area, borders);
        let mut inner_rect = pane_inner;
        let mut scrollbar_rect = None;
        if let Some(rt) = app.runtime_for_pane_in_workspace(terminal_runtimes, ws_idx, focused_id) {
            (inner_rect, scrollbar_rect) =
                stable_scrollbar_gutter(rt, pane_inner, app.pane_scrollbars);
            if resize_panes
                && ws.terminal_id(focused_id).is_some_and(|terminal_id| {
                    !app.direct_attach_resize_locks.contains(terminal_id)
                })
            {
                rt.resize(
                    inner_rect.height,
                    inner_rect.width,
                    cell_size.width_px,
                    cell_size.height_px,
                );
            }
        }
        return vec![PaneInfo {
            id: focused_id,
            rect: area,
            inner_rect,
            scrollbar_rect,
            borders,
            is_focused: true,
        }];
    }

    let mut pane_infos = apply_pane_chrome(
        ws.layout.panes(area),
        app.pane_borders,
        app.pane_gaps,
        app.pane_outer_borders,
    );

    for info in &mut pane_infos {
        let pane_inner = pane_inner_rect(info.rect, info.borders);

        let mut inner_rect = pane_inner;
        let mut scrollbar_rect = None;
        if let Some(rt) = app.runtime_for_pane_in_workspace(terminal_runtimes, ws_idx, info.id) {
            (inner_rect, scrollbar_rect) =
                stable_scrollbar_gutter(rt, pane_inner, app.pane_scrollbars);
            if resize_panes
                && ws.terminal_id(info.id).is_some_and(|terminal_id| {
                    !app.direct_attach_resize_locks.contains(terminal_id)
                })
            {
                rt.resize(
                    inner_rect.height,
                    inner_rect.width,
                    cell_size.width_px,
                    cell_size.height_px,
                );
            }
        }

        info.inner_rect = inner_rect;
        info.scrollbar_rect = scrollbar_rect;
    }

    pane_infos
}

pub(super) fn render_panes(
    app: &AppState,
    terminal_runtimes: &TerminalRuntimeRegistry,
    frame: &mut Frame,
    pane_infos: &[PaneInfo],
    split_borders: &[crate::layout::SplitBorder],
) {
    let Some(ws_idx) = app.active else {
        return;
    };
    let Some(ws) = app.workspaces.get(ws_idx) else {
        return;
    };

    let multi_pane = ws.layout.pane_count() > 1;
    let terminal_active = app.mode == Mode::Terminal;

    for info in pane_infos {
        if let Some(rt) = app.runtime_for_pane_in_workspace(terminal_runtimes, ws_idx, info.id) {
            let show_cursor = info.is_focused
                && terminal_active
                && !pane_is_scrolled_back(rt)
                && app.pane_exposes_host_cursor(ws_idx, info.id);
            rt.render(frame, info.inner_rect, show_cursor);
            render_pane_scrollbar(app, frame, info, rt);

            let should_dim = !info.is_focused && multi_pane && !terminal_active;
            if should_dim {
                let inner = info.inner_rect;
                let buf = frame.buffer_mut();
                for y in inner.y..inner.y + inner.height {
                    for x in inner.x..inner.x + inner.width {
                        let cell = &mut buf[(x, y)];
                        cell.set_style(cell.style().add_modifier(Modifier::DIM));
                    }
                }
            }

            let (copy_search_top, copy_search_bottom, copy_search_matches) =
                validated_copy_mode_search_matches(app, info, rt);
            render_copy_mode_search_highlights(
                app,
                frame,
                info,
                copy_search_top,
                copy_search_bottom,
                &copy_search_matches,
                false,
            );
            render_selection_highlight(
                &app.selection,
                frame,
                info.id,
                info.inner_rect,
                rt.scroll_metrics(),
                &app.palette,
                app.host_terminal_theme,
            );
            render_copy_mode_search_highlights(
                app,
                frame,
                info,
                copy_search_top,
                copy_search_bottom,
                &copy_search_matches,
                true,
            );
            render_copy_mode_cursor(app, frame, info);
        }
    }

    render_pane_borders(app, ws, pane_infos, split_borders, frame);
}

pub(crate) fn popup_pane_rects(app: &AppState, area: Rect) -> Option<(Rect, Rect)> {
    let popup = app.popup_pane.as_ref()?;
    resolve_popup_geometry(popup.width, popup.height, area)
        .map(|geometry| (geometry.outer, geometry.inner))
}

pub(super) fn resize_popup_pane(
    app: &AppState,
    terminal_runtimes: &TerminalRuntimeRegistry,
    area: Rect,
    cell_size: crate::kitty_graphics::HostCellSize,
) {
    let Some(popup) = app.popup_pane.as_ref() else {
        return;
    };
    let Some((_outer, inner)) = popup_pane_rects(app, area) else {
        return;
    };
    if app.direct_attach_resize_locks.contains(&popup.terminal_id) {
        return;
    }
    if let Some(rt) = terminal_runtimes.get(&popup.terminal_id) {
        rt.resize(
            inner.height,
            inner.width,
            cell_size.width_px,
            cell_size.height_px,
        );
    }
}

pub(super) fn render_popup_pane(
    app: &AppState,
    terminal_runtimes: &TerminalRuntimeRegistry,
    frame: &mut Frame,
    area: Rect,
) {
    let Some(popup) = app.popup_pane.as_ref() else {
        return;
    };
    let Some((outer, inner)) = popup_pane_rects(app, area) else {
        return;
    };
    let Some(rt) = terminal_runtimes.get(&popup.terminal_id) else {
        return;
    };
    let title = app
        .terminals
        .get(&popup.terminal_id)
        .and_then(|terminal| terminal.manual_label.as_deref())
        .unwrap_or("popup");
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(app.palette.accent))
        .title(pane_border_title(title, outer.width, true).unwrap_or_default())
        .style(Style::default().bg(app.palette.panel_bg));
    frame.render_widget(Clear, outer);
    frame.render_widget(block, outer);
    rt.render(frame, inner, !pane_is_scrolled_back(rt));
}

#[derive(Clone, Copy, Default)]
struct LineCell {
    up: bool,
    down: bool,
    left: bool,
    right: bool,
}

fn render_pane_borders(
    app: &AppState,
    ws: &crate::workspace::Workspace,
    pane_infos: &[PaneInfo],
    split_borders: &[crate::layout::SplitBorder],
    frame: &mut Frame,
) {
    if !app.pane_borders || pane_infos.iter().all(|info| info.borders.is_empty()) {
        return;
    }

    let mut cells = std::collections::HashMap::<(u16, u16), LineCell>::new();
    for info in pane_infos {
        add_pane_border_cells(&mut cells, info);
    }
    add_split_border_cells(app.pane_gaps, split_borders, &mut cells);

    let border_color = app.palette.pane_border_color();
    let focused_border_color = app.palette.pane_border_focused_color();
    let buf = frame.buffer_mut();
    let area = buf.area;
    // Resolve the hovered edge once; the loop below only does integer
    // comparisons against it, so hover costs nothing per rendered cell.
    let hovered = hovered_border_span(app);
    for ((x, y), line) in cells {
        if x < area.x
            || x >= area.x.saturating_add(area.width)
            || y < area.y
            || y >= area.y.saturating_add(area.height)
        {
            continue;
        }
        let focused = pane_infos
            .iter()
            .any(|info| info.is_focused && line_touches_pane(x, y, info, app.pane_gaps));
        let symbol = line_cell_symbol(line);
        if symbol.is_empty() {
            continue;
        }
        let cell = &mut buf[(x, y)];
        cell.set_symbol(symbol);
        let color = if focused {
            focused_border_color
        } else if hovered.is_some_and(|span| span.contains(x, y)) {
            // Reuse the focused seam color rather than the global accent so a
            // hovered edge still honours theme.custom.pane_border_focused.
            focused_border_color
        } else {
            border_color
        };
        cell.set_style(Style::default().fg(color));
    }

    render_pane_border_titles(app, ws, pane_infos, frame);
    render_pane_focus_markers(app, ws, pane_infos, frame);
    render_pane_focus_orbit(app, pane_infos, frame);
}

/// Cells on a pane border's perimeter, walking clockwise from the top-left.
pub(crate) fn pane_ring_len(rect: Rect) -> u16 {
    if rect.width < 2 || rect.height < 2 {
        return 0;
    }
    (rect.width - 1)
        .saturating_mul(2)
        .saturating_add((rect.height - 1).saturating_mul(2))
}

/// Resolve a clockwise ring position to a border cell and the stroke that
/// survives there.
///
/// A corner keeps both of its strokes; running an edge leaves only the stroke
/// that lies along it. Unlike the tab row, a pane already draws this perimeter,
/// so the mark costs no extra rows or columns at all.
pub(crate) fn pane_ring_mark(rect: Rect, position: u16) -> Option<(u16, u16, &'static str)> {
    let ring = pane_ring_len(rect);
    if ring == 0 {
        return None;
    }
    let (w, h) = (rect.width, rect.height);
    let right = rect.x + w - 1;
    let bottom = rect.y + h - 1;
    let (top_run, side_run) = (w - 1, h - 1);
    let p = position % ring;

    let mark = if p < top_run {
        // Top edge, travelling right.
        let symbol = if p == 0 { "┌" } else { "─" };
        (rect.x + p, rect.y, symbol)
    } else if p < top_run + side_run {
        // Right edge, travelling down.
        let step = p - top_run;
        let symbol = if step == 0 { "┐" } else { "│" };
        (right, rect.y + step, symbol)
    } else if p < top_run * 2 + side_run {
        // Bottom edge, travelling left.
        let step = p - (top_run + side_run);
        let symbol = if step == 0 { "┘" } else { "─" };
        (right - step, bottom, symbol)
    } else {
        // Left edge, travelling up.
        let step = p - (top_run * 2 + side_run);
        let symbol = if step == 0 { "└" } else { "│" };
        (rect.x, bottom - step, symbol)
    };
    Some(mark)
}

/// Ring positions of the four corners, and the cells each edge spans.
fn pane_ring_legs(rect: Rect) -> Option<([u16; 4], [u16; 4])> {
    if pane_ring_len(rect) == 0 {
        return None;
    }
    let (top, side) = (rect.width - 1, rect.height - 1);
    Some(([0, top, top + side, top * 2 + side], [top, side, top, side]))
}

/// Ring positions to draw on `frame`, as an inclusive range.
///
/// The lap is scheduled leg by leg rather than at uniform speed, because a wide
/// pane's perimeter is far longer than the frame budget: at constant speed the
/// mark jumps many cells per frame and lands on a corner only by accident, so
/// the corner-to-line-to-corner change never actually renders. Giving each
/// corner its own frames guarantees you see `┌` flatten to `─`, reform as `┐`,
/// and drop to `│`.
pub(crate) fn pane_orbit_frame_range(rect: Rect, frame: u16) -> Option<(u16, u16)> {
    let (starts, lens) = pane_ring_legs(rect)?;
    let block_frames = PANE_ORBIT_CORNER_FRAMES + PANE_ORBIT_EDGE_FRAMES;
    let leg = usize::from(frame / block_frames);
    if leg >= starts.len() {
        return None;
    }
    let within = frame % block_frames;
    let start = starts[leg];

    // The corner sits still long enough to be read.
    if within < PANE_ORBIT_CORNER_FRAMES {
        return Some((start, start));
    }

    // Then the flattened stroke sweeps the cells between this corner and the next.
    let span = lens[leg].saturating_sub(1);
    if span == 0 {
        return Some((start, start));
    }
    let step = within - PANE_ORBIT_CORNER_FRAMES;
    let at = |s: u16| -> u16 {
        ((u32::from(s) * u32::from(span)) / u32::from(PANE_ORBIT_EDGE_FRAMES)) as u16
    };
    let from = start + 1 + at(step);
    let to = (start + 1 + at(step + 1)).min(start + span);
    Some((from, to.max(from)))
}

/// Run a mark once around the newly focused pane's border.
fn render_pane_focus_orbit(app: &AppState, pane_infos: &[PaneInfo], frame: &mut Frame) {
    let Some(orbit) = app.pane_focus_orbit else {
        return;
    };
    let Some(info) = pane_infos
        .iter()
        .find(|info| info.is_focused && !info.borders.is_empty())
    else {
        return;
    };
    let rect = info.rect;
    let Some((from, to)) = pane_orbit_frame_range(rect, orbit) else {
        return;
    };

    let area = frame.area();
    let buf = frame.buffer_mut();
    let style = Style::default()
        .fg(app.palette.accent)
        .add_modifier(Modifier::BOLD);

    for position in from..=to {
        let Some((x, y, symbol)) = pane_ring_mark(rect, position) else {
            continue;
        };
        set_marker_cell(buf, area, x, y, symbol, style);
    }
}

const FOCUS_MARKER_LEFT: &str = "▶";
const FOCUS_MARKER_RIGHT: &str = "◀";
const FOCUS_MARKER_TOP: &str = "▼";
const FOCUS_MARKER_BOTTOM: &str = "▲";
const FOCUS_MARKER_MIN_EXTENT: u16 = 3;

fn render_pane_focus_markers(
    app: &AppState,
    ws: &crate::workspace::Workspace,
    pane_infos: &[PaneInfo],
    frame: &mut Frame,
) {
    if !app.pane_focus_markers || pane_infos.len() <= 1 {
        return;
    }
    let Some(info) = pane_infos.iter().find(|info| info.is_focused) else {
        return;
    };
    let rect = info.rect;
    if rect.width == 0 || rect.height == 0 {
        return;
    }

    let (outer_left, outer_top, outer_right, outer_bottom) = outer_bounds(pane_infos);
    let right = rect.x.saturating_add(rect.width);
    let bottom = rect.y.saturating_add(rect.height);
    let style = Style::default()
        .fg(app.palette.accent)
        .add_modifier(Modifier::BOLD);
    let area = frame.area();
    let buf = frame.buffer_mut();

    if rect.height >= FOCUS_MARKER_MIN_EXTENT {
        let mid_y = rect.y.saturating_add(rect.height / 2);
        if rect.x > outer_left {
            set_marker_cell(buf, area, rect.x, mid_y, FOCUS_MARKER_LEFT, style);
        }
        if right < outer_right {
            let x = if app.pane_gaps {
                right.saturating_sub(1)
            } else {
                right
            };
            set_marker_cell(buf, area, x, mid_y, FOCUS_MARKER_RIGHT, style);
        }
    }

    if rect.width >= FOCUS_MARKER_MIN_EXTENT {
        let mid_x = rect.x.saturating_add(rect.width / 2);
        if rect.y > outer_top && pane_border_title_text(app, ws, info).is_none() {
            set_marker_cell(buf, area, mid_x, rect.y, FOCUS_MARKER_TOP, style);
        }
        if bottom < outer_bottom {
            let y = if app.pane_gaps {
                bottom.saturating_sub(1)
            } else {
                bottom
            };
            set_marker_cell(buf, area, mid_x, y, FOCUS_MARKER_BOTTOM, style);
        }
    }
}

fn set_marker_cell(buf: &mut Buffer, area: Rect, x: u16, y: u16, symbol: &str, style: Style) {
    if x < area.x
        || x >= area.x.saturating_add(area.width)
        || y < area.y
        || y >= area.y.saturating_add(area.height)
    {
        return;
    }
    let cell = &mut buf[(x, y)];
    cell.set_symbol(symbol);
    cell.set_style(style);
}

/// The cell span occupied by the hovered split border, if the pointer is on one.
#[derive(Clone, Copy)]
struct HoveredBorderSpan {
    direction: ratatui::layout::Direction,
    pos: u16,
    area: Rect,
    gaps: bool,
}

impl HoveredBorderSpan {
    fn contains(&self, x: u16, y: u16) -> bool {
        // With gaps the border is drawn one cell before `pos`, matching the
        // widened hit-test used to start a drag.
        let on_line = |v: u16| v == self.pos || (self.gaps && Some(v) == self.pos.checked_sub(1));
        match self.direction {
            ratatui::layout::Direction::Horizontal => {
                on_line(x) && y >= self.area.y && y < self.area.y.saturating_add(self.area.height)
            }
            ratatui::layout::Direction::Vertical => {
                on_line(y) && x >= self.area.x && x < self.area.x.saturating_add(self.area.width)
            }
        }
    }
}

fn hovered_border_span(app: &AppState) -> Option<HoveredBorderSpan> {
    let border = app.hovered_split_border()?;
    Some(HoveredBorderSpan {
        direction: border.direction,
        pos: border.pos,
        area: border.area,
        gaps: app.pane_gaps,
    })
}

fn add_split_border_cells(
    pane_gaps: bool,
    split_borders: &[crate::layout::SplitBorder],
    cells: &mut std::collections::HashMap<(u16, u16), LineCell>,
) {
    if pane_gaps {
        return;
    }

    for split in split_borders {
        match split.direction {
            ratatui::layout::Direction::Horizontal => {
                let x = split.pos;
                let end = split.area.y.saturating_add(split.area.height);
                for y in split.area.y..=end {
                    if !cells.contains_key(&(x, y)) {
                        continue;
                    }
                    let left = x
                        .checked_sub(1)
                        .and_then(|left_x| cells.get(&(left_x, y)))
                        .is_some_and(|cell| cell.left || cell.right);
                    let right = cells
                        .get(&(x.saturating_add(1), y))
                        .is_some_and(|cell| cell.left || cell.right);
                    let cell = cells.entry((x, y)).or_default();
                    cell.up |= y > split.area.y;
                    cell.down |= y + 1 < end;
                    cell.left |= left;
                    cell.right |= right;
                }
            }
            ratatui::layout::Direction::Vertical => {
                let y = split.pos;
                let end = split.area.x.saturating_add(split.area.width);
                for x in split.area.x..=end {
                    if !cells.contains_key(&(x, y)) {
                        continue;
                    }
                    let up = y
                        .checked_sub(1)
                        .and_then(|up_y| cells.get(&(x, up_y)))
                        .is_some_and(|cell| cell.up || cell.down);
                    let down = cells
                        .get(&(x, y.saturating_add(1)))
                        .is_some_and(|cell| cell.up || cell.down);
                    let cell = cells.entry((x, y)).or_default();
                    cell.left |= x > split.area.x;
                    cell.right |= x + 1 < end;
                    cell.up |= up;
                    cell.down |= down;
                }
            }
        }
    }
}

fn add_pane_border_cells(
    cells: &mut std::collections::HashMap<(u16, u16), LineCell>,
    info: &PaneInfo,
) {
    let rect = info.rect;
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let right = rect.x.saturating_add(rect.width).saturating_sub(1);
    let bottom = rect.y.saturating_add(rect.height).saturating_sub(1);

    if info.borders.contains(Borders::TOP) {
        for x in rect.x..=right {
            let cell = cells.entry((x, rect.y)).or_default();
            cell.left |= x > rect.x;
            cell.right |= x < right;
        }
    }
    if info.borders.contains(Borders::BOTTOM) {
        for x in rect.x..=right {
            let cell = cells.entry((x, bottom)).or_default();
            cell.left |= x > rect.x;
            cell.right |= x < right;
        }
    }
    if info.borders.contains(Borders::LEFT) {
        for y in rect.y..=bottom {
            let cell = cells.entry((rect.x, y)).or_default();
            cell.up |= y > rect.y;
            cell.down |= y < bottom;
        }
    }
    if info.borders.contains(Borders::RIGHT) {
        for y in rect.y..=bottom {
            let cell = cells.entry((right, y)).or_default();
            cell.up |= y > rect.y;
            cell.down |= y < bottom;
        }
    }
}

fn line_touches_pane(x: u16, y: u16, info: &PaneInfo, pane_gaps: bool) -> bool {
    let rect = info.rect;
    if rect.width == 0 || rect.height == 0 {
        return false;
    }
    let right = rect.x.saturating_add(rect.width).saturating_sub(1);
    let bottom = rect.y.saturating_add(rect.height).saturating_sub(1);
    let in_rows = y >= rect.y && y <= bottom;
    let in_cols = x >= rect.x && x <= right;
    let own_border =
        (in_rows && (x == rect.x || x == right)) || (in_cols && (y == rect.y || y == bottom));

    if pane_gaps {
        return own_border;
    }

    let shared_right = rect.x.saturating_add(rect.width);
    let shared_bottom = rect.y.saturating_add(rect.height);
    own_border
        || (in_rows && x == shared_right)
        || (in_cols && y == shared_bottom)
        || (x == shared_right && y == shared_bottom)
}

fn pane_border_title_text(
    app: &AppState,
    ws: &crate::workspace::Workspace,
    info: &PaneInfo,
) -> Option<String> {
    if !info.borders.contains(Borders::TOP) || info.rect.width <= 4 {
        return None;
    }
    ws.pane_state(info.id)
        .and_then(|pane| app.terminals.get(&pane.attached_terminal_id))
        .and_then(|terminal| terminal.border_label(app.show_agent_labels_on_pane_borders))
        .and_then(|label| pane_border_title(&label, info.rect.width, info.is_focused))
}

fn render_pane_border_titles(
    app: &AppState,
    ws: &crate::workspace::Workspace,
    pane_infos: &[PaneInfo],
    frame: &mut Frame,
) {
    let border_color = app.palette.pane_border_color();
    let focused_border_color = app.palette.pane_border_focused_color();
    let buf = frame.buffer_mut();
    let area = buf.area;
    for info in pane_infos {
        let Some(title) = pane_border_title_text(app, ws, info) else {
            continue;
        };
        let y = info.rect.y;
        if y < area.y || y >= area.y.saturating_add(area.height) {
            continue;
        }
        let start_x = info.rect.x.saturating_add(1);
        let end_x = info
            .rect
            .x
            .saturating_add(info.rect.width)
            .saturating_sub(1)
            .min(area.x.saturating_add(area.width));
        if start_x >= end_x {
            continue;
        }
        let color = if info.is_focused {
            focused_border_color
        } else {
            border_color
        };
        let mut style = Style::default().fg(color);
        if info.is_focused {
            style = style.add_modifier(Modifier::BOLD);
        }
        buf.set_stringn(
            start_x,
            y,
            title,
            end_x.saturating_sub(start_x) as usize,
            style,
        );
    }
}

fn line_cell_symbol(line: LineCell) -> &'static str {
    match (line.up, line.down, line.left, line.right) {
        (true, true, true, true) => "┼",
        (true, true, true, false) => "┤",
        (true, true, false, true) => "├",
        (true, false, true, true) => "┴",
        (false, true, true, true) => "┬",
        (true, true, false, false) | (true, false, false, false) | (false, true, false, false) => {
            "│"
        }
        (false, false, true, true) | (false, false, true, false) | (false, false, false, true) => {
            "─"
        }
        (false, true, false, true) => "┌",
        (false, true, true, false) => "┐",
        (true, false, false, true) => "└",
        (true, false, true, false) => "┘",
        _ => "",
    }
}

fn render_copy_mode_cursor(app: &AppState, frame: &mut Frame, info: &PaneInfo) {
    if app.mode != Mode::Copy {
        return;
    }
    let Some(copy_mode) = app.copy_mode.as_ref() else {
        return;
    };
    if copy_mode.pane_id != info.id
        || copy_mode.cursor_row >= info.inner_rect.height
        || copy_mode.cursor_col >= info.inner_rect.width
    {
        return;
    }

    let x = info.inner_rect.x + copy_mode.cursor_col;
    let y = info.inner_rect.y + copy_mode.cursor_row;
    let cell = &mut frame.buffer_mut()[(x, y)];
    cell.set_style(
        Style::default()
            .fg(panel_contrast_fg(&app.palette))
            .bg(app.palette.accent)
            .add_modifier(Modifier::BOLD),
    );
}

fn validated_copy_mode_search_matches(
    app: &AppState,
    info: &PaneInfo,
    rt: &crate::terminal::TerminalRuntime,
) -> (u32, u32, Vec<(usize, crate::pane::TerminalTextMatch)>) {
    let Some(copy_mode) = app.copy_mode.as_ref() else {
        return (0, 0, Vec::new());
    };
    if copy_mode.pane_id != info.id {
        return (0, 0, Vec::new());
    }
    let Some(metrics) = rt.scroll_metrics() else {
        return (0, 0, Vec::new());
    };
    let top = metrics
        .max_offset_from_bottom
        .saturating_sub(metrics.offset_from_bottom)
        .min(u32::MAX as usize) as u32;
    let bottom = top.saturating_add(u32::from(info.inner_rect.height.saturating_sub(1)));
    let first_visible = copy_mode
        .search
        .matches
        .partition_point(|text_match| text_match.end.row < top);
    let visible = &copy_mode.search.matches[first_visible..];
    let visible_len = visible.partition_point(|text_match| text_match.start.row <= bottom);
    let candidates = visible[..visible_len].to_vec();
    let validity = rt.text_matches_are_current(&candidates);

    let matches = candidates
        .into_iter()
        .zip(validity)
        .enumerate()
        .filter_map(|(offset, (text_match, is_current))| {
            is_current.then_some((first_visible + offset, text_match))
        })
        .collect();
    (top, bottom, matches)
}

fn render_copy_mode_search_highlights(
    app: &AppState,
    frame: &mut Frame,
    info: &PaneInfo,
    top: u32,
    bottom: u32,
    matches: &[(usize, crate::pane::TerminalTextMatch)],
    current_only: bool,
) {
    let Some(copy_mode) = app.copy_mode.as_ref() else {
        return;
    };
    let current = copy_mode.search.current;
    let style = if current_only {
        Style::default()
            .fg(panel_contrast_fg(&app.palette))
            .bg(app.palette.accent)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
            .fg(app.palette.text)
            .bg(app.palette.surface1)
    };

    for &(index, text_match) in matches {
        if (current == Some(index)) != current_only {
            continue;
        }
        let start_row = text_match.start.row.max(top);
        let end_row = text_match.end.row.min(bottom);
        for absolute_row in start_row..=end_row {
            let viewport_row = absolute_row.saturating_sub(top) as u16;
            let start_col = if absolute_row == text_match.start.row {
                text_match.start.col
            } else {
                0
            };
            let end_col = if absolute_row == text_match.end.row {
                text_match.end.col
            } else {
                info.inner_rect.width.saturating_sub(1)
            };
            for col in start_col..=end_col.min(info.inner_rect.width.saturating_sub(1)) {
                let x = info.inner_rect.x.saturating_add(col);
                let y = info.inner_rect.y.saturating_add(viewport_row);
                frame.buffer_mut()[(x, y)].set_style(style);
            }
        }
    }
}

fn render_selection_highlight(
    selection: &Option<crate::selection::Selection>,
    frame: &mut Frame,
    pane_id: crate::layout::PaneId,
    inner: Rect,
    scroll_metrics: Option<crate::pane::ScrollMetrics>,
    p: &Palette,
    host_theme: crate::terminal_theme::TerminalTheme,
) {
    if let Some(sel) = selection {
        if sel.is_visible() && sel.pane_id == pane_id {
            let buf = frame.buffer_mut();
            let style = automatic_selection_style(p, host_theme);
            for y in 0..inner.height {
                for x in 0..inner.width {
                    if sel.contains(y, x, scroll_metrics) {
                        let cell = &mut buf[(inner.x + x, inner.y + y)];
                        cell.set_style(style);
                    }
                }
            }
        }
    }
}

type Rgb = (u8, u8, u8);

fn automatic_selection_style(
    p: &Palette,
    host_theme: crate::terminal_theme::TerminalTheme,
) -> Style {
    let bg = automatic_selection_bg(p, host_theme);
    Style::reset().fg(selection_fg_for_bg(bg, p)).bg(bg)
}

fn automatic_selection_bg(p: &Palette, host_theme: crate::terminal_theme::TerminalTheme) -> Color {
    // An explicit theme token wins outright. The derivation below is a neutral
    // lightening of the host background, which reads as colourless -- and a
    // colourless tint takes on whatever sits behind a translucent terminal
    // rather than staying neutral. Themes that care must be able to say so.
    if let Some(explicit) = p.pane_selection_bg {
        return explicit;
    }
    let Some(background) = host_theme.background.map(terminal_theme_to_rgb) else {
        return selection_palette_background(p);
    };

    let target = if relative_luminance(background) < 0.5 {
        (255, 255, 255)
    } else {
        (0, 0, 0)
    };
    let selected = mix_rgb(background, target, 0.28);
    Color::Rgb(selected.0, selected.1, selected.2)
}

fn selection_palette_background(p: &Palette) -> Color {
    if p.panel_bg == Color::Reset {
        p.surface_dim
    } else {
        p.panel_bg
    }
}

fn terminal_theme_to_rgb(color: crate::terminal_theme::RgbColor) -> Rgb {
    (color.r, color.g, color.b)
}

fn selection_fg_for_bg(bg: Color, p: &Palette) -> Color {
    color_to_rgb(bg)
        .map(|bg| {
            if relative_luminance(bg) < 0.5 {
                Color::White
            } else {
                Color::Black
            }
        })
        .unwrap_or_else(|| panel_contrast_fg(p))
}

fn mix_rgb(base: Rgb, target: Rgb, amount: f32) -> Rgb {
    fn channel(base: u8, target: u8, amount: f32) -> u8 {
        (f32::from(base) + (f32::from(target) - f32::from(base)) * amount).round() as u8
    }
    (
        channel(base.0, target.0, amount),
        channel(base.1, target.1, amount),
        channel(base.2, target.2, amount),
    )
}

fn relative_luminance(color: Rgb) -> f32 {
    fn channel(value: u8) -> f32 {
        let value = f32::from(value) / 255.0;
        if value <= 0.03928 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(color.0) + 0.7152 * channel(color.1) + 0.0722 * channel(color.2)
}

fn color_to_rgb(color: Color) -> Option<Rgb> {
    match color {
        Color::Reset => None,
        Color::Black => Some((0, 0, 0)),
        Color::Red => Some((128, 0, 0)),
        Color::Green => Some((0, 128, 0)),
        Color::Yellow => Some((128, 128, 0)),
        Color::Blue => Some((0, 0, 128)),
        Color::Magenta => Some((128, 0, 128)),
        Color::Cyan => Some((0, 128, 128)),
        Color::Gray => Some((192, 192, 192)),
        Color::DarkGray => Some((128, 128, 128)),
        Color::LightRed => Some((255, 0, 0)),
        Color::LightGreen => Some((0, 255, 0)),
        Color::LightYellow => Some((255, 255, 0)),
        Color::LightBlue => Some((0, 0, 255)),
        Color::LightMagenta => Some((255, 0, 255)),
        Color::LightCyan => Some((0, 255, 255)),
        Color::White => Some((255, 255, 255)),
        Color::Rgb(r, g, b) => Some((r, g, b)),
        Color::Indexed(_) => None,
    }
}

pub(super) fn render_empty(app: &AppState, frame: &mut Frame, area: Rect) {
    let p = &app.palette;
    let lines = vec![
        Line::from(""),
        Line::from(""),
        Line::from(Span::styled(
            "  No workspaces yet",
            Style::default().fg(p.overlay0),
        )),
        Line::from(""),
        Line::from(Span::styled(
            "  A workspace is one project context.",
            Style::default().fg(p.overlay1),
        )),
        Line::from(Span::styled(
            "  Its root pane (top-left) sets the default repo or folder name.",
            Style::default().fg(p.overlay1),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled("  Press ", Style::default().fg(p.overlay0)),
            Span::styled(
                app.keybinds
                    .new_workspace
                    .label()
                    .unwrap_or_else(|| "unset".to_string()),
                Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(" to create one", Style::default().fg(p.overlay0)),
        ]),
    ];
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(p.surface_dim)),
        ),
        area,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::PaneId;
    use crate::selection::Selection;
    use crate::terminal::TerminalRuntime;
    use crate::terminal::TerminalState;
    use crate::workspace::Workspace;

    #[test]
    fn pane_ring_walks_the_border_clockwise() {
        let rect = Rect::new(4, 2, 6, 4);
        let ring = pane_ring_len(rect);
        // Each edge contributes its length minus the corner the next edge owns.
        assert_eq!(ring, (6 - 1) * 2 + (4 - 1) * 2);

        // Corners keep both strokes; edges keep only the one along them.
        assert_eq!(pane_ring_mark(rect, 0), Some((4, 2, "┌")));
        assert_eq!(pane_ring_mark(rect, 1), Some((5, 2, "─")));
        assert_eq!(pane_ring_mark(rect, 5), Some((9, 2, "┐")));
        assert_eq!(pane_ring_mark(rect, 6), Some((9, 3, "│")));
        assert_eq!(pane_ring_mark(rect, 8), Some((9, 5, "┘")));
        assert_eq!(pane_ring_mark(rect, 9), Some((8, 5, "─")));
        assert_eq!(pane_ring_mark(rect, 13), Some((4, 5, "└")));
        assert_eq!(pane_ring_mark(rect, 14), Some((4, 4, "│")));

        // A full lap returns to the corner it left.
        assert_eq!(pane_ring_mark(rect, ring), pane_ring_mark(rect, 0));
    }

    #[test]
    fn pane_ring_visits_every_border_cell_exactly_once() {
        let rect = Rect::new(0, 0, 5, 3);
        let ring = pane_ring_len(rect);
        let mut seen = std::collections::HashSet::new();
        for p in 0..ring {
            let (x, y, _) = pane_ring_mark(rect, p).expect("position on the ring");
            assert!(seen.insert((x, y)), "cell ({x}, {y}) visited twice");
            let on_border = x == rect.x
                || x == rect.x + rect.width - 1
                || y == rect.y
                || y == rect.y + rect.height - 1;
            assert!(on_border, "cell ({x}, {y}) is not on the border");
        }
        assert_eq!(seen.len(), usize::from(ring));
    }

    #[test]
    fn pane_ring_needs_a_border_to_travel() {
        // A pane too small to have a perimeter has nothing to animate.
        assert_eq!(pane_ring_len(Rect::new(0, 0, 1, 4)), 0);
        assert_eq!(pane_ring_len(Rect::new(0, 0, 4, 1)), 0);
        assert_eq!(pane_ring_mark(Rect::new(0, 0, 1, 4), 0), None);
    }

    #[test]
    fn every_corner_glyph_is_shown_on_its_own_during_a_lap() {
        // The point of the animation is watching a corner flatten into a line
        // and reform at the next corner. At uniform speed on a wide pane the
        // mark skips whole corners, so each one gets frames of its own.
        let rect = Rect::new(0, 0, 40, 12);
        let mut corners = Vec::new();
        for f in 0..crate::app::PANE_ORBIT_FRAMES {
            let (from, to) = pane_orbit_frame_range(rect, f).expect("frame in the lap");
            if from != to {
                continue;
            }
            let (_, _, symbol) = pane_ring_mark(rect, from).expect("position on the ring");
            if matches!(symbol, "┌" | "┐" | "┘" | "└") {
                corners.push(symbol);
            }
        }
        corners.dedup();
        assert_eq!(corners, vec!["┌", "┐", "┘", "└"], "lap: {corners:?}");
    }

    #[test]
    fn edge_frames_show_only_the_surviving_stroke() {
        let rect = Rect::new(0, 0, 40, 12);
        for f in 0..crate::app::PANE_ORBIT_FRAMES {
            let (from, to) = pane_orbit_frame_range(rect, f).expect("frame in the lap");
            if from == to {
                continue;
            }
            for position in from..=to {
                let (_, _, symbol) = pane_ring_mark(rect, position).expect("on the ring");
                assert!(
                    matches!(symbol, "─" | "│"),
                    "frame {f} draws {symbol:?} mid-edge"
                );
            }
        }
    }

    #[test]
    fn the_lap_covers_the_whole_perimeter_and_then_stops() {
        let rect = Rect::new(0, 0, 12, 6);
        let ring = pane_ring_len(rect);
        let mut visited = std::collections::HashSet::new();
        for f in 0..crate::app::PANE_ORBIT_FRAMES {
            let (from, to) = pane_orbit_frame_range(rect, f).expect("frame in the lap");
            for position in from..=to {
                visited.insert(position % ring);
            }
        }
        assert_eq!(
            visited.len(),
            usize::from(ring),
            "lap left part of the border untouched"
        );
        // Past the last frame there is nothing to draw, so the border settles.
        assert_eq!(
            pane_orbit_frame_range(rect, crate::app::PANE_ORBIT_FRAMES),
            None
        );
    }

    fn render_view_pane_borders(app: &AppState, ws: &Workspace, frame: &mut Frame) {
        render_pane_borders(
            app,
            ws,
            &app.view.pane_infos,
            &app.view.split_borders,
            frame,
        );
    }

    #[test]
    fn pane_border_title_trims_and_truncates() {
        assert_eq!(
            pane_border_title(" claude ", 20, false).as_deref(),
            Some(" claude ")
        );
        assert_eq!(
            pane_border_title(" claude ", 20, true).as_deref(),
            Some(" claude ")
        );
        assert_eq!(pane_border_title("", 20, false), None);
        assert_eq!(
            pane_border_title("abcdef", 8, false).as_deref(),
            Some(" abc… ")
        );
        assert_eq!(
            pane_border_title("abcdef", 8, true).as_deref(),
            Some(" abc… ")
        );
        assert_eq!(pane_border_title("abcdef", 4, false), None);
    }

    #[test]
    fn pane_border_title_truncates_cjk_by_display_width() {
        let title = pane_border_title("1 模块组织（已定）", 12, false).unwrap();

        assert_eq!(title, " 1 模块… ");
        assert!(display_width(title.as_str()) <= 10);
    }

    #[test]
    fn pane_border_renderer_places_adjacent_cjk_by_display_width() {
        let mut app = AppState::test_new();
        app.palette.pane_border = Some(ratatui::style::Color::Rgb(1, 2, 3));
        app.palette.pane_border_focused = Some(ratatui::style::Color::Rgb(4, 5, 6));
        app.mode = Mode::Terminal;
        app.view.terminal_area = Rect::new(0, 0, 12, 3);
        let ws = Workspace::test_new("test");
        let pane_id = ws.tabs[0].root_pane;
        app.view.pane_infos = vec![PaneInfo {
            id: pane_id,
            rect: Rect::new(0, 0, 12, 3),
            inner_rect: Rect::default(),
            scrollbar_rect: None,
            borders: Borders::ALL,
            is_focused: false,
        }];

        let terminal_id = ws.tabs[0].panes[&pane_id].attached_terminal_id.clone();
        let mut terminal_state = TerminalState::new(terminal_id.clone(), "/tmp".into());
        terminal_state.set_manual_label("1 模块组织（已定）".into());
        app.terminals.insert(terminal_id, terminal_state);

        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(12, 3)).unwrap();
        terminal
            .draw(|frame| render_view_pane_borders(&app, &ws, frame))
            .unwrap();

        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(4, 0)].symbol(), "模");
        assert_eq!(buffer[(5, 0)].symbol(), " ");
        assert_eq!(buffer[(6, 0)].symbol(), "块");
        assert_eq!(
            buffer[(4, 0)].style().fg,
            Some(app.palette.pane_border_color())
        );
    }

    #[test]
    fn default_horizontal_split_uses_one_shared_divider_column() {
        let mut workspace = Workspace::test_new("test");
        let root = workspace.tabs[0].root_pane;
        let right = workspace.test_split(ratatui::layout::Direction::Horizontal);
        workspace.tabs[0].layout.focus_pane(root);

        let infos = apply_pane_chrome(
            workspace.tabs[0].layout.panes(Rect::new(0, 0, 100, 20)),
            true,
            false,
            true,
        );
        let left = infos.iter().find(|info| info.id == root).unwrap();
        let right = infos.iter().find(|info| info.id == right).unwrap();

        assert_eq!(left.rect.x + left.rect.width, right.rect.x);
        assert!(!left.borders.contains(Borders::RIGHT));
        assert!(right.borders.contains(Borders::LEFT));
    }

    #[test]
    fn default_vertical_split_uses_one_shared_divider_row() {
        let mut workspace = Workspace::test_new("test");
        let root = workspace.tabs[0].root_pane;
        let bottom = workspace.test_split(ratatui::layout::Direction::Vertical);
        workspace.tabs[0].layout.focus_pane(root);

        let infos = apply_pane_chrome(
            workspace.tabs[0].layout.panes(Rect::new(0, 0, 100, 20)),
            true,
            false,
            true,
        );
        let top = infos.iter().find(|info| info.id == root).unwrap();
        let bottom = infos.iter().find(|info| info.id == bottom).unwrap();

        assert_eq!(top.rect.y + top.rect.height, bottom.rect.y);
        assert!(!top.borders.contains(Borders::BOTTOM));
        assert!(bottom.borders.contains(Borders::TOP));
    }

    #[test]
    fn disabled_outer_borders_keep_only_shared_pane_dividers() {
        let mut workspace = Workspace::test_new("test");
        let root = workspace.tabs[0].root_pane;
        let right = workspace.test_split(ratatui::layout::Direction::Horizontal);
        workspace.tabs[0].layout.focus_pane(root);

        let infos = apply_pane_chrome(
            workspace.tabs[0].layout.panes(Rect::new(0, 0, 100, 20)),
            true,
            false,
            false,
        );
        let left = infos.iter().find(|info| info.id == root).unwrap();
        let right = infos.iter().find(|info| info.id == right).unwrap();

        assert_eq!(left.borders, Borders::NONE);
        assert_eq!(right.borders, Borders::LEFT);
    }

    #[test]
    fn pane_gaps_keep_independent_bordered_panes() {
        let mut workspace = Workspace::test_new("test");
        let root = workspace.tabs[0].root_pane;
        let right = workspace.test_split(ratatui::layout::Direction::Horizontal);
        workspace.tabs[0].layout.focus_pane(root);

        let infos = apply_pane_chrome(
            workspace.tabs[0].layout.panes(Rect::new(0, 0, 100, 20)),
            true,
            true,
            true,
        );
        let left = infos.iter().find(|info| info.id == root).unwrap();
        let right = infos.iter().find(|info| info.id == right).unwrap();

        assert_eq!(left.rect.x + left.rect.width, right.rect.x);
        assert_eq!(left.borders, Borders::ALL);
        assert_eq!(right.borders, Borders::ALL);
    }

    #[test]
    fn borderless_pane_gaps_add_one_empty_cell_between_panes() {
        let mut workspace = Workspace::test_new("test");
        let root = workspace.tabs[0].root_pane;
        let right = workspace.test_split(ratatui::layout::Direction::Horizontal);
        workspace.tabs[0].layout.focus_pane(root);

        let infos = apply_pane_chrome(
            workspace.tabs[0].layout.panes(Rect::new(0, 0, 100, 20)),
            false,
            true,
            true,
        );
        let left = infos.iter().find(|info| info.id == root).unwrap();
        let right = infos.iter().find(|info| info.id == right).unwrap();

        assert_eq!(left.rect, Rect::new(0, 0, 49, 20));
        assert_eq!(right.rect, Rect::new(50, 0, 50, 20));
        assert!(left.borders.is_empty());
        assert!(right.borders.is_empty());
    }

    #[test]
    fn disabled_pane_borders_make_inner_rect_equal_visual_rect() {
        let mut workspace = Workspace::test_new("test");
        workspace.test_split(ratatui::layout::Direction::Horizontal);

        let infos = apply_pane_chrome(
            workspace.tabs[0].layout.panes(Rect::new(0, 0, 100, 20)),
            false,
            false,
            true,
        );

        for info in infos {
            assert!(info.borders.is_empty());
            assert_eq!(pane_inner_rect(info.rect, info.borders), info.rect);
        }
    }

    #[test]
    fn global_pane_border_renderer_composes_junctions_and_focus_style() {
        let mut app = AppState::test_new();
        app.palette.pane_border = Some(ratatui::style::Color::Rgb(1, 2, 3));
        app.palette.pane_border_focused = Some(ratatui::style::Color::Rgb(4, 5, 6));
        app.mode = Mode::Terminal;
        app.view.terminal_area = Rect::new(0, 0, 4, 4);
        app.view.pane_infos = vec![
            PaneInfo {
                id: PaneId::from_raw(1),
                rect: Rect::new(0, 0, 2, 2),
                inner_rect: Rect::default(),
                scrollbar_rect: None,
                borders: Borders::TOP | Borders::LEFT,
                is_focused: true,
            },
            PaneInfo {
                id: PaneId::from_raw(2),
                rect: Rect::new(2, 0, 2, 2),
                inner_rect: Rect::default(),
                scrollbar_rect: None,
                borders: Borders::TOP | Borders::LEFT | Borders::RIGHT,
                is_focused: false,
            },
            PaneInfo {
                id: PaneId::from_raw(3),
                rect: Rect::new(0, 2, 2, 2),
                inner_rect: Rect::default(),
                scrollbar_rect: None,
                borders: Borders::TOP | Borders::LEFT | Borders::BOTTOM,
                is_focused: false,
            },
            PaneInfo {
                id: PaneId::from_raw(4),
                rect: Rect::new(2, 2, 2, 2),
                inner_rect: Rect::default(),
                scrollbar_rect: None,
                borders: Borders::ALL,
                is_focused: false,
            },
        ];
        app.view.split_borders = vec![
            crate::layout::SplitBorder {
                pos: 2,
                direction: ratatui::layout::Direction::Horizontal,
                ratio: 0.5,
                area: Rect::new(0, 0, 4, 4),
                path: vec![],
            },
            crate::layout::SplitBorder {
                pos: 2,
                direction: ratatui::layout::Direction::Vertical,
                ratio: 0.5,
                area: Rect::new(0, 0, 4, 4),
                path: vec![false],
            },
        ];
        let ws = Workspace::test_new("test");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(4, 4)).unwrap();

        terminal
            .draw(|frame| render_view_pane_borders(&app, &ws, frame))
            .unwrap();

        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(2, 2)].symbol(), "┼");
        assert_eq!(
            buffer[(2, 2)].style().fg,
            Some(app.palette.pane_border_focused_color())
        );
        assert_eq!(buffer[(2, 1)].symbol(), "│");
        assert_eq!(
            buffer[(2, 1)].style().fg,
            Some(app.palette.pane_border_focused_color())
        );
        assert_eq!(buffer[(3, 1)].symbol(), "│");
        assert_eq!(
            buffer[(3, 1)].style().fg,
            Some(app.palette.pane_border_color())
        );
    }

    #[test]
    fn gapped_pane_focus_does_not_color_neighbor_border() {
        let mut app = AppState::test_new();
        app.mode = Mode::Terminal;
        app.pane_gaps = true;
        app.view.terminal_area = Rect::new(0, 0, 4, 3);
        app.view.pane_infos = vec![
            PaneInfo {
                id: PaneId::from_raw(1),
                rect: Rect::new(0, 0, 2, 3),
                inner_rect: Rect::default(),
                scrollbar_rect: None,
                borders: Borders::ALL,
                is_focused: true,
            },
            PaneInfo {
                id: PaneId::from_raw(2),
                rect: Rect::new(2, 0, 2, 3),
                inner_rect: Rect::default(),
                scrollbar_rect: None,
                borders: Borders::ALL,
                is_focused: false,
            },
        ];
        let ws = Workspace::test_new("test");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(4, 3)).unwrap();

        terminal
            .draw(|frame| render_view_pane_borders(&app, &ws, frame))
            .unwrap();

        let buffer = terminal.backend().buffer();
        assert_eq!(
            buffer[(1, 1)].style().fg,
            Some(app.palette.pane_border_focused_color())
        );
        assert_eq!(
            buffer[(2, 1)].style().fg,
            Some(app.palette.pane_border_color())
        );
    }

    fn two_pane_split(width: u16, height: u16, split_at: u16, pane_gaps: bool) -> Vec<PaneInfo> {
        let left_borders = if pane_gaps {
            Borders::ALL
        } else {
            Borders::TOP | Borders::LEFT | Borders::BOTTOM
        };
        vec![
            PaneInfo {
                id: PaneId::from_raw(1),
                rect: Rect::new(0, 0, split_at, height),
                inner_rect: Rect::default(),
                scrollbar_rect: None,
                borders: left_borders,
                is_focused: true,
            },
            PaneInfo {
                id: PaneId::from_raw(2),
                rect: Rect::new(split_at, 0, width - split_at, height),
                inner_rect: Rect::default(),
                scrollbar_rect: None,
                borders: Borders::ALL,
                is_focused: false,
            },
        ]
    }

    #[test]
    fn focus_markers_are_disabled_by_default() {
        let mut app = AppState::test_new();
        app.mode = Mode::Terminal;
        app.view.terminal_area = Rect::new(0, 0, 7, 5);
        app.view.pane_infos = two_pane_split(7, 5, 3, false);
        let ws = Workspace::test_new("test");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(7, 5)).unwrap();

        terminal
            .draw(|frame| render_view_pane_borders(&app, &ws, frame))
            .unwrap();

        assert_eq!(terminal.backend().buffer()[(3, 2)].symbol(), "│");
    }

    #[test]
    fn focus_marker_points_into_focused_pane_on_shared_divider() {
        let mut app = AppState::test_new();
        app.mode = Mode::Terminal;
        app.pane_focus_markers = true;
        app.view.terminal_area = Rect::new(0, 0, 7, 5);
        app.view.pane_infos = two_pane_split(7, 5, 3, false);
        let ws = Workspace::test_new("test");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(7, 5)).unwrap();

        terminal
            .draw(|frame| render_view_pane_borders(&app, &ws, frame))
            .unwrap();

        let cell = &terminal.backend().buffer()[(3, 2)];
        assert_eq!(cell.symbol(), FOCUS_MARKER_RIGHT);
        assert_eq!(cell.style().fg, Some(app.palette.accent));
        assert!(cell.style().add_modifier.contains(Modifier::BOLD));
        assert_eq!(terminal.backend().buffer()[(0, 2)].symbol(), "│");
    }

    #[test]
    fn focus_marker_uses_focused_edge_when_panes_have_gaps() {
        let mut app = AppState::test_new();
        app.mode = Mode::Terminal;
        app.pane_focus_markers = true;
        app.pane_gaps = true;
        app.view.terminal_area = Rect::new(0, 0, 7, 5);
        app.view.pane_infos = two_pane_split(7, 5, 3, true);
        let ws = Workspace::test_new("test");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(7, 5)).unwrap();

        terminal
            .draw(|frame| render_view_pane_borders(&app, &ws, frame))
            .unwrap();

        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(2, 2)].symbol(), FOCUS_MARKER_RIGHT);
        assert_ne!(buffer[(3, 2)].symbol(), FOCUS_MARKER_LEFT);
    }

    #[test]
    fn focus_markers_show_two_internal_edges_without_marking_outer_edges() {
        let mut app = AppState::test_new();
        app.mode = Mode::Terminal;
        app.pane_focus_markers = true;
        app.view.terminal_area = Rect::new(0, 0, 6, 6);
        app.view.pane_infos = vec![
            PaneInfo {
                id: PaneId::from_raw(1),
                rect: Rect::new(0, 0, 3, 3),
                inner_rect: Rect::default(),
                scrollbar_rect: None,
                borders: Borders::TOP | Borders::LEFT,
                is_focused: true,
            },
            PaneInfo {
                id: PaneId::from_raw(2),
                rect: Rect::new(3, 0, 3, 3),
                inner_rect: Rect::default(),
                scrollbar_rect: None,
                borders: Borders::TOP | Borders::LEFT | Borders::RIGHT,
                is_focused: false,
            },
            PaneInfo {
                id: PaneId::from_raw(3),
                rect: Rect::new(0, 3, 3, 3),
                inner_rect: Rect::default(),
                scrollbar_rect: None,
                borders: Borders::TOP | Borders::LEFT | Borders::BOTTOM,
                is_focused: false,
            },
            PaneInfo {
                id: PaneId::from_raw(4),
                rect: Rect::new(3, 3, 3, 3),
                inner_rect: Rect::default(),
                scrollbar_rect: None,
                borders: Borders::ALL,
                is_focused: false,
            },
        ];
        let ws = Workspace::test_new("test");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(6, 6)).unwrap();

        terminal
            .draw(|frame| render_view_pane_borders(&app, &ws, frame))
            .unwrap();

        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(3, 1)].symbol(), FOCUS_MARKER_RIGHT);
        assert_eq!(buffer[(1, 3)].symbol(), FOCUS_MARKER_BOTTOM);
        assert_ne!(buffer[(1, 0)].symbol(), FOCUS_MARKER_TOP);
        assert_ne!(buffer[(0, 1)].symbol(), FOCUS_MARKER_LEFT);

        app.view.pane_infos[0].is_focused = false;
        app.view.pane_infos[3].is_focused = true;
        terminal
            .draw(|frame| render_view_pane_borders(&app, &ws, frame))
            .unwrap();
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(3, 4)].symbol(), FOCUS_MARKER_LEFT);
        assert_eq!(buffer[(4, 3)].symbol(), FOCUS_MARKER_TOP);
    }

    #[test]
    fn focus_markers_skip_single_and_tiny_panes() {
        let mut app = AppState::test_new();
        app.mode = Mode::Terminal;
        app.pane_focus_markers = true;
        app.view.terminal_area = Rect::new(0, 0, 4, 2);
        app.view.pane_infos = vec![PaneInfo {
            id: PaneId::from_raw(1),
            rect: Rect::new(0, 0, 4, 2),
            inner_rect: Rect::default(),
            scrollbar_rect: None,
            borders: Borders::ALL,
            is_focused: true,
        }];
        let ws = Workspace::test_new("test");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(4, 2)).unwrap();

        terminal
            .draw(|frame| render_view_pane_borders(&app, &ws, frame))
            .unwrap();
        for cell in terminal.backend().buffer().content() {
            assert!(![
                FOCUS_MARKER_LEFT,
                FOCUS_MARKER_RIGHT,
                FOCUS_MARKER_TOP,
                FOCUS_MARKER_BOTTOM,
            ]
            .contains(&cell.symbol()));
        }

        app.view.pane_infos = two_pane_split(4, 2, 2, true);
        terminal
            .draw(|frame| render_view_pane_borders(&app, &ws, frame))
            .unwrap();
        for cell in terminal.backend().buffer().content() {
            assert!(![
                FOCUS_MARKER_LEFT,
                FOCUS_MARKER_RIGHT,
                FOCUS_MARKER_TOP,
                FOCUS_MARKER_BOTTOM,
            ]
            .contains(&cell.symbol()));
        }
    }

    #[test]
    fn top_focus_marker_yields_to_border_title() {
        let mut app = AppState::test_new();
        app.mode = Mode::Terminal;
        app.pane_focus_markers = true;
        app.view.terminal_area = Rect::new(0, 0, 8, 6);
        let ws = Workspace::test_new("test");
        let focused_id = ws.tabs[0].root_pane;
        app.view.pane_infos = vec![
            PaneInfo {
                id: PaneId::from_raw(999),
                rect: Rect::new(0, 0, 8, 3),
                inner_rect: Rect::default(),
                scrollbar_rect: None,
                borders: Borders::TOP | Borders::LEFT | Borders::RIGHT,
                is_focused: false,
            },
            PaneInfo {
                id: focused_id,
                rect: Rect::new(0, 3, 8, 3),
                inner_rect: Rect::default(),
                scrollbar_rect: None,
                borders: Borders::ALL,
                is_focused: true,
            },
        ];
        let terminal_id = ws.tabs[0].panes[&focused_id].attached_terminal_id.clone();
        let mut terminal_state = TerminalState::new(terminal_id.clone(), "/tmp".into());
        terminal_state.set_manual_label("agent".into());
        app.terminals.insert(terminal_id, terminal_state);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(8, 6)).unwrap();

        terminal
            .draw(|frame| render_view_pane_borders(&app, &ws, frame))
            .unwrap();

        let buffer = terminal.backend().buffer();
        assert!((0..8).any(|x| buffer[(x, 3)].symbol() == "a"));
        assert!((0..8).all(|x| buffer[(x, 3)].symbol() != FOCUS_MARKER_TOP));
    }

    #[tokio::test]
    async fn pane_scrollbar_gutter_is_reserved_before_scrollback_exists() {
        let mut app = AppState::test_new();
        let mut workspace = Workspace::test_new("test");
        let root_pane = workspace.tabs[0].root_pane;
        workspace.tabs[0].runtimes.insert(
            root_pane,
            TerminalRuntime::test_with_scrollback_bytes(40, 8, 1024, b"ready\n"),
        );
        app.workspaces = vec![workspace];
        app.active = Some(0);

        let area = Rect::new(10, 3, 40, 8);
        let terminal_runtimes = TerminalRuntimeRegistry::new();
        let infos = compute_pane_infos(
            &app,
            &terminal_runtimes,
            area,
            false,
            crate::kitty_graphics::HostCellSize::default(),
        );
        let info = &infos[0];

        assert_eq!(info.rect, area);
        assert_eq!(info.scrollbar_rect, None);
        assert_eq!(info.inner_rect, Rect::new(10, 3, 39, 8));
    }

    #[tokio::test]
    async fn alternate_screen_reclaims_scrollbar_gutter_and_restores_it_on_exit() {
        let mut app = AppState::test_new();
        let mut workspace = Workspace::test_new("test");
        let root_pane = workspace.tabs[0].root_pane;
        workspace.tabs[0].runtimes.insert(
            root_pane,
            TerminalRuntime::test_with_scrollback_bytes(
                40,
                8,
                1024,
                b"one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\n",
            ),
        );
        app.workspaces = vec![workspace];
        app.active = Some(0);

        let area = Rect::new(10, 3, 40, 8);
        let terminal_runtimes = TerminalRuntimeRegistry::new();
        let assert_geometry = |expected_width, has_scrollbar| {
            let infos = compute_pane_infos(
                &app,
                &terminal_runtimes,
                area,
                true,
                crate::kitty_graphics::HostCellSize::default(),
            );
            assert_eq!(
                infos[0].inner_rect,
                Rect::new(area.x, area.y, expected_width, area.height)
            );
            assert_eq!(infos[0].scrollbar_rect.is_some(), has_scrollbar);
            assert_eq!(
                app.workspaces[0].tabs[0].runtimes[&root_pane].current_size(),
                (area.height, expected_width)
            );
        };

        assert_geometry(39, true);
        app.workspaces[0].tabs[0].runtimes[&root_pane].test_process_pty_bytes(b"\x1b[?1049h");
        assert_geometry(40, false);
        app.workspaces[0].tabs[0].runtimes[&root_pane].test_process_pty_bytes(b"\x1b[?1049l");
        assert_geometry(39, true);
    }

    #[tokio::test]
    async fn zoomed_pane_scrollbar_gutter_is_reserved_before_scrollback_exists() {
        let mut app = AppState::test_new();
        let mut workspace = Workspace::test_new("test");
        workspace.zoomed = true;
        let root_pane = workspace.tabs[0].root_pane;
        workspace.tabs[0].runtimes.insert(
            root_pane,
            TerminalRuntime::test_with_scrollback_bytes(40, 8, 1024, b"ready\n"),
        );
        app.workspaces = vec![workspace];
        app.active = Some(0);

        let area = Rect::new(10, 3, 40, 8);
        let terminal_runtimes = TerminalRuntimeRegistry::new();
        let infos = compute_pane_infos(
            &app,
            &terminal_runtimes,
            area,
            false,
            crate::kitty_graphics::HostCellSize::default(),
        );
        let info = &infos[0];

        assert_eq!(info.rect, area);
        assert_eq!(info.scrollbar_rect, None);
        assert_eq!(info.inner_rect, Rect::new(10, 3, 39, 8));
    }

    #[tokio::test]
    async fn zoomed_multi_pane_keeps_border_space() {
        let mut app = AppState::test_new();
        let mut workspace = Workspace::test_new("test");
        let focused_pane = workspace.test_split(ratatui::layout::Direction::Horizontal);
        workspace.zoomed = true;
        workspace.tabs[0].runtimes.insert(
            focused_pane,
            TerminalRuntime::test_with_scrollback_bytes(40, 8, 1024, b"ready\n"),
        );
        app.workspaces = vec![workspace];
        app.active = Some(0);

        let area = Rect::new(10, 3, 40, 8);
        let terminal_runtimes = TerminalRuntimeRegistry::new();
        let infos = compute_pane_infos(
            &app,
            &terminal_runtimes,
            area,
            false,
            crate::kitty_graphics::HostCellSize::default(),
        );
        let info = &infos[0];

        assert_eq!(info.id, focused_pane);
        assert_eq!(info.rect, area);
        assert_eq!(info.scrollbar_rect, None);
        assert_eq!(info.inner_rect, Rect::new(11, 4, 37, 6));
    }

    #[tokio::test]
    async fn tiny_pane_does_not_reserve_scrollbar_gutter() {
        let mut app = AppState::test_new();
        let mut workspace = Workspace::test_new("test");
        let root_pane = workspace.tabs[0].root_pane;
        workspace.tabs[0].runtimes.insert(
            root_pane,
            TerminalRuntime::test_with_scrollback_bytes(4, 8, 1024, b"ready\n"),
        );
        app.workspaces = vec![workspace];
        app.active = Some(0);

        let area = Rect::new(10, 3, 4, 8);
        let terminal_runtimes = TerminalRuntimeRegistry::new();
        let infos = compute_pane_infos(
            &app,
            &terminal_runtimes,
            area,
            false,
            crate::kitty_graphics::HostCellSize::default(),
        );
        let info = &infos[0];

        assert_eq!(info.rect, area);
        assert_eq!(info.scrollbar_rect, None);
        assert_eq!(info.inner_rect, area);
    }

    #[tokio::test]
    async fn pane_scrollbar_setting_controls_reserved_column() {
        let mut app = AppState::test_new();
        let mut workspace = Workspace::test_new("test");
        let root_pane = workspace.tabs[0].root_pane;
        workspace.tabs[0].runtimes.insert(
            root_pane,
            TerminalRuntime::test_with_scrollback_bytes(
                40,
                8,
                1024,
                b"one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\n",
            ),
        );
        app.workspaces = vec![workspace];
        app.active = Some(0);

        let area = Rect::new(10, 3, 40, 8);
        let terminal_runtimes = TerminalRuntimeRegistry::new();
        let infos = compute_pane_infos(
            &app,
            &terminal_runtimes,
            area,
            false,
            crate::kitty_graphics::HostCellSize::default(),
        );
        let info = &infos[0];

        assert_eq!(info.rect, area);
        assert_eq!(info.scrollbar_rect, Some(Rect::new(49, 3, 1, 8)));
        assert_eq!(info.inner_rect, Rect::new(10, 3, 39, 8));

        app.pane_scrollbars = false;
        let infos = compute_pane_infos(
            &app,
            &terminal_runtimes,
            area,
            false,
            crate::kitty_graphics::HostCellSize::default(),
        );
        let info = &infos[0];

        assert_eq!(info.rect, area);
        assert_eq!(info.scrollbar_rect, None);
        assert_eq!(info.inner_rect, area);
    }

    #[test]
    fn explicit_selection_bg_overrides_the_derived_neutral() {
        let host_theme = crate::terminal_theme::TerminalTheme {
            background: Some(crate::terminal_theme::RgbColor {
                r: 24,
                g: 22,
                b: 22,
            }),
            ..Default::default()
        };
        let mut palette = Palette::catppuccin();

        // Derived: a neutral lightening of the host background, which is what
        // disappears into the desktop behind a translucent terminal.
        let derived = automatic_selection_bg(&palette, host_theme);
        assert!(matches!(derived, Color::Rgb(..)));

        palette.pane_selection_bg = Some(Color::Rgb(0x4a, 0x36, 0x10));
        assert_eq!(
            automatic_selection_bg(&palette, host_theme),
            Color::Rgb(0x4a, 0x36, 0x10),
            "an explicit token must win over the derivation"
        );
        assert_ne!(automatic_selection_bg(&palette, host_theme), derived);
    }

    #[test]
    fn selection_highlight_uses_one_uniform_style() {
        let palette = Palette::catppuccin();
        let host_theme = crate::terminal_theme::TerminalTheme {
            foreground: None,
            background: Some(crate::terminal_theme::RgbColor {
                r: 12,
                g: 14,
                b: 16,
            }),
            ..Default::default()
        };
        let expected_style = automatic_selection_style(&palette, host_theme);
        let selection = Some(Selection::range(PaneId::from_raw(1), 0, 0, 2, None));
        let backend = ratatui::backend::TestBackend::new(4, 1);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();

        terminal
            .draw(|frame| {
                let buf = frame.buffer_mut();
                buf[(0, 0)].set_style(
                    Style::default()
                        .fg(Color::Rgb(10, 220, 120))
                        .bg(Color::Black),
                );
                buf[(1, 0)].set_style(
                    Style::default()
                        .fg(Color::Rgb(220, 180, 40))
                        .bg(Color::DarkGray)
                        .add_modifier(Modifier::BOLD),
                );
                buf[(2, 0)].set_style(Style::default().fg(Color::Blue).bg(Color::Reset));
                render_selection_highlight(
                    &selection,
                    frame,
                    PaneId::from_raw(1),
                    Rect::new(0, 0, 4, 1),
                    None,
                    &palette,
                    host_theme,
                );
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let first = buffer[(0, 0)].style();
        let second = buffer[(1, 0)].style();
        let third = buffer[(2, 0)].style();

        assert_eq!(first.fg, expected_style.fg);
        assert_eq!(second.fg, expected_style.fg);
        assert_eq!(third.fg, expected_style.fg);
        assert_eq!(first.bg, expected_style.bg);
        assert_eq!(second.bg, expected_style.bg);
        assert_eq!(third.bg, expected_style.bg);
        assert_eq!(first.add_modifier, expected_style.add_modifier);
        assert_eq!(second.add_modifier, expected_style.add_modifier);
        assert_eq!(third.add_modifier, expected_style.add_modifier);
        assert!(!second.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn automatic_selection_background_uses_host_background() {
        let bg = automatic_selection_bg(
            &Palette::terminal(),
            crate::terminal_theme::TerminalTheme {
                foreground: Some(crate::terminal_theme::RgbColor {
                    r: 230,
                    g: 230,
                    b: 230,
                }),
                background: Some(crate::terminal_theme::RgbColor {
                    r: 12,
                    g: 14,
                    b: 16,
                }),
                ..Default::default()
            },
        );

        let Color::Rgb(r, g, b) = bg else {
            panic!("selection background should resolve to rgb");
        };
        assert!(relative_luminance((r, g, b)) > relative_luminance((12, 14, 16)));
    }
}
