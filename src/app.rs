use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Borders, Gauge, Paragraph},
    Frame,
};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Phase {
    Listing,
    Counting,
    Idle,
}

pub struct AppState {
    pub bucket: String,
    pub prefix: String,
    pub current_cycle: u64,
    pub phase: Phase,
    pub total_files_found: u64,
    pub files_processed: u64,
    pub files_remaining: u64,
    pub rows_found: u64,
    pub error_count: u64,
    pub cycle_start: Instant,
    pub idle_start: Instant,
    pub is_incremental: bool,
    pub cached_rows: u64,
    pub cached_files: u64,
}

impl AppState {
    pub fn new(bucket: String, prefix: String) -> Self {
        Self {
            bucket,
            prefix,
            current_cycle: 0,
            phase: Phase::Idle,
            total_files_found: 0,
            files_processed: 0,
            files_remaining: 0,
            rows_found: 0,
            error_count: 0,
            cycle_start: Instant::now(),
            idle_start: Instant::now(),
            is_incremental: false,
            cached_rows: 0,
            cached_files: 0,
        }
    }

    pub fn elapsed(&self) -> Duration {
        self.cycle_start.elapsed()
    }
}

pub struct DisplayData {
    pub bucket: String,
    pub prefix: String,
    pub current_cycle: u64,
    pub phase: Phase,
    pub total_files_found: u64,
    pub files_processed: u64,
    pub files_remaining: u64,
    pub rows_found: u64,
    pub error_count: u64,
    pub elapsed: Duration,
    pub idle_elapsed: Duration,
    pub is_incremental: bool,
    pub cached_rows: u64,
    pub cached_files: u64,
}

impl DisplayData {
    pub fn from_state(s: &AppState) -> Self {
        Self {
            bucket: s.bucket.clone(),
            prefix: s.prefix.clone(),
            current_cycle: s.current_cycle,
            phase: s.phase,
            total_files_found: s.total_files_found,
            files_processed: s.files_processed,
            files_remaining: s.files_remaining,
            rows_found: s.rows_found,
            error_count: s.error_count,
            elapsed: s.elapsed(),
            idle_elapsed: s.idle_start.elapsed(),
            is_incremental: s.is_incremental,
            cached_rows: s.cached_rows,
            cached_files: s.cached_files,
        }
    }

    pub fn percent(&self) -> f64 {
        if self.total_files_found == 0 {
            return 0.0;
        }
        (self.files_processed as f64 / self.total_files_found as f64) * 100.0
    }

    pub fn rate(&self) -> f64 {
        if self.elapsed < Duration::from_millis(500) || self.files_processed == 0 {
            return 0.0;
        }
        self.files_processed as f64 / self.elapsed.as_secs_f64()
    }

    pub fn eta(&self) -> Option<Duration> {
        let rate = self.rate();
        if rate <= 0.0 || self.files_remaining == 0 {
            return None;
        }
        Some(Duration::from_secs_f64(self.files_remaining as f64 / rate))
    }
}

fn fmt_duration(d: Duration) -> String {
    let secs = d.as_secs();
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}h {m:02}m {s:02}s")
    } else if m > 0 {
        format!("{m}m {s:02}s")
    } else {
        format!("{s}s")
    }
}

fn fmt_number(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out.chars().rev().collect()
}

fn phase_color(phase: Phase) -> Color {
    match phase {
        Phase::Listing => Color::Cyan,
        Phase::Counting => Color::Green,
        Phase::Idle => Color::Blue,
    }
}

fn phase_label(phase: Phase) -> &'static str {
    match phase {
        Phase::Listing => "Listing",
        Phase::Counting => "Counting",
        Phase::Idle => "Idle",
    }
}

pub fn render(frame: &mut Frame, data: &DisplayData) {
    let area = frame.area();

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(1),
            Constraint::Length(6),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .split(area);

    render_header(frame, chunks[0], data);
    render_cycle_line(frame, chunks[1], data);
    render_stats(frame, chunks[2], data);
    render_footer(frame, chunks[3], data);
}

fn scan_mode_label(state: &DisplayData) -> &'static str {
    if state.is_incremental {
        "Incremental"
    } else {
        "Full scan"
    }
}

fn render_header(frame: &mut Frame, area: Rect, state: &DisplayData) {
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" polarsquery ")
        .title_alignment(ratatui::layout::Alignment::Center)
        .border_style(Style::default().fg(Color::Cyan));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let text = Line::from(vec![
        Span::styled("Bucket: ", Style::default().bold()),
        Span::raw(&state.bucket),
        Span::raw("  │  "),
        Span::styled("Prefix: ", Style::default().bold()),
        Span::raw(&state.prefix),
    ]);

    frame.render_widget(
        Paragraph::new(text).centered(),
        inner,
    );
}

fn render_cycle_line(frame: &mut Frame, area: Rect, state: &DisplayData) {
    let phase = state.phase;
    let label = phase_label(phase);
    let color = phase_color(phase);

    let elapsed = fmt_duration(state.elapsed);
    let phase_tag = format!(" [{label}] ");
    let mode_tag = format!(" [{}]", scan_mode_label(state));

    let line = Line::from(vec![
        Span::styled(
            format!("Cycle {} ", state.current_cycle),
            Style::default().bold(),
        ),
        Span::styled(mode_tag, Style::default().fg(Color::Magenta)),
        Span::styled(phase_tag, Style::default().fg(color).bold()),
        Span::raw("  Elapsed: "),
        Span::styled(elapsed, Style::default().fg(Color::Yellow)),
    ]);

    frame.render_widget(Paragraph::new(line), area);
}

fn render_stats(frame: &mut Frame, area: Rect, state: &DisplayData) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(inner);

    let total = state.total_files_found;
    let processed = state.files_processed;
    let pct = state.percent() / 100.0;

    let gauge_label = if state.is_incremental && state.cached_files > 0 {
        let grand = state.cached_files + total;
        format!(
            " +{} / +{} ({:.1}%)  │ cached: {}",
            fmt_number(processed),
            fmt_number(total),
            pct * 100.0,
            fmt_number(grand),
        )
    } else {
        format!(
            " {} / {} ({:.1}%)",
            fmt_number(processed),
            fmt_number(total),
            pct * 100.0
        )
    };

    let gauge = Gauge::default()
        .block(Block::default())
        .gauge_style(
            Style::default()
                .fg(match state.phase {
                    Phase::Listing => Color::Cyan,
                    Phase::Counting => Color::Green,
                    Phase::Idle => Color::Blue,
                })
                .bg(Color::DarkGray),
        )
        .ratio(pct.clamp(0.0, 1.0))
        .label(gauge_label);

    frame.render_widget(gauge, chunks[0]);

    let rate = state.rate();
    let rate_line = if state.is_incremental && state.cached_rows > 0 {
        let grand_total = state.cached_rows + state.rows_found;
        Line::from(vec![
            Span::styled("Cycle rows: ", Style::default().bold()),
            Span::raw(fmt_number(state.rows_found)),
            Span::raw("  │  "),
            Span::styled("Total: ", Style::default().bold()),
            Span::raw(fmt_number(grand_total)),
            Span::raw("  │  "),
            Span::styled("Rate: ", Style::default().bold()),
            Span::raw(format!("{:.0} files/s", rate)),
        ])
    } else {
        Line::from(vec![
            Span::styled("Rows: ", Style::default().bold()),
            Span::raw(fmt_number(state.rows_found)),
            Span::raw("  │  "),
            Span::styled("Rate: ", Style::default().bold()),
            Span::raw(format!("{:.0} files/s", rate)),
        ])
    };
    frame.render_widget(Paragraph::new(rate_line), chunks[1]);

    let eta_line = if let Some(eta) = state.eta() {
        Line::from(vec![
            Span::styled("ETA: ", Style::default().bold()),
            Span::raw(fmt_duration(eta)),
        ])
    } else {
        Line::from(vec![
            Span::styled("ETA: ", Style::default().bold()),
            Span::raw("--"),
        ])
    };
    frame.render_widget(Paragraph::new(eta_line), chunks[2]);

    let error_text = if state.error_count > 0 {
        Line::from(vec![
            Span::styled("Errors: ", Style::default().bold()),
            Span::styled(
                fmt_number(state.error_count),
                Style::default().fg(Color::Red),
            ),
        ])
    } else {
        Line::from(vec![
            Span::styled("Errors: ", Style::default().bold()),
            Span::raw("0"),
        ])
    };
    frame.render_widget(Paragraph::new(error_text), chunks[3]);
}

fn render_footer(frame: &mut Frame, area: Rect, state: &DisplayData) {
    let right_text = if state.phase == Phase::Idle {
        format!("{}{}", ' ', fmt_duration(state.idle_elapsed))
    } else {
        String::new()
    };

    let line = Line::from(vec![
        Span::raw("Press "),
        Span::styled("q", Style::default().bold()),
        Span::raw(" to quit"),
        Span::raw(right_text),
    ]);

    frame.render_widget(Paragraph::new(line), area);
}
