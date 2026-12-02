use ansi_to_tui::IntoText;
use crossterm::{
    ExecutableCommand,
    event::{self, Event, KeyCode},
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    layout::{Alignment, Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
};
use std::fs::OpenOptions;
use std::io::{self, BufRead, BufReader};
use std::os::unix::fs::MetadataExt;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use users::{get_group_by_gid, get_user_by_uid};

#[derive(Clone)]
enum EntryKind {
    Dir,
    File,
}

#[derive(Clone)]
struct Entry {
    name: String,
    kind: EntryKind,
    hidden: bool,
}

fn get_entries(path: &std::path::Path, show_hidden: bool) -> Vec<Entry> {
    let mut dirs = Vec::new();
    let mut files = Vec::new();

    dirs.push(Entry {
        name: "..".into(),
        kind: EntryKind::Dir,
        hidden: false,
    });
    dirs.push(Entry {
        name: ".".into(),
        kind: EntryKind::Dir,
        hidden: false,
    });

    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let hidden = name.starts_with('.');
            if hidden && !show_hidden {
                continue;
            }
            if p.is_dir() {
                dirs.push(Entry {
                    name,
                    kind: EntryKind::Dir,
                    hidden,
                });
            } else if p.is_file() {
                files.push(Entry {
                    name,
                    kind: EntryKind::File,
                    hidden,
                });
            }
        }
    }

    dirs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    files.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    let mut res = dirs;
    res.extend(files);
    res
}

fn style_for(e: &Entry) -> Style {
    if e.hidden {
        Style::default().fg(Color::Indexed(245))
    } else {
        match e.kind {
            EntryKind::Dir => Style::default().fg(Color::Indexed(75)),
            EntryKind::File => Style::default().fg(Color::Indexed(82)),
        }
    }
}

fn icon_for(entry: &Entry) -> &'static str {
    match entry.kind {
        EntryKind::Dir => "\u{f115}",
        EntryKind::File => "\u{f15b}",
    }
}

fn format_time(time: SystemTime) -> String {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| {
            let secs = d.as_secs();
            let days = secs / 86400;
            let secs_of_day = secs % 86400;
            let hours = secs_of_day / 3600;
            let minutes = (secs_of_day % 3600) / 60;
            let year = 1970 + (days / 365);
            let month = ((days % 365) / 30) + 1;
            let day = (days % 365) % 30 + 1;
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}",
                year, month, day, hours, minutes
            )
        })
        .unwrap_or_else(|| "?".into())
}

fn format_metadata(path: &std::path::Path) -> Vec<Line<'static>> {
    match std::fs::metadata(path) {
        Ok(meta) => {
            let size = meta.len();
            let size_str = if size < 1024 {
                format!("{} B", size)
            } else if size < 1024 * 1024 {
                format!("{:.1} KB", size as f64 / 1024.0)
            } else if size < 1024 * 1024 * 1024 {
                format!("{:.1} MB", size as f64 / (1024.0 * 1024.0))
            } else {
                format!("{:.1} GB", size as f64 / (1024.0 * 1024.0 * 1024.0))
            };

            let uid = meta.uid();
            let gid = meta.gid();
            let owner = get_user_by_uid(uid)
                .map(|u| u.name().to_string_lossy().into_owned())
                .unwrap_or_else(|| uid.to_string());
            let group = get_group_by_gid(gid)
                .map(|g| g.name().to_string_lossy().into_owned())
                .unwrap_or_else(|| gid.to_string());

            let modified = meta
                .modified()
                .map(format_time)
                .unwrap_or_else(|_| "?".into());
            let created = meta
                .created()
                .map(format_time)
                .unwrap_or_else(|_| "?".into());

            vec![
                Line::from(vec![
                    Span::styled("Size: ", Style::default().fg(Color::Indexed(245))),
                    Span::styled(size_str, Style::default().fg(Color::Indexed(82))),
                ]),
                Line::from(vec![
                    Span::styled("Owner: ", Style::default().fg(Color::Indexed(245))),
                    Span::styled(owner, Style::default().fg(Color::Indexed(75))),
                ]),
                Line::from(vec![
                    Span::styled("Group: ", Style::default().fg(Color::Indexed(245))),
                    Span::styled(group, Style::default().fg(Color::Indexed(75))),
                ]),
                Line::from(vec![
                    Span::styled("Modified: ", Style::default().fg(Color::Indexed(245))),
                    Span::styled(modified, Style::default().fg(Color::White)),
                ]),
                Line::from(vec![
                    Span::styled("Created: ", Style::default().fg(Color::Indexed(245))),
                    Span::styled(created, Style::default().fg(Color::White)),
                ]),
            ]
        }
        Err(_) => vec![Line::from("Нет доступа к метаданным")],
    }
}

fn preview_content(path: &std::path::Path, kind: &EntryKind) -> (Vec<Line<'static>>, bool) {
    match kind {
        EntryKind::Dir => {
            let lines = get_entries(path, true)
                .into_iter()
                .map(|e| {
                    let icon = icon_for(&e);
                    let style = style_for(&e);
                    Line::from(Span::styled(format!("{} {}", icon, e.name), style))
                })
                .collect();
            (lines, false)
        }
        EntryKind::File => {
            if let Ok(meta) = std::fs::metadata(path) {
                if meta.len() > 1024 * 1024 {
                    let lines = vec![
                        Line::from(""),
                        Line::from(""),
                        Line::from(Span::styled(
                            "Файл слишком большой",
                            Style::default()
                                .fg(Color::Indexed(208))
                                .add_modifier(Modifier::BOLD),
                        )),
                        Line::from(Span::styled(
                            "(> 1 MB)",
                            Style::default().fg(Color::Indexed(245)),
                        )),
                    ];
                    return (lines, true);
                }
            }

            let output = Command::new("bat")
                .args([
                    "--color=always",
                    "--style=numbers",
                    "--paging=never",
                    path.to_str().unwrap_or(""),
                ])
                .output();

            if let Ok(out) = output {
                if out.status.success() {
                    let text = String::from_utf8_lossy(&out.stdout).to_string();
                    if let Ok(parsed) = text.into_text() {
                        return (parsed.lines, false);
                    }
                }
            }

            let lines = if let Ok(file) = std::fs::File::open(path) {
                BufReader::new(file)
                    .lines()
                    .map_while(Result::ok)
                    .map(Line::from)
                    .collect()
            } else {
                vec![Line::from("<не удалось прочитать файл>")]
            };
            (lines, false)
        }
    }
}

fn main() -> io::Result<()> {
    let mut tty = OpenOptions::new().read(true).write(true).open("/dev/tty")?;
    enable_raw_mode()?;
    tty.execute(EnterAlternateScreen)?;

    let backend = CrosstermBackend::new(tty);
    let mut terminal = Terminal::new(backend)?;

    let mut selected = 0;
    let mut current_dir = std::env::current_dir()?;
    let mut show_hidden = false;
    let mut preview_scroll = 0;
    let mut focus_preview = false;

    loop {
        let entries = get_entries(&current_dir, show_hidden);
        if selected >= entries.len() {
            selected = 0;
        }

        let selected_entry = entries.get(selected).cloned();
        let preview_path = selected_entry.as_ref().map(|e| {
            if e.name == ".." {
                current_dir.parent().unwrap_or(&current_dir).to_path_buf()
            } else if e.name == "." {
                current_dir.clone()
            } else {
                current_dir.join(&e.name)
            }
        });

        let (preview_lines, is_too_big) =
            if let (Some(p), Some(e)) = (&preview_path, &selected_entry) {
                preview_content(p, &e.kind)
            } else {
                (vec![], false)
            };

        terminal.draw(|f| {
            let chunks = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
                .split(f.area());

            // Левая панель
            let items: Vec<ListItem> = entries
                .iter()
                .map(|e| {
                    let icon = icon_for(e);
                    let text = format!("{} {}", icon, e.name);
                    ListItem::new(text).style(style_for(e))
                })
                .collect();

            let title = format!(
                "{}  [{}]",
                current_dir.display(),
                if show_hidden {
                    "hidden: on"
                } else {
                    "hidden: off"
                }
            );

            let list = List::new(items)
                .block(Block::default().title(title).borders(Borders::ALL))
                .highlight_style(
                    Style::default()
                        .bg(Color::Cyan)
                        .fg(Color::Black)
                        .add_modifier(Modifier::BOLD),
                )
                .highlight_symbol(">> ");

            let mut state = ListState::default();
            state.select(Some(selected));
            f.render_stateful_widget(list, chunks[0], &mut state);

            // Правая сторона
            let right_chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Percentage(80), Constraint::Percentage(20)])
                .split(chunks[1]);

            // Превью
            let preview_title = if focus_preview {
                "Preview  [/] to exit"
            } else {
                "Preview  [/] to scroll"
            };

            let para = if is_too_big {
                Paragraph::new(preview_lines.clone())
                    .block(Block::default().title(preview_title).borders(Borders::ALL))
                    .alignment(Alignment::Center)
                    .wrap(Wrap { trim: false })
            } else {
                let visible: Vec<Line> = preview_lines.into_iter().skip(preview_scroll).collect();
                Paragraph::new(visible)
                    .block(Block::default().title(preview_title).borders(Borders::ALL))
                    .wrap(Wrap { trim: false })
            };

            f.render_widget(para, right_chunks[0]);

            // Метаданные
            let meta_lines = if let Some(p) = &preview_path {
                format_metadata(p)
            } else {
                vec![Line::from("—")]
            };

            let meta = Paragraph::new(meta_lines)
                .block(Block::default().title("Info").borders(Borders::ALL))
                .wrap(Wrap { trim: true });

            f.render_widget(meta, right_chunks[1]);
        })?;

        if event::poll(std::time::Duration::from_millis(50))? {
            if let Event::Key(key) = event::read()? {
                if focus_preview {
                    match key.code {
                        KeyCode::Up => {
                            if preview_scroll > 0 {
                                preview_scroll -= 1;
                            }
                        }
                        KeyCode::Down => {
                            preview_scroll += 1;
                        }
                        KeyCode::Char('/') | KeyCode::Esc => {
                            focus_preview = false;
                        }
                        KeyCode::Char('q') => {
                            disable_raw_mode()?;
                            terminal.backend_mut().execute(LeaveAlternateScreen)?;
                            terminal.show_cursor()?;
                            std::process::exit(1);
                        }
                        _ => {}
                    }
                    continue;
                }

                match key.code {
                    KeyCode::Up => {
                        if selected > 0 {
                            selected -= 1;
                        } else {
                            selected = entries.len() - 1;
                        }
                        preview_scroll = 0;
                    }
                    KeyCode::Down => {
                        if selected + 1 < entries.len() {
                            selected += 1;
                        } else {
                            selected = 0;
                        }
                        preview_scroll = 0;
                    }
                    KeyCode::Char('.') => {
                        show_hidden = !show_hidden;
                        selected = 0;
                    }
                    KeyCode::Char('/') => {
                        focus_preview = true;
                        preview_scroll = 0;
                    }
                    KeyCode::Right => {
                        if let Some(e) = entries.get(selected) {
                            if matches!(e.kind, EntryKind::Dir) {
                                if e.name == ".." {
                                    current_dir.pop();
                                } else if e.name != "." {
                                    current_dir.push(&e.name);
                                }
                                selected = 0;
                                preview_scroll = 0;
                            } else {
                                focus_preview = !focus_preview;
                            }
                        }
                    }
                    KeyCode::Left => {
                        current_dir.pop();
                        selected = 0;
                        preview_scroll = 0;
                    }
                    KeyCode::Enter => {
                        if let Some(e) = entries.get(selected) {
                            if matches!(e.kind, EntryKind::Dir) {
                                if e.name == ".." {
                                    current_dir.pop();
                                } else if e.name != "." {
                                    current_dir.push(&e.name);
                                }
                            }
                        }
                        break;
                    }
                    KeyCode::Char('q') | KeyCode::Esc => {
                        disable_raw_mode()?;
                        terminal.backend_mut().execute(LeaveAlternateScreen)?;
                        terminal.show_cursor()?;
                        std::process::exit(1);
                    }
                    _ => {}
                }
            }
        }
    }

    disable_raw_mode()?;
    terminal.backend_mut().execute(LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    println!("{}", current_dir.display());
    Ok(())
}
