//! A dashboard that changes its layout with the terminal size, for recording `Resize`.
//!
//! Wide terminals show services, traffic, and events. Narrower ones drop the events, then the
//! traffic chart moves under the services, then columns go. Data is fixed so recordings match.

use std::io::{self, stdout};

use crossterm::event::{self, Event, KeyCode};
use crossterm::execute;
use crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Cell, Padding, Paragraph, Row, Sparkline, Table};
use ratatui::Frame;

const ACCENT: Color = Color::Cyan;
const DIM: Color = Color::DarkGray;

/// Name, healthy, requests per second, p95 latency in ms, and share of CPU.
const SERVICES: [(&str, bool, u32, u32, u16); 7] = [
    ("gateway", true, 1840, 42, 61),
    ("accounts", true, 612, 28, 34),
    ("search", false, 455, 310, 92),
    ("billing", true, 96, 71, 12),
    ("images", true, 730, 55, 48),
    ("mailer", true, 41, 19, 7),
    ("reports", true, 18, 88, 22),
];

const EVENTS: [(&str, &str, Color); 7] = [
    ("12:04", "search p95 over 300 ms", Color::Red),
    ("12:03", "images scaled to 6", Color::Green),
    ("11:58", "gateway deployed", ACCENT),
    ("11:51", "billing job finished", Color::Green),
    ("11:47", "accounts restarted", Color::Yellow),
    ("11:32", "search index rebuilt", Color::Green),
    ("11:20", "mailer deployed", ACCENT),
];

fn main() -> io::Result<()> {
    let mut terminal = ratatui::init();
    let result = loop {
        // A synchronized update keeps a half-drawn layout off the screen while resizing.
        execute!(stdout(), BeginSynchronizedUpdate)?;
        let drawn = terminal.draw(draw).map(|_| ());
        execute!(stdout(), EndSynchronizedUpdate)?;
        if let Err(error) = drawn {
            break Err(error);
        }
        match event::read() {
            Ok(Event::Key(key)) if key.code == KeyCode::Char('q') => break Ok(()),
            Ok(_) => {}
            Err(error) => break Err(error),
        }
    };
    ratatui::restore();
    result
}

fn draw(frame: &mut Frame) {
    let area = frame.area();
    let [header, body] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
    let layout = match area.width {
        90.. => "wide",
        62.. => "medium",
        _ => "narrow",
    };
    header_line(frame, header, layout);
    match layout {
        "wide" => {
            let [left, middle, right] = Layout::horizontal([
                Constraint::Length(38),
                Constraint::Min(0),
                Constraint::Length(32),
            ])
            .areas(body);
            services(frame, left);
            traffic(frame, middle);
            events(frame, right);
        }
        "medium" => {
            let [left, right] =
                Layout::horizontal([Constraint::Length(38), Constraint::Min(0)]).areas(body);
            services(frame, left);
            traffic(frame, right);
        }
        // Stacked: the chart goes first when there isn't room for both.
        _ if body.height >= 15 => {
            let [top, bottom] =
                Layout::vertical([Constraint::Length(10), Constraint::Min(0)]).areas(body);
            services(frame, top);
            traffic(frame, bottom);
        }
        _ => services(frame, body),
    }
}

fn header_line(frame: &mut Frame, area: Rect, layout: &str) {
    let size = format!("{} × {} ", frame.area().width, frame.area().height);
    let title = Line::from(vec![
        " ● ".fg(Color::Green),
        "Services".bold(),
        format!("  {layout}").fg(DIM),
    ]);
    frame.render_widget(title, area);
    frame.render_widget(Line::from(size.fg(ACCENT).bold()).right_aligned(), area);
}

fn panel(title: &str) -> Block<'_> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(DIM))
        .title(format!(" {title} ").fg(ACCENT))
        .padding(Padding::horizontal(1))
}

fn services(frame: &mut Frame, area: Rect) {
    // Drop the least useful columns first.
    let columns = match area.width {
        36.. => 4,
        27.. => 3,
        _ => 2,
    };
    let widths = [
        Constraint::Min(10),
        Constraint::Length(5),
        Constraint::Length(6),
        Constraint::Length(4),
    ];
    let right = |text: String| Cell::from(Line::from(text).right_aligned());
    let rows = SERVICES.map(|(name, healthy, requests, latency, cpu)| {
        let status = if healthy { Color::Green } else { Color::Red };
        let name = Line::from(vec![Span::from("● ").fg(status), Span::from(name)]);
        let cells = [
            Cell::from(name),
            right(requests.to_string()),
            right(format!("{latency}ms")),
            right(format!("{cpu}%")),
        ];
        let row = Row::new(cells.into_iter().take(columns));
        if healthy {
            row
        } else {
            row.add_modifier(Modifier::BOLD)
        }
    });
    let header = ["name", "req/s", "p95", "cpu"].into_iter().enumerate();
    let header = header.take(columns).map(|(index, name)| match index {
        0 => Cell::from(name),
        _ => right(name.to_string()),
    });
    let table = Table::new(rows, widths.into_iter().take(columns))
        .header(Row::new(header).fg(DIM))
        .block(panel("Services"));
    frame.render_widget(table, area);
}

fn traffic(frame: &mut Frame, area: Rect) {
    let block = panel("Requests per second");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let data: Vec<u64> = (0..inner.width)
        .map(|x| {
            let x = f64::from(x) / f64::from(inner.width.max(1)) * 12.0;
            (60.0 + 25.0 * x.sin() + 12.0 * (x * 2.7).cos()) as u64
        })
        .collect();
    let chart = Sparkline::default().data(data).max(100).fg(ACCENT);
    frame.render_widget(chart, inner);
}

fn events(frame: &mut Frame, area: Rect) {
    let lines: Vec<Line> = EVENTS
        .iter()
        .map(|(time, text, color)| Line::from(vec![format!("{time} ").fg(DIM), text.fg(*color)]))
        .collect();
    frame.render_widget(Paragraph::new(lines).block(panel("Events")), area);
}
