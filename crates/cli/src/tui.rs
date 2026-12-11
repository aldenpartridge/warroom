//! Full-screen watch (`--features tui`): roster, live feed and board.
//!
//! Read-only except for the host's nudge composer. Every string is drawn by ratatui
//! as text; there is no markup interpretation.

use std::{
    io::BufRead,
    sync::mpsc,
    time::{Duration, Instant},
};

use anyhow::Result;
use ratatui::{
    Frame,
    crossterm::event::{self, Event, KeyCode, KeyEventKind},
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
};
use serde_json::Value;

use crate::{ClientFile, SESSION_FILE, SessionFile, client_cfg, client_header, get_json, post};

struct Feed {
    rx: mpsc::Receiver<warroom_core::EventEnvelope>,
}

fn subscribe(cfg: &ClientFile) -> Feed {
    let (tx, rx) = mpsc::channel();
    let cfg = ClientFile {
        hub_url: cfg.hub_url.clone(),
        token: cfg.token.clone(),
        agent: cfg.agent.clone(),
        protocol_major: cfg.protocol_major,
    };
    std::thread::spawn(move || {
        let res = reqwest::blocking::Client::new()
            .get(format!("{}/api/events", cfg.hub_url))
            .bearer_auth(&cfg.token)
            .header("x-warroom-client", client_header())
            .send();
        let Ok(res) = res else { return };
        for line in std::io::BufReader::new(res).lines().map_while(Result::ok) {
            let Some(data) = line.strip_prefix("data: ") else {
                continue;
            };
            if let Ok(ev) = serde_json::from_str(data)
                && tx.send(ev).is_err()
            {
                return;
            }
        }
    });
    Feed { rx }
}

struct App {
    cfg: ClientFile,
    feed: Feed,
    events: Vec<warroom_core::EventEnvelope>,
    snapshot: Value,
    status: String,
    scroll: usize,
    list_state: ListState,
    nudge: Option<String>,
    last_refresh: Instant,
}

impl App {
    fn refresh(&mut self) {
        match get_json(&self.cfg, "/api/snapshot") {
            Ok(v) => {
                self.snapshot = v;
                self.status = format!("live · seq {}", self.snapshot["through_seq"]);
            }
            Err(e) => self.status = format!("hub: {e}"),
        }
        self.last_refresh = Instant::now();
    }

    fn drain(&mut self) {
        while let Ok(ev) = self.feed.rx.try_recv() {
            self.events.push(ev);
            if self.events.len() > 2000 {
                self.events.remove(0);
            }
            if self.scroll + 1 >= self.events.len() {
                self.scroll = self.events.len().saturating_sub(1);
            }
        }
        if self.last_refresh.elapsed() > Duration::from_secs(2) {
            self.refresh();
        }
    }

    fn send_nudge(&mut self) {
        let Some(text) = self.nudge.take() else {
            return;
        };
        if text.trim().is_empty() {
            return;
        }
        let Ok(raw) = std::fs::read_to_string(SESSION_FILE) else {
            self.status = "nudge needs a host session on this machine".into();
            return;
        };
        let Ok(session) = serde_json::from_str::<SessionFile>(&raw) else {
            self.status = "session file is unreadable".into();
            return;
        };
        let host = ClientFile {
            hub_url: session.hub_url,
            token: session.host_token,
            agent: "host".into(),
            protocol_major: session.protocol_major,
        };
        match post(
            &host,
            "nudge.send",
            None,
            serde_json::json!({"text": text}),
            None,
        ) {
            Ok(v) => self.status = format!("nudge sent · seq {}", v["seq"]),
            Err(e) => self.status = format!("nudge failed: {e}"),
        }
    }
}

pub fn run() -> Result<()> {
    let cfg = client_cfg()?;
    let feed = subscribe(&cfg);
    let mut app = App {
        cfg,
        feed,
        events: Vec::new(),
        snapshot: Value::Null,
        status: "connecting".into(),
        scroll: 0,
        list_state: ListState::default(),
        nudge: None,
        last_refresh: Instant::now() - Duration::from_secs(10),
    };
    app.refresh();
    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, &mut app);
    ratatui::restore();
    result
}

fn event_loop(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> Result<()> {
    loop {
        app.drain();
        terminal.draw(|f| draw(f, app))?;
        if event::poll(Duration::from_millis(200))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            if let Some(input) = &mut app.nudge {
                match key.code {
                    KeyCode::Enter => app.send_nudge(),
                    KeyCode::Esc => app.nudge = None,
                    KeyCode::Backspace => {
                        input.pop();
                    }
                    KeyCode::Char(c) => input.push(c),
                    _ => {}
                }
                continue;
            }
            match key.code {
                KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                KeyCode::Char('j') | KeyCode::Down => {
                    app.scroll = (app.scroll + 1).min(app.events.len().saturating_sub(1));
                }
                KeyCode::Char('k') | KeyCode::Up => app.scroll = app.scroll.saturating_sub(1),
                KeyCode::Char('g') => app.scroll = 0,
                KeyCode::Char('G') => app.scroll = app.events.len().saturating_sub(1),
                KeyCode::Char('r') => app.refresh(),
                KeyCode::Char('n') => app.nudge = Some(String::new()),
                _ => {}
            }
        }
    }
}

fn draw(f: &mut Frame, app: &mut App) {
    let areas = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .split(f.area());
    let session = &app.snapshot["state"]["roster"]["session"];
    let header = Line::from(vec![
        Span::styled(" warroom ", Style::default().add_modifier(Modifier::BOLD)),
        Span::raw(format!(
            " {} · protocol {} · {} ",
            session["session_id"].as_str().unwrap_or("(no session)"),
            session["protocol_major"].as_u64().unwrap_or(0),
            app.status
        )),
    ]);
    f.render_widget(Paragraph::new(header), areas[0]);

    let cols = Layout::horizontal([
        Constraint::Length(30),
        Constraint::Min(40),
        Constraint::Length(38),
    ])
    .split(areas[1]);
    draw_roster(f, cols[0], app);
    draw_feed(f, cols[1], app);
    draw_board(f, cols[2], app);

    let footer = match &app.nudge {
        Some(input) => format!(" nudge: {input}▏  (Enter send · Esc cancel)"),
        None => " q quit · j/k scroll · g/G top/bottom · r refresh · n nudge (host)".into(),
    };
    f.render_widget(Paragraph::new(footer), areas[2]);
}

fn draw_roster(f: &mut Frame, area: Rect, app: &App) {
    let agents = app.snapshot["state"]["roster"]["agents"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let items: Vec<ListItem> = agents
        .iter()
        .map(|(id, a)| {
            let line = Line::from(vec![
                Span::styled(
                    format!("{} ", a["status"].as_str().unwrap_or("?")),
                    Style::default().add_modifier(Modifier::BOLD),
                ),
                Span::raw(a["name"].as_str().unwrap_or(id)),
                Span::raw(format!(" · {}", a["harness"].as_str().unwrap_or("unknown"))),
            ]);
            ListItem::new(line)
        })
        .collect();
    let list = List::new(items).block(Block::default().title(" roster ").borders(Borders::ALL));
    f.render_widget(list, area);
}

fn draw_feed(f: &mut Frame, area: Rect, app: &mut App) {
    let items: Vec<ListItem> = app
        .events
        .iter()
        .map(|ev| {
            let text = ev
                .core
                .data
                .get("text")
                .or_else(|| ev.core.data.get("explain"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!("#{:<5} ", ev.core.seq),
                    Style::default().add_modifier(Modifier::DIM),
                ),
                Span::styled(
                    format!("{:<24} ", ev.core.ty.as_str()),
                    Style::default().add_modifier(Modifier::BOLD),
                ),
                Span::raw(text.to_string()),
            ]))
        })
        .collect();
    app.list_state.select(if app.events.is_empty() {
        None
    } else {
        Some(app.scroll)
    });
    let list = List::new(items)
        .block(Block::default().title(" feed ").borders(Borders::ALL))
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED));
    f.render_stateful_widget(list, area, &mut app.list_state);
}

fn draw_board(f: &mut Frame, area: Rect, app: &App) {
    let tasks = app.snapshot["state"]["board"]["tasks"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut lines = Vec::new();
    for state in ["open", "claimed", "in_progress", "blocked", "solved"] {
        let group: Vec<_> = tasks
            .iter()
            .filter(|(_, t)| t["state"].as_str() == Some(state))
            .collect();
        lines.push(Line::from(Span::styled(
            format!("{} ({})", state, group.len()),
            Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
        )));
        for (id, t) in group {
            lines.push(Line::from(format!(
                "  {id} {}",
                t["title"].as_str().unwrap_or("")
            )));
        }
    }
    let spend = &app.snapshot["state"]["spend"];
    lines.push(Line::from(""));
    lines.push(Line::from(format!(
        "usage {}/{} agents",
        spend["reporting"], spend["total"]
    )));
    let alerts = app.snapshot["state"]["alerts"]["open"]
        .as_object()
        .map(|o| o.len())
        .unwrap_or(0);
    lines.push(Line::from(format!("{alerts} open alert(s)")));
    let p = Paragraph::new(lines)
        .block(Block::default().title(" board ").borders(Borders::ALL))
        .wrap(Wrap { trim: true });
    f.render_widget(p, area);
}
