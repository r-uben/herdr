use std::collections::HashMap;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::Line,
    widgets::{Paragraph, Widget},
};

use super::*;

pub(super) struct AgentRow {
    pub(super) pane_id: String,
    pub(super) status: crate::api::schema::AgentStatus,
    pub(super) focused: bool,
    pub(super) rows: Vec<Vec<crate::ui::ResolvedToken>>,
}

pub(super) fn ordered_agent_pane_ids(
    snapshot: &ClientShellSnapshot,
    sort: crate::config::AgentPanelSortConfig,
) -> Vec<String> {
    if snapshot.agent_view_label.is_some() {
        return snapshot
            .agent_order
            .iter()
            .filter(|pane_id| {
                snapshot
                    .agents
                    .iter()
                    .any(|agent| agent.pane_id == pane_id.as_str())
            })
            .cloned()
            .collect();
    }
    let mut agents = snapshot.agents.iter().collect::<Vec<_>>();
    if sort == crate::config::AgentPanelSortConfig::Priority {
        agents.sort_by_key(|agent| {
            (
                std::cmp::Reverse(status_priority(agent.agent_status)),
                std::cmp::Reverse(agent.state_change_seq),
            )
        });
    }
    agents
        .into_iter()
        .map(|agent| agent.pane_id.clone())
        .collect()
}

pub(super) fn render_agent_panel(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    agent_scroll: &mut usize,
    hits: &mut ShellHitMap,
) {
    if !render_agent_panel_header(
        buffer,
        area,
        snapshot.agent_view_label.as_deref(),
        config,
        hits,
    ) {
        return;
    }

    let rows = agent_rows(snapshot, config, None);
    render_agent_list(
        buffer,
        area,
        &rows,
        snapshot
            .agent_view_label
            .as_ref()
            .map(|_| " no matching agents"),
        config,
        agent_scroll,
        hits,
        |row| row.rows.len(),
        |buffer, rect, row, hits| {
            hits.agents.push((rect, row.pane_id.clone()));
            render_agent_row(buffer, rect, row, config);
        },
    );
}

pub(super) fn render_agent_panel_header(
    buffer: &mut Buffer,
    area: Rect,
    agent_view_label: Option<&str>,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) -> bool {
    if area.height == 0 {
        return false;
    }
    if area.width > 2 {
        put_text(
            buffer,
            area.x.saturating_add(1),
            area.y,
            area.width.saturating_sub(2),
            &"─".repeat(area.width.saturating_sub(2) as usize),
            Style::default().fg(config.palette.surface_dim),
        );
    }
    if area.height < 2 {
        return false;
    }
    put_text(
        buffer,
        area.x,
        area.y + 1,
        area.width,
        " agents",
        Style::default()
            .fg(config.palette.overlay0)
            .add_modifier(Modifier::BOLD),
    );
    let sort_label = agent_view_label.unwrap_or(match config.agent_panel_sort {
        crate::config::AgentPanelSortConfig::Spaces => "grouped",
        crate::config::AgentPanelSortConfig::Priority => "priority",
    });
    let sort_width = display_width(sort_label).min(area.width as usize) as u16;
    let sort_rect = Rect::new(
        area.right().saturating_sub(sort_width.saturating_add(1)),
        area.y + 1,
        sort_width,
        1,
    );
    hits.agent_sort_toggle = if config.mouse_capture && agent_view_label.is_none() {
        sort_rect
    } else {
        Rect::default()
    };
    put_text(
        buffer,
        sort_rect.x,
        sort_rect.y,
        sort_rect.width,
        sort_label,
        Style::default()
            .fg(if agent_view_label.is_some() {
                config.palette.accent
            } else {
                config.palette.overlay0
            })
            .add_modifier(Modifier::BOLD),
    );
    true
}

pub(super) fn render_agent_list<T>(
    buffer: &mut Buffer,
    area: Rect,
    rows: &[T],
    empty_message: Option<&str>,
    config: &ClientShellConfig,
    agent_scroll: &mut usize,
    hits: &mut ShellHitMap,
    row_lines: impl Fn(&T) -> usize,
    mut render_row: impl FnMut(&mut Buffer, Rect, &T, &mut ShellHitMap),
) {
    let body = Rect::new(
        area.x,
        area.y.saturating_add(3),
        area.width,
        area.height.saturating_sub(3),
    );
    hits.agent_body = body;
    if body.is_empty() || rows.is_empty() {
        *agent_scroll = 0;
        if let Some(message) = empty_message.filter(|_| !body.is_empty()) {
            put_text(
                buffer,
                body.x,
                body.y,
                body.width,
                message,
                Style::default()
                    .fg(config.palette.overlay0)
                    .add_modifier(Modifier::DIM),
            );
        }
        return;
    }

    let row_heights = rows
        .iter()
        .map(|row| row_lines(row).max(1).min(u16::MAX as usize) as u16)
        .collect::<Vec<_>>();
    let gaps = rows
        .iter()
        .enumerate()
        .map(|(index, _)| {
            if index + 1 < rows.len() {
                config.agents.row_gap
            } else {
                0
            }
        })
        .collect::<Vec<_>>();
    let metrics =
        super::scroll::list_scroll_metrics(&row_heights, &gaps, body.height, *agent_scroll);
    hits.agent_max_scroll = metrics.max_offset_from_bottom;
    hits.agent_scroll_metrics = Some(metrics);
    *agent_scroll = metrics
        .max_offset_from_bottom
        .saturating_sub(metrics.offset_from_bottom);
    let show_scrollbar = metrics.max_offset_from_bottom > 0 && body.width > 1;
    let content_width = body.width.saturating_sub(u16::from(show_scrollbar));
    let mut y = body.y;
    for (index, row) in rows.iter().enumerate().skip(*agent_scroll) {
        let height = row_heights[index].min(body.height);
        if y.saturating_add(height) > body.bottom() {
            break;
        }
        let rect = Rect::new(body.x, y, content_width, height);
        render_row(buffer, rect, row, hits);
        y = y
            .saturating_add(height)
            .saturating_add(if index + 1 < rows.len() {
                config.agents.row_gap
            } else {
                0
            });
    }

    if show_scrollbar {
        let track = Rect::new(body.right().saturating_sub(1), body.y, 1, body.height);
        hits.agent_scrollbar = track;
        super::scroll::render_list_scrollbar(buffer, track, metrics, &config.palette);
    }
}

pub(super) fn agent_rows(
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    machine: Option<&str>,
) -> Vec<AgentRow> {
    ordered_agent_pane_ids(snapshot, config.agent_panel_sort)
        .into_iter()
        .filter_map(|pane_id| agent_row(snapshot, &pane_id, config, machine))
        .collect()
}

pub(super) fn agent_row(
    snapshot: &ClientShellSnapshot,
    pane_id: &str,
    config: &ClientShellConfig,
    machine: Option<&str>,
) -> Option<AgentRow> {
    let agent = snapshot
        .agents
        .iter()
        .find(|agent| agent.pane_id == pane_id)?;
    let workspace = snapshot
        .workspaces
        .iter()
        .find(|workspace| workspace.workspace_id == agent.workspace_id)?;
    let tab = snapshot.tabs.iter().find(|tab| tab.tab_id == agent.tab_id);
    let pane = snapshot
        .panes
        .iter()
        .find(|pane| pane.pane_id == agent.pane_id);
    let tab_count = snapshot
        .tabs
        .iter()
        .filter(|candidate| candidate.workspace_id == agent.workspace_id)
        .count();
    let tab_label = tab
        .filter(|tab| tab_count > 1 || tab.custom_label)
        .map(|tab| tab.label.as_str());
    let labels = agent
        .state_labels
        .iter()
        .cloned()
        .collect::<HashMap<_, _>>();
    let tokens = agent.tokens.iter().cloned().collect::<HashMap<_, _>>();
    let resolved_agent_label = resolve_sidebar_agent_label(agent, &tokens);
    let state_text = labels
        .get(status_text(agent.agent_status))
        .map(String::as_str)
        .unwrap_or_else(|| sidebar_status_text(agent.agent_status));
    let canonical_agent = agent
        .agent
        .as_deref()
        .and_then(crate::detect::parse_agent_label);
    let rows = crate::ui::sidebar_agent_rows(
        &config.agents,
        crate::ui::AgentTokenContext {
            machine,
            workspace: &workspace.label,
            tab: tab_label,
            pane: agent
                .title
                .as_deref()
                .or_else(|| pane.and_then(|pane| pane.label.as_deref())),
            agent_label: resolved_agent_label.as_deref(),
            agent_kind_label: agent.agent.as_deref(),
            terminal_title: agent.terminal_title.as_deref(),
            terminal_title_stripped: agent.terminal_title_stripped.as_deref(),
            canonical_agent,
            tokens: &tokens,
        },
        state_text,
    );
    Some(AgentRow {
        pane_id: agent.pane_id.clone(),
        status: agent.agent_status,
        focused: agent.focused,
        rows,
    })
}

pub(super) fn render_agent_row(
    buffer: &mut Buffer,
    rect: Rect,
    row: &AgentRow,
    config: &ClientShellConfig,
) {
    let palette = &config.palette;
    let name_style = if row.focused {
        Style::default()
            .fg(palette.text)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
            .fg(palette.subtext0)
            .add_modifier(Modifier::BOLD)
    };
    let status_style = Style::default().fg(status_color(row.status, palette));
    let secondary = Style::default().fg(palette.overlay0);
    let icon = (
        status_icon(row.status, config.status_indicators),
        Style::default().fg(status_color(row.status, palette)),
    );
    let rows = if row.rows.is_empty() {
        vec![vec![crate::ui::ResolvedToken {
            kind: crate::ui::ResolvedTokenKind::StateIcon,
            style: Default::default(),
        }]]
    } else {
        row.rows.clone()
    };
    let gutter = crate::ui::SIDEBAR_ROW_GUTTER;
    for (index, tokens) in rows.iter().take(rect.height as usize).enumerate() {
        let extra_indent = if index == 0 { 0usize } else { 2usize };
        let trailing_device = if tokens.len() > 1 {
            match tokens.last() {
                Some(crate::ui::ResolvedToken {
                    kind: crate::ui::ResolvedTokenKind::Device(label),
                    style,
                }) => Some((label.as_str(), *style)),
                _ => None,
            }
        } else {
            None
        };
        let left_tokens = if trailing_device.is_some() {
            &tokens[..tokens.len() - 1]
        } else {
            &tokens[..]
        };
        let mut spans = if extra_indent > 0 {
            vec![ratatui::text::Span::raw(" ".repeat(extra_indent))]
        } else {
            Vec::new()
        };
        let right_reserve = trailing_device
            .map(|(label, _)| display_width(label).saturating_add(2))
            .unwrap_or(0);
        let text_width = (rect
            .width
            .saturating_sub(gutter)
            .saturating_sub(extra_indent as u16) as usize)
            .saturating_sub(right_reserve);
        spans.extend(crate::ui::resolved_token_spans(
            left_tokens,
            icon,
            status_style,
            name_style,
            secondary,
            secondary,
            palette,
            text_width,
        ));
        let row_y = rect.y + index as u16;
        Paragraph::new(Line::from(spans)).render(
            Rect::new(
                rect.x.saturating_add(gutter),
                row_y,
                rect.width.saturating_sub(gutter),
                1,
            ),
            buffer,
        );
        if let Some((label, token_style)) = trailing_device {
            let tag_w = display_width(label).min(rect.width.saturating_sub(gutter) as usize) as u16;
            if tag_w > 0 && rect.width > tag_w.saturating_add(gutter + 1) {
                let mut tag_style = secondary;
                if let Some(fg) = token_style.fg {
                    tag_style = tag_style.fg(fg.ratatui());
                }
                let tag_x = rect.right().saturating_sub(tag_w.saturating_add(1));
                put_text(buffer, tag_x, row_y, tag_w, label, tag_style);
            }
        }
    }
    if row.focused {
        crate::ui::paint_row_wash(buffer, rect, palette.active_row_bg, palette);
        crate::ui::paint_active_edge(buffer, rect, palette);
    }
}

fn put_text(buffer: &mut Buffer, x: u16, y: u16, width: u16, text: &str, style: Style) {
    for (offset, character) in text.chars().take(width as usize).enumerate() {
        if let Some(cell) = buffer.cell_mut((x + offset as u16, y)) {
            cell.set_char(character).set_style(style);
        }
    }
}

fn display_width(text: &str) -> usize {
    unicode_width::UnicodeWidthStr::width(text)
}

fn sidebar_status_text(status: crate::api::schema::AgentStatus) -> &'static str {
    use crate::api::schema::AgentStatus;
    match status {
        AgentStatus::Blocked => "blocked",
        AgentStatus::Done => "done",
        AgentStatus::Working => "working",
        AgentStatus::Idle | AgentStatus::Unknown => "idle",
    }
}

pub(super) fn resolve_sidebar_agent_label(
    agent: &crate::protocol::ClientShellAgent,
    tokens: &HashMap<String, String>,
) -> Option<String> {
    if let Some(display_agent) = agent.display_agent.as_deref() {
        return Some(display_agent.to_ascii_lowercase());
    }
    if let Some(raw_model) = tokens
        .get("model")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    {
        let canonical = agent
            .agent
            .as_deref()
            .and_then(crate::detect::parse_agent_label);
        let model = crate::detect::model::normalize_detected_model(canonical, raw_model)
            .unwrap_or_else(|| raw_model.to_ascii_lowercase());
        if let Some(custom_name) = agent
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            let lower_name = custom_name.to_ascii_lowercase();
            let matches_harness = agent
                .agent
                .as_deref()
                .is_some_and(|kind| lower_name.eq_ignore_ascii_case(kind));
            let redundant_with_model = lower_name == model || model.contains(&lower_name);
            if !matches_harness && !redundant_with_model {
                return Some(format!("{model} · {lower_name}"));
            }
        }
        return Some(model);
    }
    agent
        .name
        .as_deref()
        .or(agent.agent.as_deref())
        .or(agent.title.as_deref())
        .map(str::to_ascii_lowercase)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::schema::AgentStatus;
    use crate::protocol::ClientShellAgent;

    fn sample_agent() -> ClientShellAgent {
        ClientShellAgent {
            pane_id: "pane_1".into(),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: None,
            display_agent: None,
            agent: Some("agy".into()),
            title: None,
            terminal_title: None,
            terminal_title_stripped: None,
            agent_status: AgentStatus::Idle,
            state_change_seq: 1,
            state_labels: Vec::new(),
            tokens: Vec::new(),
            focused: false,
        }
    }

    #[test]
    fn prefers_model_token_over_harness_name_in_sidebar() {
        let agent = sample_agent();
        let tokens = HashMap::from([("model".to_string(), "4 Neon (High)".to_string())]);
        assert_eq!(
            resolve_sidebar_agent_label(&agent, &tokens).as_deref(),
            Some("neon 4 (high)")
        );
    }

    #[test]
    fn combines_model_and_distinct_custom_agent_name() {
        let mut agent = sample_agent();
        agent.agent = Some("claude".into());
        agent.name = Some("reviewer".into());
        let tokens = HashMap::from([("model".to_string(), "opus 5.5".to_string())]);
        assert_eq!(
            resolve_sidebar_agent_label(&agent, &tokens).as_deref(),
            Some("opus 5.5 · reviewer")
        );

        // Redundant nickname matching a substring of the model is omitted.
        agent.name = Some("opus".into());
        assert_eq!(
            resolve_sidebar_agent_label(&agent, &tokens).as_deref(),
            Some("opus 5.5")
        );
    }

    #[test]
    fn falls_back_to_harness_when_model_token_absent() {
        let agent = sample_agent();
        assert_eq!(
            resolve_sidebar_agent_label(&agent, &HashMap::new()).as_deref(),
            Some("agy")
        );
    }
}
