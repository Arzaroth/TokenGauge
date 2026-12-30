use ratatui::backend::TestBackend;
use ratatui::layout::{Alignment, Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Bar, BarChart, BarGroup, Block, BorderType, Borders, Clear, List, ListItem, ListState,
    Paragraph, Wrap,
};
use ratatui::{Frame, Terminal};
use tokengauge_core::i18n::{fill, tr};
use tokengauge_core::panel::{PanelRow, Section, SectionKind, Segment, Tone, panel_spec};
use tokengauge_core::{ProviderRow, format_updated_relative, theme};

use crate::app::{AppState, Overlay};
use crate::theme::{dim, green, hex_to_color, provider_icon_color, tone_color};

// Width breakpoints: hide sidebar on narrow terminals.
const NARROW_BREAKPOINT: u16 = 80;
const SIDEBAR_WIDTH: u16 = 24;

pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

pub fn draw(frame: &mut Frame, state: &mut AppState, is_refreshing: bool) {
    let area = frame.area();
    let layout = Layout::vertical([
        Constraint::Length(3), // header
        Constraint::Min(0),    // body
        Constraint::Length(1), // footer
    ])
    .split(area);

    render_header(frame, layout[0], state, is_refreshing);
    render_body(frame, layout[1], state);
    render_footer(frame, layout[2], state, is_refreshing);

    match &state.overlay {
        // Full screen: the panel underneath is drawn and then covered, which is
        // wasteful but keeps the layout code in one place.
        Overlay::Sync(sync) => sync.render(frame, area),
        Overlay::History(history) => history.render(frame, area),
        Overlay::Help => render_help_popup(frame, area),
        Overlay::None => {}
    }
}

// ---------------------------------------------------------------------------
// Header
// ---------------------------------------------------------------------------

fn render_header(frame: &mut Frame, area: Rect, state: &AppState, is_refreshing: bool) {
    // Half-circle rotation: vertically center-aligned in most fonts, unlike
    // Braille spinners which sit a row low.
    let spinner_frames = ["◐", "◓", "◑", "◒"];
    let spinner = spinner_frames[state.spinner_index % spinner_frames.len()];

    let title = Span::styled(
        "  TokenGauge",
        Style::default()
            .fg(Color::LightCyan)
            .add_modifier(Modifier::BOLD),
    );
    let separator = Span::styled("  ·  ", Style::default().fg(dim()));
    let status = if is_refreshing {
        Span::styled(
            format!("{spinner} {}", tr("refreshing")),
            Style::default()
                .fg(hex_to_color(&theme().yellow))
                .add_modifier(Modifier::BOLD),
        )
    } else {
        // The row's own instant, not this process's last fetch: a refresh that
        // found the snapshot fresh enough serves the cache, and measuring from
        // it read "just now" over figures ten minutes old.
        let hint = tokengauge_core::refresh_hint(
            state
                .rows
                .get(state.active_tab)
                .and_then(|r| r.updated_iso.as_deref()),
            tokengauge_core::now_ms(),
        );
        Span::styled(hint, Style::default().fg(dim()))
    };

    let provider_count = state.rows.len();
    let count_span = Span::styled(
        if provider_count == 1 {
            tr("1 provider").to_string()
        } else {
            fill(tr("{count} providers"), &[("count", &provider_count)])
        },
        Style::default().fg(dim()),
    );

    let line = Line::from(vec![
        title,
        separator.clone(),
        status,
        separator,
        count_span,
    ]);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(dim()));
    let paragraph = Paragraph::new(line).block(block);
    frame.render_widget(paragraph, area);
}

// ---------------------------------------------------------------------------
// Body: Sidebar + Detail
// ---------------------------------------------------------------------------

fn render_body(frame: &mut Frame, area: Rect, state: &mut AppState) {
    if state.rows.is_empty() && state.errors.is_empty() {
        let message = state
            .last_error
            .as_deref()
            .or(state.status_message.as_deref())
            .unwrap_or(tr("No providers returned"));
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(format!(" {} ", tr("Usage")))
            .border_style(Style::default().fg(dim()));
        let paragraph = Paragraph::new(message)
            .style(Style::default().fg(Color::Red))
            .block(block);
        frame.render_widget(paragraph, area);
        return;
    }

    let has_errors = !state.errors.is_empty();
    let with_errors = if has_errors {
        let err_h = ((state.errors.len() as u16) + 2 + 1).min(8);
        Layout::vertical([Constraint::Min(0), Constraint::Length(err_h)]).split(area)
    } else {
        Layout::vertical([Constraint::Min(0)]).split(area)
    };
    let usage_area = with_errors[0];

    if state.rows.is_empty() {
        // Errors only
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(format!(" {} ", tr("Usage")))
            .border_style(Style::default().fg(dim()));
        let paragraph = Paragraph::new(tr("Errors only - no usable provider data"))
            .style(Style::default().fg(Color::Red))
            .block(block);
        frame.render_widget(paragraph, usage_area);
    } else if state.panel.overview && state.rows.len() > 1 {
        render_overview(frame, usage_area, state);
    } else if usage_area.width < NARROW_BREAKPOINT {
        // Narrow mode: hide sidebar, show only the active provider's detail.
        render_detail(frame, usage_area, state);
    } else {
        let cols = Layout::horizontal([Constraint::Length(SIDEBAR_WIDTH), Constraint::Min(0)])
            .split(usage_area);
        render_sidebar(frame, cols[0], state);
        render_detail(frame, cols[1], state);
    }

    if has_errors {
        render_errors(frame, with_errors[1], state);
    }
}

fn render_overview(frame: &mut Frame, area: Rect, state: &AppState) {
    let width = usize::from(area.width.saturating_sub(34)).min(48);
    let mut has_marker = false;
    let items: Vec<_> = state
        .rows
        .iter()
        .map(|row| {
            let (icon, color) = provider_icon_color(&row.provider);
            let mut lines = vec![Line::from(vec![
                Span::styled(format!("{icon} "), Style::default().fg(color)),
                Span::styled(
                    format!(
                        "{}  {}",
                        tokengauge_core::provider_label(&row.provider),
                        row.plan_label.as_deref().unwrap_or_default()
                    ),
                    Style::default().add_modifier(Modifier::BOLD),
                ),
            ])];
            for line in tokengauge_core::panel::overview(row) {
                let available = usize::from(area.width.saturating_sub(4));
                let fixed = Line::from(line.text(0)).width();
                let width = width.min(available.saturating_sub(fixed));
                has_marker |= width > 0 && line.marker.is_some();
                lines.push(Line::styled(
                    line.text(width),
                    Style::default().fg(tone_color(line.tone)),
                ));
            }
            ListItem::new(lines)
        })
        .collect();
    let mut block = section_block(tr("Overview"));
    if has_marker {
        block = block.title(Line::from(tr("│ Even pace")).right_aligned());
    }
    let list = List::new(items)
        .block(block)
        .highlight_symbol("▸ ")
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED));
    frame.render_stateful_widget(
        list,
        area,
        &mut ListState::default().with_selected(Some(state.active_tab)),
    );
}

fn render_sidebar(frame: &mut Frame, area: Rect, state: &mut AppState) {
    let items: Vec<ListItem> = state
        .rows
        .iter()
        .map(|row| {
            let (icon, color) = provider_icon_color(&row.provider);
            let used = row.session_used.or(row.weekly_used).unwrap_or(0);
            // Tone::for_percent is the tier's owner; the palette is this
            // frontend's. Reaching for a second threshold table here is how the
            // sidebar and the gauge under it come to disagree.
            let pct_color = tone_color(Tone::for_percent(used));
            let name = truncate(&row.provider, 12);
            let pct_str = if row.session_used.is_some() || row.weekly_used.is_some() {
                format!("{used}%")
            } else {
                "—".to_string()
            };
            ListItem::new(Line::from(vec![
                Span::styled(icon.to_string(), Style::default().fg(color)),
                Span::raw("  "),
                Span::raw(name),
                Span::raw("  "),
                Span::styled(
                    pct_str,
                    Style::default().fg(pct_color).add_modifier(Modifier::BOLD),
                ),
            ]))
        })
        .collect();

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(format!(" {} ", tr("Providers")))
        .border_style(Style::default().fg(dim()));

    let list = List::new(items)
        .block(block)
        .highlight_style(
            // Keep per-span colors (icon brand color, tier-tinted percent)
            // visible by NOT setting fg on the highlight style.
            Style::default()
                .bg(Color::Rgb(0x31, 0x32, 0x44))
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▸ ");

    let mut list_state = ListState::default();
    list_state.select(Some(state.active_tab));
    frame.render_stateful_widget(list, area, &mut list_state);
}

fn select_token_tab(spec: &mut Vec<Section>, preferred: &str) {
    let tabs = tokengauge_core::panel::token_tabs(spec);
    let Some(active) = tokengauge_core::panel::selected_token_tab(&tabs, preferred) else {
        return;
    };
    spec.retain_mut(|section| {
        if !tabs.iter().any(|tab| tab.value == section.id) {
            return true;
        }
        if section.id != tabs[active].value {
            return false;
        }
        let labels = tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                if index == active {
                    format!("[{}]", tab.label)
                } else {
                    tab.label.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("  ");
        section.title = format!("t  {labels}   {}", tabs[active].heading);
        true
    });
}

fn render_detail(frame: &mut Frame, area: Rect, state: &mut AppState) {
    let row = &state.rows[state.active_tab];
    let title = detail_title_line(row);
    // The core resolves the whole panel: which sections exist, in what order,
    // and every string in them. This frontend picks a shape per kind and loops,
    // so a section added in panel.rs reaches the terminal with no edit here.
    let mut spec = panel_spec(row, &state.panel);
    select_token_tab(&mut spec, state.token_tab);

    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(title)
        .border_style(Style::default().fg(dim()));
    let inner = block.inner(area);
    let total: u16 = spec.iter().map(|s| section_height(s, inner.width)).sum();
    if std::mem::take(&mut state.reveal_tokens) {
        state.detail_offset = spec
            .iter()
            .take_while(|s| s.id != state.token_tab)
            .map(|s| section_height(s, inner.width))
            .sum();
    }
    let window = scroll_window(total, inner.height, state.detail_offset);
    state.detail_offset = window.offset;
    state.detail_page = inner.height.max(1);
    if let Some(hint) = window.hint() {
        block = block.title_bottom(Line::from(Span::styled(hint, Style::default().fg(dim()))));
    }
    frame.render_widget(block, area);

    if window.above == 0 && window.below == 0 {
        render_sections(frame, inner, &spec);
        return;
    }
    // The pane is a window on the whole panel: drawn off screen at full height
    // and copied from the offset, so one section taller than the pane (an
    // uncapped device list) scrolls line by line like the rest.
    let mut canvas =
        Terminal::new(TestBackend::new(inner.width, total)).expect("an in-memory terminal");
    canvas
        .draw(|f| render_sections(f, f.area(), &spec))
        .expect("drawing to memory");
    let drawn = canvas.backend().buffer();
    let buf = frame.buffer_mut();
    for y in 0..inner.height {
        for x in 0..inner.width {
            buf[(inner.x + x, inner.y + y)] = drawn[(x, y + window.offset)].clone();
        }
    }
}

fn render_sections(frame: &mut Frame, area: Rect, spec: &[Section]) {
    let mut constraints: Vec<Constraint> = spec
        .iter()
        .map(|section| Constraint::Length(section_height(section, area.width)))
        .collect();
    constraints.push(Constraint::Min(0));
    let chunks = Layout::vertical(constraints).split(area);
    for (i, section) in spec.iter().enumerate() {
        render_section(frame, chunks[i], section);
    }
}

/// Which lines of a panel `total` lines tall a pane `height` lines tall shows.
struct ScrollWindow {
    offset: u16,
    above: u16,
    below: u16,
}

impl ScrollWindow {
    /// What the pane's bottom border says when lines are off screen.
    fn hint(&self) -> Option<String> {
        if self.above == 0 && self.below == 0 {
            return None;
        }
        let mut parts = Vec::new();
        if self.above > 0 {
            parts.push(format!("↑ {}", self.above));
        }
        if self.below > 0 {
            parts.push(format!("↓ {}", self.below));
        }
        Some(format!(" {} · J/K {} ", parts.join(" · "), tr("scroll")))
    }
}

fn scroll_window(total: u16, height: u16, offset: u16) -> ScrollWindow {
    let offset = offset.min(total.saturating_sub(height));
    ScrollWindow {
        offset,
        above: offset,
        below: total.saturating_sub(offset + height),
    }
}

fn detail_title_line(row: &ProviderRow) -> Line<'static> {
    let (icon, icon_color) = provider_icon_color(&row.provider);
    let plan = row
        .plan_label
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|p| format!(" · {p}"))
        .unwrap_or_default();
    let updated = row
        .updated_iso
        .as_deref()
        .and_then(format_updated_relative)
        .map(|r| fill(tr(" · updated {when}"), &[("when", &r)]))
        .unwrap_or_default();
    Line::from(vec![
        Span::raw(" "),
        Span::styled(icon.to_string(), Style::default().fg(icon_color)),
        Span::raw("  "),
        Span::styled(
            row.provider.clone(),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("{plan}{updated} "), Style::default().fg(dim())),
    ])
}

// ---------------------------------------------------------------------------
// Panel sections
// ---------------------------------------------------------------------------

/// Rows past this are dropped from a `Bars` section. The detail pane is one
/// screen with no scroll, and a long tail of sub-1% models pushes the sections
/// under it off the bottom.
const BARS_ROW_CAP: usize = 6;

/// The section drawn as a chart instead of a row list. Same section, same
/// numbers, a shape worth the vertical space a terminal has - the layout
/// exemption this frontend holds is exactly this kind of swap, and the strings
/// still come from the spec.
const DAY_CHART_ID: &str = "tokens_by_day";
const DAY_CHART_HEIGHT: u16 = 5;

/// The one `Bars` section that is never trimmed. A model list has a long tail
/// of sub-1% entries and losing it costs nothing; the device list is the answer
/// to "where did this total come from", and a machine dropped off the bottom
/// makes the rows stop adding up to the figure above them. Every other frontend
/// draws all of them.
const UNCAPPED_ID: &str = "tokens_by_device";

fn section_rows(section: &Section) -> &[PanelRow] {
    match section.kind {
        SectionKind::Bars if section.id != UNCAPPED_ID => {
            &section.rows[..section.rows.len().min(BARS_ROW_CAP)]
        }
        _ => &section.rows,
    }
}

/// Lines the title and note take in a pane `width` wide, counted by the same
/// `Paragraph` that draws them so a wrapped word never clips the last line.
fn header_height(section: &Section, width: u16) -> u16 {
    section_header(section).line_count(width) as u16
}

/// Lines the note alone wraps to, for a section whose title rides a border.
fn note_height(section: &Section, width: u16) -> u16 {
    section.note.as_deref().map_or(0, |note| {
        Paragraph::new(note_line(note))
            .wrap(Wrap { trim: false })
            .line_count(width) as u16
    })
}

fn section_height(section: &Section, width: u16) -> u16 {
    if section.id == DAY_CHART_ID {
        return DAY_CHART_HEIGHT;
    }
    let rows = section_rows(section).len() as u16;
    match section.kind {
        // Header, one line per meter, then a spacer before what follows.
        SectionKind::Meters => header_height(section, width) + rows + 1,
        SectionKind::Rows => header_height(section, width) + rows,
        // The title rides a top border rather than taking a line of its own.
        SectionKind::Bars if section.id == UNCAPPED_ID => {
            1 + note_height(section, width) + bar_rows(section, width).line_count(width) as u16
        }
        SectionKind::Bars => 1 + note_height(section, width) + rows,
    }
}

fn render_section(frame: &mut Frame, area: Rect, section: &Section) {
    if section.id == DAY_CHART_ID {
        render_day_chart(frame, area, section);
        return;
    }
    match section.kind {
        SectionKind::Meters => render_meters(frame, area, section),
        SectionKind::Bars => render_bars(frame, area, section),
        SectionKind::Rows => render_rows(frame, area, section),
    }
}

/// A dim heading on a line of its own, for the kinds that do not draw a table,
/// with the section's note wrapped under it.
fn section_header(section: &Section) -> Paragraph<'static> {
    let mut lines = vec![Line::from(Span::styled(
        format!(" {}", section.title),
        Style::default().fg(dim()).add_modifier(Modifier::BOLD),
    ))];
    lines.extend(section.note.as_deref().map(note_line));
    Paragraph::new(lines).wrap(Wrap { trim: false })
}

fn note_line(note: &str) -> Line<'static> {
    Line::from(Span::styled(format!(" {note}"), Style::default().fg(dim())))
}

fn split_bar_spans(segments: &[Segment], width: usize) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let separated = tokengauge_core::segment_separators(segments.len(), width);
    for (i, (seg, (cells, filled))) in segments
        .iter()
        .zip(tokengauge_core::segment_cells(segments, width))
        .enumerate()
    {
        if i > 0 && separated {
            spans.push(Span::styled("│", Style::default().fg(dim())));
        }
        spans.push(Span::styled(
            "█".repeat(filled),
            Style::default().fg(tone_color(seg.tone)),
        ));
        spans.push(Span::styled(
            "░".repeat(cells - filled),
            Style::default().fg(dim()),
        ));
    }
    spans
}

/// A heading riding a top border, for the kinds that do.
fn section_block(title: &str) -> Block<'static> {
    Block::default()
        .borders(Borders::TOP)
        .border_style(Style::default().fg(dim()))
        .title(Span::styled(
            format!(" {title} "),
            Style::default().fg(dim()).add_modifier(Modifier::BOLD),
        ))
}

/// Label, gauge and value on one line, the footnote and the tinted pace badge
/// trailing. The gauge is hand-rolled: ratatui's Gauge rounds up to keep its
/// inline label visible, which exaggerated low percentages.
fn render_meters(frame: &mut Frame, area: Rect, section: &Section) {
    let rows = section_rows(section);
    if rows.is_empty() {
        return;
    }
    let header = header_height(section, area.width);
    let constraints: Vec<Constraint> = std::iter::once(Constraint::Length(header))
        .chain((0..rows.len() + 1).map(|_| Constraint::Length(1)))
        .collect();
    let chunks = Layout::vertical(constraints).split(area);
    frame.render_widget(section_header(section), chunks[0]);

    // Size the label column to the widest label, capped, so a full name like
    // "Weekly (Sonnet)" does not ellipsize when there is room for it.
    let widest = rows
        .iter()
        .map(|r| r.label.chars().count())
        .max()
        .unwrap_or(0);
    let max_label_w = if area.width >= 100 {
        24
    } else if area.width >= 80 {
        20
    } else {
        16
    };
    let label_w = widest.clamp(8, max_label_w) as u16;
    let value_w = rows
        .iter()
        .map(|r| r.value.chars().count())
        .max()
        .unwrap_or(0);
    // Below this width the trailing "Resets ..." column costs more than the
    // gauge it would squeeze.
    let trail_w: u16 = if area.width < 64 { 0 } else { 26 };
    // Two columns of gutter so the gauge does not butt up against the label.
    const GUTTER: u16 = 2;

    for (i, row) in rows.iter().enumerate() {
        let inner = chunks[i + 1].inner(Margin {
            horizontal: 1,
            vertical: 0,
        });
        let (label_slot, bar_slot, trail_slot) = if trail_w > 0 {
            let split = Layout::horizontal([
                Constraint::Length(label_w),
                Constraint::Length(GUTTER),
                Constraint::Min(20),
                Constraint::Length(trail_w),
            ])
            .split(inner);
            (split[0], split[2], Some(split[3]))
        } else {
            let split = Layout::horizontal([
                Constraint::Length(label_w),
                Constraint::Length(GUTTER),
                Constraint::Min(10),
            ])
            .split(inner);
            (split[0], split[2], None)
        };

        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                truncate(&row.label, label_w as usize),
                Style::default().fg(dim()).add_modifier(Modifier::BOLD),
            ))),
            label_slot,
        );

        let color = tone_color(row.tone);
        let bar_w = bar_slot.width.saturating_sub(value_w as u16 + 2) as usize;
        let mut spans = if row.segments.is_empty() {
            let filled =
                (row.fraction.unwrap_or(0.0).clamp(0.0, 1.0) * bar_w as f64).round() as usize;
            let filled = filled.min(bar_w);
            vec![
                Span::styled("█".repeat(filled), Style::default().fg(color)),
                Span::styled("░".repeat(bar_w - filled), Style::default().fg(dim())),
            ]
        } else {
            split_bar_spans(&row.segments, bar_w)
        };
        spans.push(Span::styled(
            format!(" {:>value_w$}", row.value),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ));
        frame.render_widget(Paragraph::new(Line::from(spans)), bar_slot);

        let Some(trail_area) = trail_slot else {
            continue;
        };
        // Reserve room for " · {badge}" so the pace projection never loses the
        // column to a long reset time.
        let footnote_budget = if row.badge.is_empty() {
            trail_w as usize - 1
        } else {
            (trail_w as usize).saturating_sub(row.badge.chars().count() + 4)
        };
        let mut spans = vec![Span::styled(
            truncate(&row.footnote, footnote_budget),
            Style::default().fg(dim()),
        )];
        if !row.badge.is_empty() {
            spans.push(Span::styled(
                format!(" · {}", row.badge),
                Style::default().fg(tone_color(row.badge_tone)),
            ));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), trail_area);
    }
}

fn render_bars(frame: &mut Frame, area: Rect, section: &Section) {
    let block = section_block(&section.title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let inner = match section.note.as_deref() {
        Some(note) => {
            let split = Layout::vertical([
                Constraint::Length(note_height(section, inner.width)),
                Constraint::Min(0),
            ])
            .split(inner);
            frame.render_widget(
                Paragraph::new(note_line(note)).wrap(Wrap { trim: false }),
                split[0],
            );
            split[1]
        }
        None => inner,
    };

    frame.render_widget(bar_rows(section, inner.width), inner);
}

fn bar_rows(section: &Section, width: u16) -> Paragraph<'static> {
    let rows = section_rows(section);
    let name_cap = ((width as usize).saturating_sub(20) / 2).clamp(8, 24);
    let name_w = rows
        .iter()
        .map(|r| truncate(&r.label, name_cap).chars().count())
        .max()
        .unwrap_or(8)
        .max(8);
    let value_w = rows
        .iter()
        .map(|r| r.value.chars().count())
        .max()
        .unwrap_or(6);
    let suffix_w = rows
        .iter()
        .map(|r| r.suffix.chars().count())
        .max()
        .unwrap_or(0);

    let pad = "  ";
    let fixed = pad.len() + name_w + 2 + value_w + 2 + suffix_w;
    let stacked = section.id == UNCAPPED_ID && fixed + 4 > usize::from(width);
    let reserved = if stacked {
        pad.len() + name_w + 1
    } else {
        fixed
    };
    let bar_room = usize::from(width).saturating_sub(reserved).max(4);

    let mut lines = Vec::new();
    for row in rows {
        let filled =
            (row.fraction.unwrap_or(0.0).clamp(0.0, 1.0) * bar_room as f64).round() as usize;
        let filled = filled.min(bar_room);
        let name_style = if row.emphasized {
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(dim())
        };
        let mut spans = vec![
            Span::raw(pad),
            Span::styled(
                format!("{:<name_w$}", truncate(&row.label, name_w)),
                name_style,
            ),
            Span::raw(" "),
            Span::styled(
                format!("{}{}", "█".repeat(filled), "░".repeat(bar_room - filled)),
                Style::default().fg(green()),
            ),
        ];
        if stacked {
            lines.push(Line::from(spans));
            spans = vec![Span::raw(pad)];
        } else {
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(
            format!("{:>value_w$}", row.value),
            Style::default().fg(green()).add_modifier(Modifier::BOLD),
        ));
        if !row.suffix.is_empty() {
            spans.push(Span::styled(
                format!("  {}", row.suffix),
                Style::default().fg(dim()),
            ));
        }
        lines.push(Line::from(spans));
    }
    let paragraph = Paragraph::new(lines);
    if stacked {
        paragraph.wrap(Wrap { trim: false })
    } else {
        paragraph
    }
}

/// Label, value, tinted badge and dim suffix on one line, no bar. The cost
/// figures - and the sync health note that qualifies every one of them, which
/// is why it is drawn here and not only on the sync screen.
fn render_rows(frame: &mut Frame, area: Rect, section: &Section) {
    let header = header_height(section, area.width);
    let chunks = Layout::vertical([Constraint::Length(header), Constraint::Min(0)]).split(area);
    frame.render_widget(section_header(section), chunks[0]);

    let rows = section_rows(section);
    let label_w = rows
        .iter()
        .map(|r| r.label.chars().count())
        .max()
        .unwrap_or(0)
        .max(8);
    let value_w = rows
        .iter()
        .map(|r| r.value.chars().count())
        .max()
        .unwrap_or(0);

    let lines: Vec<Line<'static>> = rows
        .iter()
        .map(|row| {
            let mut spans = vec![
                Span::raw("  "),
                Span::styled(
                    format!("{:<label_w$}", row.label),
                    Style::default().add_modifier(Modifier::BOLD),
                ),
                Span::raw("  "),
                Span::styled(
                    format!("{:>value_w$}", row.value),
                    Style::default().fg(green()),
                ),
            ];
            if !row.badge.is_empty() {
                spans.push(Span::raw("  "));
                spans.push(Span::styled(
                    row.badge.clone(),
                    Style::default().fg(tone_color(row.badge_tone)),
                ));
            }
            if !row.suffix.is_empty() {
                spans.push(Span::styled(
                    format!("  ·  {}", row.suffix),
                    Style::default().fg(dim()),
                ));
            }
            Line::from(spans)
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), chunks[1]);
}

/// The day rows as a bar chart. The day names and the amounts under them are
/// the spec's own strings, so nothing here derives a date from the wall clock -
/// the weekday letters used to be counted back from `now`, which relabelled the
/// whole week in a shell left open past midnight.
fn render_day_chart(frame: &mut Frame, area: Rect, section: &Section) {
    let block = section_block(&section.title);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = &section.rows;
    if rows.is_empty() || inner.width == 0 {
        return;
    }
    let n = rows.len() as u16;
    let gap: u16 = 1;
    let bar_width = (inner.width.saturating_sub(gap * (n - 1)) / n).max(3);
    let stride = bar_width + gap;

    // BarChart carries one label row; the amounts get a caption row below it.
    let split = Layout::vertical([Constraint::Min(2), Constraint::Length(1)]).split(inner);
    let (bars_area, amounts_area) = (split[0], split[1]);

    // Charted on the share the spec resolved rather than the raw value, so the
    // tallest day fills the chart whatever unit is behind it.
    let bars: Vec<Bar> = rows
        .iter()
        .map(|row| {
            Bar::default()
                .value((row.fraction.unwrap_or(0.0).clamp(0.0, 1.0) * 1000.0).round() as u64)
                .label(Line::from(truncate(&row.label, bar_width as usize)))
                .text_value(String::new())
                .style(Style::default().fg(green()))
                .value_style(Style::default().fg(green()).bg(green()))
        })
        .collect();
    let group = BarGroup::default().bars(&bars);
    frame.render_widget(
        BarChart::default()
            .data(group)
            .max(1000)
            .bar_width(bar_width)
            .bar_gap(gap)
            .label_style(Style::default().fg(dim())),
        bars_area,
    );

    for (i, row) in rows.iter().enumerate() {
        let x = i as u16 * stride;
        if x >= amounts_area.width {
            break;
        }
        let cell = Rect {
            x: amounts_area.x + x,
            y: amounts_area.y,
            width: bar_width.min(amounts_area.width - x),
            height: 1,
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                truncate(&row.suffix, cell.width as usize),
                Style::default().fg(green()).add_modifier(Modifier::BOLD),
            )))
            .alignment(Alignment::Center),
            cell,
        );
    }
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

fn render_errors(frame: &mut Frame, area: Rect, state: &AppState) {
    let error_lines: Vec<Line> = state
        .errors
        .iter()
        .map(|err| {
            Line::styled(
                format!(" {}", truncate(&err.to_string(), 80)),
                Style::default().fg(Color::LightRed),
            )
        })
        .chain(std::iter::once(Line::from(Span::styled(
            fill(
                tr(" Full details: {path}"),
                &[("path", &state.cache_file.display())],
            ),
            Style::default().fg(Color::DarkGray),
        ))))
        .collect();

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(format!(" {} ", tr("Errors")))
        .border_style(Style::default().fg(Color::Red));
    let widget = Paragraph::new(error_lines)
        .block(block)
        .wrap(Wrap { trim: false });
    frame.render_widget(widget, area);
}

// ---------------------------------------------------------------------------
// Footer + Help popup
// ---------------------------------------------------------------------------

fn render_footer(frame: &mut Frame, area: Rect, state: &AppState, is_refreshing: bool) {
    let (status_text, status_color) = match state.status_message.as_deref() {
        Some(message) => (message, Color::Yellow),
        None if is_refreshing => (tr("refreshing"), hex_to_color(&theme().yellow)),
        None => (tr("idle"), Color::DarkGray),
    };

    let key = Style::default()
        .fg(Color::LightCyan)
        .add_modifier(Modifier::BOLD);
    let dim_s = Style::default().fg(Color::Gray);
    let sep = Style::default().fg(Color::DarkGray);
    let mut spans = vec![
        Span::raw(" "),
        Span::styled("j/k", key),
        Span::styled(format!(" {}", tr("select")), dim_s),
        Span::styled("  ", sep),
        Span::styled("o", key),
        Span::styled(format!(" {}  ", tr("Overview")), dim_s),
        Span::styled("x", key),
        Span::styled(format!(" {}  ", tr("Start session")), dim_s),
        Span::styled("J/K", key),
        Span::styled(format!(" {}", tr("scroll")), dim_s),
        Span::styled("  ", sep),
        Span::styled("r", key),
        Span::styled(format!(" {}", tr("refresh")), dim_s),
        Span::styled("  ", sep),
        Span::styled("u", key),
        Span::styled(format!(" {}", tr("dashboard")), dim_s),
        Span::styled("  ", sep),
        Span::styled("s", key),
        Span::styled(format!(" {}", tr("status")), dim_s),
        Span::styled("  ", sep),
        Span::styled("S", key),
        Span::styled(format!(" {}", tr("sync")), dim_s),
        Span::styled("  ", sep),
    ];
    if state.remuda_serving {
        spans.extend([
            Span::styled("m", key),
            Span::styled(" remuda", dim_s),
            Span::styled("  ", sep),
            Span::styled("+", key),
            Span::styled(format!(" {}", tr("add account")), dim_s),
            Span::styled("  ", sep),
        ]);
    }
    let essential = [
        Span::styled("?", key),
        Span::styled(format!(" {}", tr("help")), dim_s),
        Span::styled("  ", sep),
        Span::styled("q", key),
        Span::styled(format!(" {}", tr("quit")), dim_s),
    ];
    let status = Span::styled(
        status_text,
        Style::default()
            .fg(status_color)
            .add_modifier(Modifier::BOLD),
    );
    let divider = Span::styled("  ·  ", sep);
    let reserved =
        essential.iter().map(Span::width).sum::<usize>() + divider.width() + status.width();
    if reserved > usize::from(area.width) && state.status_message.is_some() {
        spans = vec![
            status,
            divider,
            Span::styled("?", key),
            Span::styled(format!(" {}", tr("help")), dim_s),
        ];
    } else {
        let mut budget = usize::from(area.width).saturating_sub(reserved);
        let mut keep = 0;
        for (i, span) in spans.iter().enumerate() {
            if span.width() > budget {
                break;
            }
            budget -= span.width();
            if span.content.ends_with("  ") {
                keep = i + 1;
            }
        }
        spans.truncate(keep);
        spans.extend(essential);
        spans.extend([divider, status]);
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_help_popup(frame: &mut Frame, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(hex_to_color(&theme().yellow)))
        .title(Span::styled(
            format!(" {} ", tr("Keybindings")),
            Style::default()
                .fg(hex_to_color(&theme().yellow))
                .add_modifier(Modifier::BOLD),
        ));

    let key = Style::default()
        .fg(Color::LightCyan)
        .add_modifier(Modifier::BOLD);
    let desc = Style::default().fg(Color::Gray);
    let lines = vec![
        Line::from(""),
        binding_line("j / ↓", tr("select next provider"), key, desc),
        binding_line("k / ↑", tr("select previous provider"), key, desc),
        binding_line("h / l", tr("select prev / next provider"), key, desc),
        binding_line("o", tr("Overview"), key, desc),
        binding_line("x", tr("Start session"), key, desc),
        binding_line("t", tr("Next token breakdown"), key, desc),
        binding_line("g / G", tr("first / last provider"), key, desc),
        binding_line(
            "J / K",
            tr("scroll the panel (PgDn / PgUp a page)"),
            key,
            desc,
        ),
        binding_line("r", tr("refresh now"), key, desc),
        binding_line("u", tr("open provider dashboard"), key, desc),
        binding_line("s", tr("open provider status page"), key, desc),
        binding_line("S", tr("fleet sync setup"), key, desc),
        binding_line("H", tr("spend history"), key, desc),
        binding_line("m", tr("open remuda (while it serves)"), key, desc),
        binding_line(
            "+",
            tr("add an account in remuda (while it serves)"),
            key,
            desc,
        ),
        binding_line("?", tr("toggle this help"), key, desc),
        binding_line("q / esc", tr("quit"), key, desc),
        Line::from(""),
        Line::from(Span::styled(
            format!("  TokenGauge v{}", env!("CARGO_PKG_VERSION")),
            Style::default().fg(dim()),
        )),
        Line::from(Span::styled(
            format!("  {}", tr("press any key to close")),
            Style::default().fg(dim()),
        )),
    ];
    let height = area.height.min(lines.len() as u16 + 2);
    let width = area
        .width
        .min(lines.iter().map(Line::width).max().unwrap_or_default() as u16 + 4);
    let popup = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, popup);
    let paragraph = Paragraph::new(lines).block(block);
    frame.render_widget(paragraph, popup);
}

fn binding_line(
    key_str: &str,
    desc_str: &str,
    key_style: Style,
    desc_style: Style,
) -> Line<'static> {
    Line::from(vec![
        Span::raw("  "),
        Span::styled(format!("{key_str:<10}"), key_style),
        Span::styled(desc_str.to_string(), desc_style),
    ])
}

#[cfg(test)]
mod tests {
    /// Another test loading a config can switch the shared language to the
    /// developer's locale, so a test that reads English pins it on its thread.
    fn in_english(body: fn()) {
        tokengauge_core::i18n::with_language(tokengauge_core::i18n::Language::En, body);
    }

    #[test]
    fn overview_renders_local_tokens_and_names_a_failed_provider_once() {
        in_english(|| {
            let mut state = AppState::new(std::path::PathBuf::new());
            let mut local = provider_with_sync_note();
            local.provider = "Local".into();
            local.session_used = None;
            state.rows = vec![provider_with_sync_note(), local];
            state.panel.overview = true;
            state.errors.push(tokengauge_core::ProviderFetchError::new(
                "antigravity".into(),
                "Antigravity not signed in - run `agy`",
            ));
            let mut terminal = Terminal::new(TestBackend::new(80, 30)).unwrap();
            terminal
                .draw(|frame| draw(frame, &mut state, false))
                .unwrap();
            let text: String = terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            assert!(
                text.contains("Self-hosted tokens this month   90"),
                "{text}"
            );
            assert!(text.contains("31%"));
            assert_eq!(text.to_lowercase().matches("antigravity").count(), 1);
        });
    }

    #[test]
    fn idle_footer_and_help_fit_eighty_by_thirty() {
        in_english(|| {
            let state = AppState::new(std::path::PathBuf::new());
            let mut terminal = Terminal::new(TestBackend::new(80, 30)).unwrap();
            for help in [false, true] {
                terminal
                    .draw(|frame| {
                        if help {
                            super::render_help_popup(frame, frame.area())
                        } else {
                            render_footer(frame, frame.area(), &state, false)
                        }
                    })
                    .unwrap();
                let text: String = terminal
                    .backend()
                    .buffer()
                    .content()
                    .iter()
                    .map(|cell| cell.symbol())
                    .collect();
                assert!(
                    text.contains(if help { "q / esc" } else { "? help  q quit" }),
                    "{text}"
                );
            }
        });
    }

    #[test]
    fn action_errors_fit_in_the_footer_even_during_a_refresh() {
        let mut state = AppState::new(std::path::PathBuf::new());
        let message = "no usable launcher for Claude";
        state.status_message = Some(message.into());
        for width in [60, 110, 160] {
            let mut terminal = Terminal::new(TestBackend::new(width, 1)).unwrap();
            terminal
                .draw(|frame| render_footer(frame, frame.area(), &state, true))
                .unwrap();
            let text: String = terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            assert!(text.contains(message), "{text}");
        }
    }

    #[test]
    fn the_footer_offers_remuda_only_while_it_serves() {
        use ratatui::{Terminal, backend::TestBackend};
        let footer = |serving: bool| {
            let mut state = super::AppState::new(std::path::PathBuf::new());
            state.remuda_serving = serving;
            let mut terminal = Terminal::new(TestBackend::new(160, 1)).expect("terminal");
            terminal
                .draw(|frame| super::render_footer(frame, frame.area(), &state, false))
                .expect("draw");
            terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
        };
        assert!(footer(true).contains("m remuda"), "{}", footer(true));
        assert!(!footer(false).contains("remuda"), "{}", footer(false));
    }

    /// Several credentials draw more than a terminal has lines for, and one
    /// uncapped section can be taller than the pane on its own. The pane is a
    /// window on the whole panel, clamped to its ends.
    #[test]
    fn a_panel_taller_than_the_pane_scrolls_by_line_and_says_what_is_hidden() {
        in_english(a_panel_taller_than_the_pane_scrolls_by_line_and_says_what_is_hidden_body);
    }

    fn a_panel_taller_than_the_pane_scrolls_by_line_and_says_what_is_hidden_body() {
        let window = scroll_window(40, 10, 0);
        assert_eq!((window.above, window.below), (0, 30));
        let window = scroll_window(40, 10, 99);
        assert_eq!((window.offset, window.below), (30, 0), "clamped to the end");
        assert_eq!(scroll_window(8, 10, 5).hint(), None);
        assert_eq!(
            scroll_window(40, 10, 3).hint().as_deref(),
            Some(" ↑ 3 · ↓ 27 · J/K scroll ")
        );

        let row = provider_with_sync_note();
        let out = screen(|frame| {
            let mut state = AppState::new(std::path::PathBuf::new());
            state.rows = vec![row.clone()];
            state.detail_offset = 2;
            render_detail(frame, Rect::new(0, 0, 110, 10), &mut state);
        });
        assert!(out.contains("J/K scroll"), "{out}");
        assert!(
            !out.contains("LIMITS"),
            "the lines above the offset are off screen:\n{out}"
        );
        assert!(out.contains("COST"), "{out}");
    }

    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn screen(draw: impl FnOnce(&mut Frame)) -> String {
        let mut terminal = Terminal::new(TestBackend::new(110, 20)).expect("terminal");
        terminal.draw(draw).expect("draw");
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect()
    }

    #[test]
    fn the_panel_keeps_usable_rows_beside_sanitized_errors() {
        in_english(|| {
            let mut state = AppState::new("snapshot.json".into());
            state.last_error = Some("Cannot read snapshot".into());
            let empty = screen(|frame| draw(frame, &mut state, false));
            assert!(empty.contains("Cannot read snapshot"));

            state.last_error = None;
            state.errors.push(tokengauge_core::ProviderFetchError {
                provider: "codex".into(),
                message: "Unavailable".into(),
                raw: "internal details".into(),
                credential: None,
                active: false,
                account_digest: None,
            });
            let failed = screen(|frame| draw(frame, &mut state, false));
            assert!(failed.contains("Errors only - no usable provider data"));
            assert!(failed.contains("Codex: Unavailable"));
            assert!(!failed.contains("internal details"));

            state.rows.push(provider_with_sync_note());
            let partial = screen(|frame| draw(frame, &mut state, true));
            assert!(partial.contains(" 1 provider "));
            assert!(partial.contains("claude  31%"));
            assert!(partial.contains("Codex: Unavailable"));
            assert!(partial.contains("Full details: snapshot.json"));
            assert!(!partial.contains("internal details"));
            assert!(!partial.contains("Errors only"));
        });
    }

    #[test]
    fn overview_keeps_a_pending_reset_visible_at_eighty_columns() {
        in_english(|| {
            let mut state = AppState::new(std::path::PathBuf::new());
            let mut row = provider_with_sync_note();
            row.session_used = Some(40);
            row.session_reset = "15m (awaiting confirmation)".into();
            state.rows.push(row);
            let mut terminal = Terminal::new(TestBackend::new(80, 8)).unwrap();
            terminal
                .draw(|frame| render_overview(frame, frame.area(), &state))
                .unwrap();
            let text: String = terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            assert!(text.contains("15m (awaiting confirmation)"), "{text}");
            assert!(text.contains('█'));
        });
    }

    #[test]
    fn overview_needs_two_providers_and_gives_way_to_detail() {
        in_english(|| {
            let mut state = AppState::new(std::path::PathBuf::new());
            state.panel.overview = true;
            state.rows.push(provider_with_sync_note());
            state.rows[0].plan_label = Some("first plan".into());
            let single = screen(|frame| render_body(frame, frame.area(), &mut state));
            assert!(single.contains("Providers"));
            assert!(!single.contains("Overview"));

            let mut other = provider_with_sync_note();
            other.provider = "codex".into();
            other.plan_label = Some("second plan".into());
            other.session_used = Some(74);
            state.rows.push(other);
            state.active_tab = 1;
            let overview = screen(|frame| render_body(frame, frame.area(), &mut state));
            assert!(overview.contains("Overview"));
            assert!(overview.contains("first plan"));
            assert!(overview.contains("second plan"));
            assert!(!overview.contains("Providers"));

            state.panel.overview = false;
            let detail = screen(|frame| render_body(frame, frame.area(), &mut state));
            assert!(detail.contains("Providers"));
            assert!(detail.contains("codex  74%"));
            assert!(detail.contains("second plan"));
            assert!(!detail.contains("first plan"));
            assert!(!detail.contains("Overview"));
            let active = screen(|frame| render_detail(frame, frame.area(), &mut state));
            assert!(active.contains("74%"), "{active}");
            assert!(!active.contains("31%"));

            state.active_tab = 0;
            let first = screen(|frame| render_detail(frame, frame.area(), &mut state));
            assert!(first.contains("31%"), "{first}");
            assert!(!first.contains("74%"));
        });
    }

    #[test]
    fn the_initial_provider_finds_its_row_by_label() {
        let mut state = AppState::new(std::path::PathBuf::new());
        let mut opencode = provider_with_sync_note();
        opencode.provider = "opencode Go".into();
        state.rows = vec![provider_with_sync_note(), opencode];
        state.initial_provider = Some("opencode".into());
        state.select_initial_provider();
        assert_eq!(state.active_tab, 1);
    }

    fn provider_with_sync_note() -> ProviderRow {
        let cost: tokengauge_core::CostInfo = serde_json::from_value(serde_json::json!({
            "today_usd": 1.0,
            "today_tokens": 10,
            "monthly_usd": 9.0,
            "monthly_tokens": 90,
            "weekly_history": [
                {"date": "2026-08-24", "usd": 2.0, "tokens": 400},
                {"date": "2026-08-25", "usd": 5.0, "tokens": 900},
                {"date": "2026-08-26", "usd": 1.0, "tokens": 200},
            ],
            "monthly_models": [
                {"model": "claude-sonnet-4-5", "usd": 7.0, "tokens": 70},
                {"model": "claude-haiku-4-5", "usd": 2.0, "tokens": 20},
            ],
            "sync_note": {
                "devices": 2,
                "tone": "critical",
                "headline": "error",
                "detail": "bucket unreachable",
            },
            "by_device": [
                {"deviceId": "aaaa", "label": "desktop", "tokens": 1200000, "usd": 4.10,
                 "isLocal": true, "partial": false, "updatedAtMs": 0},
                {"deviceId": "bbbb", "label": "laptop", "tokens": 600000, "usd": 2.00,
                 "isLocal": false, "partial": false, "updatedAtMs": 0},
            ],
        }))
        .expect("cost");
        ProviderRow {
            stale_reason: None,
            provider: "claude".into(),
            session_used: Some(31),
            session_window_minutes: None,
            session_reset: "in 2h".into(),
            session_pace: None,
            weekly_used: None,
            weekly_window_minutes: None,
            weekly_reset: "—".into(),
            weekly_pace: None,
            tertiary_used: None,
            tertiary_reset: "—".into(),
            credits: None,
            credit_limit: None,
            credit_unit: tokengauge_core::CreditUnit::Usd,
            source: "oauth".into(),
            updated: "now".into(),
            updated_iso: None,
            plan_label: None,
            extra_windows: Vec::new(),
            cost: Some(cost),
            stale: false,
            credential: None,
            credentials: Vec::new(),
            session_resets_at: None,
            weekly_resets_at: None,
            tertiary_resets_at: None,
            banked_resets: None,
        }
    }

    #[test]
    fn token_tab_replaces_only_the_breakdown() {
        in_english(|| {
            let row = provider_with_sync_note();
            let mut spec = panel_spec(&row, &Default::default());
            select_token_tab(&mut spec, "tokens_by_device");
            assert!(spec.iter().any(|section| section.id == "cost"));
            let mut breakdowns = spec
                .iter()
                .filter(|section| section.id.starts_with("tokens_by_"));
            let selected = breakdowns.next().unwrap();
            assert_eq!(selected.id, "tokens_by_device");
            assert!(selected.title.contains("[Device]"));
            assert!(breakdowns.next().is_none());
        });
    }

    fn section(row: &ProviderRow, id: &str) -> Section {
        panel_spec(row, &Default::default())
            .into_iter()
            .find(|s| s.id == id)
            .unwrap_or_else(|| panic!("no `{id}` section"))
    }

    /// Sync configured but failing under-reports every figure in this section,
    /// so the provider view has to say so - not only the sync screen.
    #[test]
    fn the_cost_section_carries_the_sync_health_note() {
        in_english(the_cost_section_carries_the_sync_health_note_body);
    }

    fn the_cost_section_carries_the_sync_health_note_body() {
        let row = provider_with_sync_note();
        let cost = section(&row, "cost");
        let out = screen(|frame| render_rows(frame, frame.area(), &cost));
        assert!(out.contains("Sync"), "{out}");
        assert!(out.contains("2 devices"), "{out}");
        assert!(out.contains("error"), "{out}");
        assert!(out.contains("bucket unreachable"), "{out}");
    }

    /// A wrapped title or note takes the lines it wraps to, counted the way
    /// `Paragraph` wraps them, so the last word is drawn and the rows under it
    /// keep their place.
    #[test]
    fn a_wrapped_title_and_note_keep_every_line_in_a_narrow_pane() {
        in_english(a_wrapped_title_and_note_keep_every_line_in_a_narrow_pane_body);
    }

    fn a_wrapped_title_and_note_keep_every_line_in_a_narrow_pane_body() {
        let mut cost = section(&provider_with_sync_note(), "cost");
        cost.title = "work · Claude Team · active · not in total".into();
        cost.note = Some("2 resets banked, expires in 1h 30m".into());
        let last_label = cost.rows.last().expect("a row").label.clone();
        for width in [14u16, 20, 30] {
            let height = section_height(&cost, width);
            let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
            terminal
                .draw(|frame| render_sections(frame, frame.area(), std::slice::from_ref(&cost)))
                .expect("draw");
            let buffer = terminal.backend().buffer();
            let lines: Vec<String> = (0..height)
                .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
                .collect();
            let out = lines.join("\n");
            assert!(
                out.contains("30m"),
                "the note's last word is clipped at {width}:\n{out}"
            );
            assert!(
                out.contains("total"),
                "the title's last word is clipped at {width}:\n{out}"
            );
            assert!(
                out.contains(&last_label[..last_label.len().min(6)]),
                "the last row is pushed off at {width}:\n{out}"
            );
        }
    }

    /// A model list is trimmed to six because its tail is sub-1% noise. The
    /// device list is not: it answers "where did this total come from", and a
    /// machine dropped off the bottom makes the rows stop adding up to the
    /// figure above them.
    #[test]
    fn a_large_fleet_is_not_trimmed_to_the_bars_cap() {
        let mut row = provider_with_sync_note();
        let cost = row.cost.as_mut().expect("cost");
        let one = cost.by_device[0].clone();
        cost.by_device = (0..9)
            .map(|n| tokengauge_core::sync::DeviceCost {
                device_id: format!("d{n}"),
                label: format!("machine-{n}"),
                ..one.clone()
            })
            .collect();

        let devices = section(&row, "tokens_by_device");
        assert_eq!(devices.rows.len(), 9);
        assert_eq!(
            section_rows(&devices).len(),
            9,
            "a nine-machine fleet lost machines to the six-row cap"
        );
        // The cap still applies to the section it was meant for.
        let models = section(&row, "tokens_by_model");
        assert!(section_rows(&models).len() <= BARS_ROW_CAP);
    }

    #[test]
    fn device_totals_keep_their_coverage_in_narrow_panes() {
        in_english(|| {
            let mut row = provider_with_sync_note();
            let desktop = &mut row.cost.as_mut().unwrap().by_device[0];
            desktop.tokens = 900_000_000;
            desktop.cache_read_tokens = Some(880_000_000);
            desktop.usd = 48.0;
            desktop.partial = true;
            let devices = section(&row, "tokens_by_device");
            for width in [40, 80] {
                let height = section_height(&devices, width);
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                terminal
                    .draw(|frame| {
                        render_sections(frame, frame.area(), std::slice::from_ref(&devices))
                    })
                    .unwrap();
                let buffer = terminal.backend().buffer();
                let lines: Vec<String> = (0..height)
                    .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
                    .collect();
                for text in [
                    "desktop",
                    "900.0M / 20.0M",
                    "$48.00 · partial",
                    "laptop",
                    &devices.rows[1].suffix,
                ] {
                    assert!(
                        lines.iter().any(|line| line.contains(text)),
                        "missing {text}: {lines:?}"
                    );
                }
                assert_eq!(
                    lines
                        .iter()
                        .any(|l| l.contains("desktop") && l.contains("partial")),
                    width == 80
                );
            }
        });
    }

    #[test]
    fn a_merged_total_is_shown_broken_down_by_machine() {
        let row = provider_with_sync_note();
        let devices = section(&row, "tokens_by_device");
        let out = screen(|frame| render_bars(frame, frame.area(), &devices));
        assert!(out.contains("desktop"), "{out}");
        assert!(out.contains("laptop"), "{out}");
    }

    /// The drift this frontend used to carry: its own copies of the pace and
    /// trend thresholds, its own labels, and its own money formatter. Reading
    /// the spec's strings is what keeps it from happening again.
    #[test]
    fn the_panel_content_is_the_specs_and_not_this_files() {
        in_english(the_panel_content_is_the_specs_and_not_this_files_body);
    }

    fn the_panel_content_is_the_specs_and_not_this_files_body() {
        let row = provider_with_sync_note();
        let cost = section(&row, "cost");
        let out = screen(|frame| render_rows(frame, frame.area(), &cost));
        for label in ["Today", "This month"] {
            assert!(out.contains(label), "missing `{label}`:\n{out}");
        }
        assert!(!out.contains("Month "), "the old TUI-only heading survived");
    }

    /// Every kind the spec can hand over has a shape here. A new kind added to
    /// the core stops compiling this match rather than silently drawing blank.
    #[test]
    fn every_section_kind_has_a_height_and_a_renderer() {
        let row = provider_with_sync_note();
        for section in panel_spec(&row, &Default::default()) {
            assert!(
                section_height(&section, 80) > 0,
                "{} reserves no lines",
                section.id
            );
            let out = screen(|frame| render_section(frame, frame.area(), &section));
            assert!(
                out.trim()
                    .contains(section.title.split(' ').next().unwrap_or(&section.title)),
                "{} drew no title:\n{out}",
                section.id
            );
        }
    }

    #[test]
    fn a_meter_paints_its_pace_badge_in_the_specs_tone() {
        let row = provider_with_sync_note();
        let limits = section(&row, "limits");
        assert_eq!(limits.kind, SectionKind::Meters);
        let out = screen(|frame| render_meters(frame, frame.area(), &limits));
        assert!(out.contains("31%"), "{out}");
        // Dropped rows stay dropped: a window the provider does not report has
        // no meter, rather than a permanently empty one.
        assert!(!out.contains("n/a"), "{out}");
    }
}
