// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2025 Jonathan D.A. Jewell
//! Interactive TUI view for exploring the ecosystem graph

use super::load_graph;
use crate::graph::EcosystemGraph;
use crate::types::{AspectAnnotation, Edge, Group, Repo};
use anyhow::Result;
use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Tabs},
    Frame, Terminal,
};
use std::borrow::Cow;
use std::io;

/// Tab selection
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Repos,
    Edges,
    Groups,
    Aspects,
}

impl Tab {
    fn titles() -> Vec<&'static str> {
        vec!["Repos", "Edges", "Groups", "Aspects"]
    }

    fn index(self) -> usize {
        match self {
            Tab::Repos => 0,
            Tab::Edges => 1,
            Tab::Groups => 2,
            Tab::Aspects => 3,
        }
    }

    fn from_index(i: usize) -> Self {
        match i % 4 {
            0 => Tab::Repos,
            1 => Tab::Edges,
            2 => Tab::Groups,
            _ => Tab::Aspects,
        }
    }
}

/// Application state
struct App {
    graph: EcosystemGraph,
    current_tab: Tab,
    list_state: ListState,
    should_quit: bool,
}

impl App {
    fn new(graph: EcosystemGraph) -> Self {
        let mut list_state = ListState::default();
        list_state.select(Some(0));
        Self {
            graph,
            current_tab: Tab::Repos,
            list_state,
            should_quit: false,
        }
    }

    fn next_tab(&mut self) {
        self.current_tab = Tab::from_index(self.current_tab.index() + 1);
        self.list_state.select(Some(0));
    }

    fn prev_tab(&mut self) {
        self.current_tab = Tab::from_index(self.current_tab.index().wrapping_sub(1).min(3));
        self.list_state.select(Some(0));
    }

    fn next_item(&mut self) {
        let len = self.current_list_len();
        if len == 0 {
            return;
        }
        let i = match self.list_state.selected() {
            Some(i) => (i + 1) % len,
            None => 0,
        };
        self.list_state.select(Some(i));
    }

    fn prev_item(&mut self) {
        let len = self.current_list_len();
        if len == 0 {
            return;
        }
        let i = match self.list_state.selected() {
            Some(i) => (i + len - 1) % len,
            None => 0,
        };
        self.list_state.select(Some(i));
    }

    fn current_list_len(&self) -> usize {
        match self.current_tab {
            Tab::Repos => self.graph.store.repos.len(),
            Tab::Edges => self.graph.store.edges.len(),
            Tab::Groups => self.graph.store.groups.len(),
            Tab::Aspects => self.graph.aspects.annotations.len(),
        }
    }
}

/// Launch the interactive TUI viewer
///
/// # Errors
/// Returns an error if the graph cannot be loaded, the aspect is unknown or the
/// terminal cannot be set up.
pub fn run(aspect: Option<&str>) -> Result<()> {
    let (_, mut graph) = load_graph()?;
    if let Some(aspect) = aspect {
        graph = graph.filter_by_aspect(aspect)?;
    }

    if graph.store.repos.is_empty() {
        println!("No repositories in graph. Run 'reposystem scan' first.");
        return Ok(());
    }

    // Setup terminal
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    // Create app and run
    let mut app = App::new(graph);
    let res = run_app(&mut terminal, &mut app);

    // Restore terminal
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;

    if let Err(err) = res {
        eprintln!("Error: {err:?}");
    }

    Ok(())
}

fn run_app<B: ratatui::backend::Backend>(
    terminal: &mut Terminal<B>,
    app: &mut App,
) -> io::Result<()> {
    loop {
        terminal
            .draw(|f| ui(f, app))
            .map_err(|e| io::Error::other(format!("{e}")))?;

        if let Event::Key(key) = event::read()? {
            if key.kind == KeyEventKind::Press {
                match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => app.should_quit = true,
                    KeyCode::Tab | KeyCode::Right => app.next_tab(),
                    KeyCode::BackTab | KeyCode::Left => app.prev_tab(),
                    KeyCode::Down | KeyCode::Char('j') => app.next_item(),
                    KeyCode::Up | KeyCode::Char('k') => app.prev_item(),
                    _ => {}
                }
            }
        }

        if app.should_quit {
            return Ok(());
        }
    }
}

fn ui(f: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Tabs
            Constraint::Min(0),    // Content
            Constraint::Length(3), // Help
        ])
        .split(f.area());

    // Tabs
    let titles: Vec<Line> = Tab::titles()
        .iter()
        .map(|t| Line::from(Span::styled(*t, Style::default().fg(Color::White))))
        .collect();
    let tabs = Tabs::new(titles)
        .block(Block::default().borders(Borders::ALL).title("Reposystem"))
        .select(app.current_tab.index())
        .style(Style::default().fg(Color::White))
        .highlight_style(
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        );
    f.render_widget(tabs, chunks[0]);

    // Content
    let content_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(40), Constraint::Percentage(60)])
        .split(chunks[1]);

    render_list(f, app, content_chunks[0]);
    render_detail(f, app, content_chunks[1]);

    // Help
    let help = Paragraph::new(Line::from(vec![
        Span::styled("←/→", Style::default().fg(Color::Yellow)),
        Span::raw(" tabs  "),
        Span::styled("↑/↓", Style::default().fg(Color::Yellow)),
        Span::raw(" navigate  "),
        Span::styled("q", Style::default().fg(Color::Yellow)),
        Span::raw(" quit"),
    ]))
    .block(Block::default().borders(Borders::ALL));
    f.render_widget(help, chunks[2]);
}

fn render_list(f: &mut Frame, app: &App, area: Rect) {
    let items: Vec<ListItem> = match app.current_tab {
        Tab::Repos => app
            .graph
            .store
            .repos
            .iter()
            .map(|r| {
                ListItem::new(Line::from(vec![Span::styled(
                    &r.name,
                    Style::default().fg(Color::Cyan),
                )]))
            })
            .collect(),
        Tab::Edges => app
            .graph
            .store
            .edges
            .iter()
            .map(|e| {
                let from = app.graph.repo_name(&e.from);
                let to = app.graph.repo_name(&e.to);
                ListItem::new(Line::from(vec![
                    Span::styled(from, Style::default().fg(Color::Cyan)),
                    Span::raw(" → "),
                    Span::styled(to, Style::default().fg(Color::Green)),
                ]))
            })
            .collect(),
        Tab::Groups => app
            .graph
            .store
            .groups
            .iter()
            .map(|g| {
                ListItem::new(Line::from(vec![
                    Span::styled(&g.name, Style::default().fg(Color::Magenta)),
                    Span::raw(format!(" ({} members)", g.members.len())),
                ]))
            })
            .collect(),
        Tab::Aspects => app
            .graph
            .aspects
            .annotations
            .iter()
            .map(|a| {
                let target = app.graph.repo_name(&a.target);
                let aspect = a.aspect_id.replace("aspect:", "");
                ListItem::new(Line::from(vec![
                    Span::styled(target, Style::default().fg(Color::Cyan)),
                    Span::raw(" - "),
                    Span::styled(aspect, Style::default().fg(Color::Yellow)),
                ]))
            })
            .collect(),
    };

    let title = match app.current_tab {
        Tab::Repos => format!("Repositories ({})", app.graph.store.repos.len()),
        Tab::Edges => format!("Edges ({})", app.graph.store.edges.len()),
        Tab::Groups => format!("Groups ({})", app.graph.store.groups.len()),
        Tab::Aspects => format!("Annotations ({})", app.graph.aspects.annotations.len()),
    };

    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).title(title))
        .highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");

    f.render_stateful_widget(list, area, &mut app.list_state.clone());
}

fn render_detail(f: &mut Frame, app: &App, area: Rect) {
    let selected = app.list_state.selected().unwrap_or(0);
    let graph = &app.graph;

    let (lines, missing) = match app.current_tab {
        Tab::Repos => (
            graph.store.repos.get(selected).map(repo_detail),
            "No repository selected",
        ),
        Tab::Edges => {
            let edge = graph.store.edges.get(selected);
            (edge.map(|e| edge_detail(graph, e)), "No edge selected")
        }
        Tab::Groups => {
            let group = graph.store.groups.get(selected);
            (group.map(|g| group_detail(graph, g)), "No group selected")
        }
        Tab::Aspects => {
            let annotation = graph.aspects.annotations.get(selected);
            (
                annotation.map(|a| annotation_detail(graph, a)),
                "No annotation selected",
            )
        }
    };
    let lines = lines.unwrap_or_else(|| vec![Line::from(missing)]);

    let detail =
        Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title("Details"));
    f.render_widget(detail, area);
}

/// A line with a highlighted label in front of its value
fn field<'a>(label: &'a str, value: impl Into<Cow<'a, str>>) -> Line<'a> {
    Line::from(vec![
        Span::styled(label, Style::default().fg(Color::Yellow)),
        Span::raw(value),
    ])
}

fn repo_detail(repo: &Repo) -> Vec<Line<'_>> {
    let tags = if repo.tags.is_empty() {
        "(none)".to_string()
    } else {
        repo.tags.join(", ")
    };
    vec![
        field("Name: ", &repo.name),
        field("ID: ", &repo.id),
        field("Forge: ", format!("{:?}", repo.forge)),
        field("Owner: ", &repo.owner),
        field("Branch: ", &repo.default_branch),
        field("Visibility: ", format!("{:?}", repo.visibility)),
        Line::from(""),
        field("Tags: ", tags),
    ]
}

fn edge_detail<'a>(graph: &'a EcosystemGraph, edge: &'a Edge) -> Vec<Line<'a>> {
    vec![
        field("From: ", graph.repo_name(&edge.from)),
        field("To: ", graph.repo_name(&edge.to)),
        field("Relation: ", format!("{:?}", edge.rel)),
        field("Channel: ", format!("{:?}", edge.channel)),
        field("Label: ", edge.label.as_deref().unwrap_or("(none)")),
        field("ID: ", &edge.id),
    ]
}

fn group_detail<'a>(graph: &'a EcosystemGraph, group: &'a Group) -> Vec<Line<'a>> {
    let mut lines = vec![
        field("Name: ", &group.name),
        field("ID: ", &group.id),
        Line::from(""),
        Line::from(Span::styled(
            format!("Members ({}):", group.members.len()),
            Style::default().fg(Color::Yellow),
        )),
    ];
    for member in &group.members {
        lines.push(Line::from(format!("  - {}", graph.repo_name(member))));
    }
    lines
}

fn annotation_detail<'a>(
    graph: &'a EcosystemGraph,
    annotation: &'a AspectAnnotation,
) -> Vec<Line<'a>> {
    vec![
        field("Target: ", graph.repo_name(&annotation.target)),
        field("Aspect: ", graph.aspect_name(&annotation.aspect_id)),
        field("Weight: ", format!("{}/3", annotation.weight)),
        field("Polarity: ", format!("{:?}", annotation.polarity)),
        Line::from(""),
        field("Reason: ", &annotation.reason),
    ]
}
