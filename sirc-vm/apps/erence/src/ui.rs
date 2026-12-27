//! Drawing the ERENCE screens.

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, WidgetRef, Wrap};
use ratatui::Frame;
use sirc_umf::song::{Cell, NoteCell, CHANNELS};

use crate::app::{App, Dialog, Euclid, Field, MidiPick, Prompt, Tab};
use crate::browse::Browser;

const GUTTER: usize = 6;
const CELL_W: usize = 12;
const SEP_W: usize = 1;

const BG_CURSOR: Color = Color::Rgb(60, 70, 110);
const BG_BEAT: Color = Color::Rgb(34, 36, 46);
const BG_PLAY: Color = Color::Rgb(90, 60, 30);
const FG_DIM: Color = Color::DarkGray;
const FG_NOTE: Color = Color::Rgb(240, 240, 240);
const FG_INST: Color = Color::Rgb(120, 200, 255);
const FG_FINE: Color = Color::Rgb(255, 190, 110);
const FG_OFF: Color = Color::Rgb(255, 120, 120);

/// The message, the background check, and the few keys to start from.
const STATUS_LINES: u16 = 3;

/// The keys that work on every tab, as the help screen lists them.
const GLOBAL_KEYS: [&str; 5] = [
    "F1 pattern  F2 instruments  F3 song  F4 arrange",
    "F5 play from the top  F6 from the cursor  F9 loop pattern  F7/Esc stop",
    "F8 play on the chip",
    "^N new  ^O open  ^S save  ^R import MIDI  ^E export  ^W WAV  ^Q quit",
    "? this help",
];

pub fn draw(f: &mut Frame, app: &App) {
    let area = f.area();
    let [title, body, status] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(STATUS_LINES),
    ])
    .areas(area);
    draw_title(f, title, app);
    match app.tab {
        Tab::Pattern => draw_pattern(f, body, app),
        Tab::Instruments => draw_instruments(f, body, app),
        Tab::Song => draw_song(f, body, app),
        Tab::Arrange => draw_arrange(f, body, app),
    }
    draw_status(f, status, app);
    match &app.dialog {
        Some(Dialog::Browser(browser)) => draw_browser(f, body, browser),
        Some(Dialog::Midi(pick)) => draw_midi(f, body, app, pick),
        Some(Dialog::Prompt(prompt)) => draw_prompt(f, area, prompt),
        Some(Dialog::Euclid(euclid)) => draw_euclid(f, body, app, euclid),
        Some(Dialog::Help { scroll }) => draw_help(f, body, app, *scroll),
        None => {}
    }
}

/// A line of text being typed, in a box in the middle of the screen.
fn draw_prompt(f: &mut Frame, area: Rect, prompt: &Prompt) {
    let w = area.width.saturating_sub(8).clamp(20, 80);
    let r = Rect::new(
        area.x + (area.width.saturating_sub(w)) / 2,
        area.y + area.height / 2 - 1.min(area.height / 2),
        w,
        3,
    );
    f.render_widget(Clear, r);
    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" {} ", prompt.kind.label()));
    let text = format!("{}_", prompt.buf);
    f.render_widget(Paragraph::new(text).block(block), r);
}

/// The settings of a Euclidean rhythm, and one cycle of it.
fn draw_euclid(f: &mut Frame, area: Rect, app: &App, euclid: &Euclid) {
    let instrument = app
        .song
        .instruments
        .get(usize::from(euclid.inst))
        .map_or("", |i| i.name.as_str());
    let mut lines: Vec<Line> = euclid
        .fields()
        .into_iter()
        .enumerate()
        .map(|(i, (label, mut value))| {
            if label == "Instrument" {
                value = format!("{value} {instrument}");
            }
            let style = if i == euclid.field {
                Style::default().bg(BG_CURSOR)
            } else {
                Style::default()
            };
            Line::from(Span::styled(format!(" {label:<14}{value:<20}"), style))
        })
        .collect();
    let dim = |text: String| Line::from(Span::styled(text, Style::default().fg(FG_DIM)));
    lines.push(Line::raw(""));
    lines.push(Line::from(Span::styled(
        format!(" {}", euclid.preview()),
        Style::default().fg(FG_NOTE),
    )));
    lines.push(Line::raw(""));
    lines.push(dim(format!(
        " Replaces notes and instruments in all {} rows",
        app.pattern().len()
    )));
    if app.uses_of_current() > 1 {
        lines.push(dim(format!(
            " The order plays this pattern {} times",
            app.uses_of_current()
        )));
    }
    lines.push(dim(" Up/Down field  Left/Right change (Shift more)".into()));
    lines.push(dim(" Piano keys set note  Enter apply  Esc cancel".into()));
    // Room for the longest cycle, within what there is.
    let w = area.width.min(68);
    let h = area.height.min(lines.len() as u16 + 2);
    let r = Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    );
    f.render_widget(Clear, r);
    let block = Block::default().borders(Borders::ALL).title(format!(
        " Euclidean rhythm: pattern {:02X}, CH{} ",
        app.cur_pattern,
        app.cur_ch + 1
    ));
    f.render_widget(Paragraph::new(lines).block(block), r);
}

/// The parts of a MIDI file, and the channels they are to go into.
fn draw_midi(f: &mut Frame, area: Rect, app: &App, pick: &MidiPick) {
    let shown = usize::from(area.height.saturating_sub(2));
    let first = (pick.selected + 1).saturating_sub(shown);
    let lines: Vec<Line> = pick
        .file
        .parts
        .iter()
        .enumerate()
        .skip(first)
        .take(shown)
        .map(|(index, part)| {
            let channels: String = (0..CHANNELS)
                .map(|c| {
                    if pick.assign[c].contains(&index) {
                        char::from(b'1' + c as u8)
                    } else {
                        '.'
                    }
                })
                .collect();
            let style = if index == pick.selected {
                Style::default().add_modifier(Modifier::REVERSED)
            } else {
                Style::default()
            };
            Line::from(Span::styled(
                format!("{channels}  {}", part.describe()),
                style,
            ))
        })
        .collect();
    let block = Block::default().borders(Borders::ALL).title(format!(
        " 1-6 add/remove  0 none  Left/Right limit: {} rows  Enter import  Esc cancel ",
        pick.max_rows
    ));
    let tempo = if pick.keep_tempo {
        format!("keep the song's {:.0} BPM", app.song.bpm())
    } else {
        format!("the file's {:.0} BPM, for the whole song", pick.file.bpm())
    };
    let block = block.title_bottom(format!(
        " Replaces pattern {:02X}  t tempo: {tempo} ",
        app.cur_pattern
    ));
    f.render_widget(Clear, area);
    f.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_browser(f: &mut Frame, area: Rect, browser: &Browser) {
    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(
            " {}: {} ",
            browser.kind.label(),
            browser.explorer.cwd().display()
        ))
        .title_bottom(browser.error.as_ref().map_or_else(
            || " Enter open  Left up  Tab or / type a path  . hidden  Esc cancel ".to_string(),
            |e| format!(" {e} "),
        ));
    let inner = block.inner(area);
    f.render_widget(Clear, area);
    f.render_widget(block, area);
    browser.explorer.widget().render_ref(inner, f.buffer_mut());
}

fn draw_title(f: &mut Frame, area: Rect, app: &App) {
    let tab = |t: Tab, label: &str| {
        let on = app.tab == t;
        Span::styled(
            format!(" {label} "),
            if on {
                Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
            } else {
                Style::default().fg(FG_DIM)
            },
        )
    };
    let file = app
        .path
        .as_ref()
        .map_or("(unsaved)".to_string(), |p| p.display().to_string());
    let line = Line::from(vec![
        Span::styled(
            " ERENCE ",
            Style::default().bg(Color::Blue).fg(Color::White),
        ),
        Span::raw(" "),
        tab(Tab::Pattern, "F1 Pattern"),
        tab(Tab::Instruments, "F2 Instruments"),
        tab(Tab::Song, "F3 Song"),
        tab(Tab::Arrange, "F4 Arrange"),
        Span::raw(format!(
            "  {}{}  {}",
            app.song.title,
            if app.dirty { " *" } else { "" },
            file
        )),
    ]);
    f.render_widget(Paragraph::new(line), area);
}

fn draw_status(f: &mut Frame, area: Rect, app: &App) {
    let style = if app.status_err {
        Style::default().fg(Color::LightRed)
    } else {
        Style::default().fg(Color::Gray)
    };
    // A dialog lists its own keys, and these do nothing until it closes.
    let keys = match (&app.dialog, app.tab) {
        (Some(_), _) => "",
        (None, Tab::Pattern) => "? all keys  Space play  < > pattern  ^K copy it  ^S save  ^Q quit",
        (None, Tab::Instruments) => "? all keys  a add  k clone  f import WAV  ^S save  ^Q quit",
        (None, Tab::Song) => "? all keys  Left/Right change  Enter edit  ^S save  ^Q quit",
        (None, Tab::Arrange) => "? all keys  a reuse  k independent copy  ^S save  ^Q quit",
    };
    let (check, check_color) = check_summary(app);
    let lines = vec![
        Line::from(Span::styled(app.status.clone(), style)),
        Line::from(Span::styled(check, Style::default().fg(check_color))),
        Line::from(Span::styled(keys, Style::default().fg(FG_DIM))),
    ];
    f.render_widget(Paragraph::new(lines), area);
}

/// The keys of the tab, and those that work everywhere.
fn draw_help(f: &mut Frame, area: Rect, app: &App, scroll: usize) {
    let (name, own): (&str, &[&str]) = match app.tab {
        Tab::Pattern => (
            "pattern",
            &[
                "Arrows move  Tab/Shift-Tab channel  PgUp/PgDn 16 rows  Home/End",
                "z-m, q-p notes  1 note off  Del or . clear  [ ] octave",
                "; ' current instrument  0-9 A-F in the instrument column",
                "0-9 and + - in the fine pitch column",
                "Ins add row  ^D delete row  ^A add 16 rows  ^P double the pattern",
                "< > previous/next pattern  ^K independent copy  ^G euclidean rhythm",
                "l loop here  \\ mute  / solo  Space play or stop",
            ],
        ),
        Tab::Instruments => (
            "instruments",
            &[
                "PgUp/PgDn select  Up/Down field  Left/Right change (Shift more)",
                "a add  k clone  f import WAV  Del delete",
                "z-m, q-p audition  [ ] octave",
            ],
        ),
        Tab::Song => (
            "song",
            &["Up/Down field  Left/Right change (Shift x10)  Enter edit text"],
        ),
        Tab::Arrange => (
            "arrange",
            &[
                "Up/Down entry  Left/Right change its pattern  Enter edit it",
                "a reuse the pattern  k independent copy  n new pattern",
                "Del remove  [ ] move  l loop here  x delete unused patterns",
                "Space play or stop",
            ],
        ),
    };
    let mut lines: Vec<Line> = own.iter().map(|&text| Line::raw(text)).collect();
    lines.push(Line::raw(""));
    lines.extend(GLOBAL_KEYS.iter().map(|&text| Line::raw(text)));
    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" Keys: {name} "))
        .title_bottom(" Up/Down scroll, any other key closes ");
    let inner = block.inner(area);
    let text = Paragraph::new(lines).wrap(Wrap { trim: true });
    // No further than brings the last line into sight, counting the lines as they wrap.
    let end = text
        .line_count(inner.width)
        .saturating_sub(usize::from(inner.height));
    app.help_end.set(end);
    let scroll = u16::try_from(scroll.min(end)).unwrap_or(u16::MAX);
    f.render_widget(Clear, area);
    f.render_widget(text.scroll((scroll, 0)).block(block), area);
}

/// What the background check has found, ahead of the key help so that it is not cut off.
fn check_summary(app: &App) -> (String, Color) {
    let Some((report, current)) = app.checker.report() else {
        return ("checking...".to_string(), FG_DIM);
    };
    let pending = if current { "" } else { " (checking...)" };
    match &report.memory {
        Err(e) => (format!("error: {e}{pending}"), Color::LightRed),
        Ok(memory) if report.missed_tick == Some(true) => (
            format!("MISSES TICKS, lengthen the tick{pending}  |  memory {memory}"),
            Color::LightRed,
        ),
        Ok(memory) => (format!("memory {memory}{pending}"), Color::Gray),
    }
}

/// Spans for one cell, with the field under the cursor highlighted.
fn cell_spans(cell: &Cell, cursor: Option<Field>, base: Style) -> Vec<Span<'static>> {
    let note = match cell.note {
        NoteCell::None => ("...".to_string(), FG_DIM),
        NoteCell::Off => ("===".to_string(), FG_OFF),
        NoteCell::On(n) => (sirc_umf::song::note_name(n), FG_NOTE),
    };
    let inst = cell.inst.map_or(("..".to_string(), FG_DIM), |i| {
        (format!("{i:02X}"), FG_INST)
    });
    let fine = cell.fine.map_or((".....".to_string(), FG_DIM), |v| {
        (format!("{v:+05}"), FG_FINE)
    });
    let part = |text: String, fg: Color, field: Field| {
        let mut st = base.fg(fg);
        if cursor == Some(field) {
            st = st.bg(Color::Rgb(220, 220, 90)).fg(Color::Black);
        }
        Span::styled(text, st)
    };
    vec![
        part(note.0, note.1, Field::Note),
        Span::styled(" ", base),
        part(inst.0, inst.1, Field::Inst),
        Span::styled(" ", base),
        part(fine.0, fine.1, Field::Fine),
    ]
}

fn draw_pattern(f: &mut Frame, area: Rect, app: &App) {
    let width = usize::from(area.width);
    let visible_ch = ((width.saturating_sub(GUTTER)) / (CELL_W + SEP_W)).clamp(1, CHANNELS);
    let first_ch = app
        .cur_ch
        .saturating_sub(visible_ch - 1)
        .min(CHANNELS - visible_ch);
    let first_ch = if app.cur_ch < first_ch {
        app.cur_ch
    } else {
        first_ch
    };

    let pattern = app.pattern();
    let height = usize::from(area.height);
    let rows_visible = height.saturating_sub(4).max(1);
    let top = app
        .cur_row
        .saturating_sub(rows_visible / 2)
        .min(pattern.len().saturating_sub(rows_visible));

    let mut lines: Vec<Line> = vec![pattern_title(app), note_entry_line(app)];
    // Header: channel numbers and mute marks.
    let mut head = vec![Span::raw(" ".repeat(GUTTER))];
    let mute = app.effective_mute();
    for c in first_ch..first_ch + visible_ch {
        let name = format!(
            "CH{}{}{}",
            c + 1,
            if app.song.channels[c].modulator.is_some() {
                " mod"
            } else {
                ""
            },
            if mute[c] { " (muted)" } else { "" }
        );
        let style = if c == app.cur_ch {
            Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default().fg(FG_DIM)
        };
        head.push(Span::styled(
            format!("{name:<w$}", w = CELL_W + SEP_W),
            style,
        ));
    }
    lines.push(Line::from(head));
    lines.push(Line::from(Span::styled(
        "-".repeat(width.min(GUTTER + visible_ch * (CELL_W + SEP_W))),
        Style::default().fg(FG_DIM),
    )));

    let playing_row = app.play_row();
    for (r, row) in pattern.iter().enumerate().skip(top).take(rows_visible) {
        let is_cursor = r == app.cur_row;
        let is_play = playing_row == Some(r);
        let base = if is_play {
            Style::default().bg(BG_PLAY)
        } else if is_cursor {
            Style::default().bg(BG_CURSOR)
        } else if r % 4 == 0 {
            Style::default().bg(BG_BEAT)
        } else {
            Style::default()
        };
        // Only for the entry on screen: the pattern may be played by others too.
        let loops_here = app
            .song
            .loop_to
            .is_some_and(|l| l.row == r && Some(l.entry) == app.entry_of_current());
        let marker = if loops_here { 'L' } else { ' ' };
        let mut spans = vec![Span::styled(
            format!("{marker}{r:03X} "),
            base.fg(if r % 4 == 0 { Color::Gray } else { FG_DIM }),
        )];
        for (c, cell) in row.iter().enumerate().skip(first_ch).take(visible_ch) {
            let cursor_field = (is_cursor && c == app.cur_ch).then_some(app.field);
            spans.extend(cell_spans(cell, cursor_field, base));
            spans.push(Span::styled(" ", base));
        }
        lines.push(Line::from(spans));
    }
    f.render_widget(Paragraph::new(lines), area);
}

/// What a note typed on the pattern screen will play.
fn note_entry_line(app: &App) -> Line<'static> {
    let name = app
        .song
        .instruments
        .get(usize::from(app.cur_inst))
        .map_or("", |i| i.name.as_str());
    Line::from(Span::styled(
        format!(
            "Instrument {:02X} {name} · Octave {}",
            app.cur_inst, app.octave
        ),
        Style::default().fg(FG_INST),
    ))
}

/// Which pattern is on screen, where the order plays it, and what is being heard. All of it fits
/// 80 columns.
fn pattern_title(app: &App) -> Line<'static> {
    let place = app.entry_of_current().map_or_else(
        || "Not in the order".to_string(),
        |e| {
            let uses = app.uses_of_current();
            if uses > 1 {
                format!("Entry {e:02X} · Used by {uses} entries")
            } else {
                format!("Entry {e:02X}")
            }
        },
    );
    // The entry being heard and its pattern, or the pattern going round by itself.
    let playing = app.play_position().map_or_else(String::new, |at| match at {
        (Some(entry), pattern, _) => format!(" · Playing {entry:02X}/{pattern:02X}"),
        (None, pattern, _) => format!(" · Looping {pattern:02X}"),
    });
    Line::from(Span::styled(
        format!("Pattern {:02X} · {place}{playing}", app.cur_pattern),
        Style::default().fg(Color::Cyan),
    ))
}

/// The order, an entry to a line.
fn draw_arrange(f: &mut Frame, area: Rect, app: &App) {
    let playing = app.play_position().and_then(|(entry, _, _)| entry);
    let mut lines = vec![Line::from(Span::styled(
        "  entry  pattern  rows  from row",
        Style::default().fg(FG_DIM),
    ))];
    // The header, and the line that lists what is not in the order.
    let shown = usize::from(area.height).saturating_sub(3).max(1);
    let first = app.cur_entry.saturating_sub(shown / 2);
    let first = first.min(app.song.order.len().saturating_sub(shown));
    let mut start = app.song.entry_start(first);
    for (e, &p) in app.song.order.iter().enumerate().skip(first).take(shown) {
        // The selection stays in sight while the song goes past it.
        let style = if e == app.cur_entry {
            Style::default().bg(BG_CURSOR)
        } else if playing == Some(e) {
            Style::default().bg(BG_PLAY)
        } else {
            Style::default()
        };
        let marker = match app.song.loop_to {
            Some(l) if l.entry == e => 'L',
            _ => ' ',
        };
        let rows = app.song.patterns[p].len();
        let heard = if playing == Some(e) { '>' } else { ' ' };
        lines.push(Line::from(Span::styled(
            format!(
                "{marker}{heard}{:>5}  {:>7}  {rows:>4}  {start:>8X}",
                format!("{e:02X}"),
                format!("{p:02X}")
            ),
            style,
        )));
        start += rows;
    }
    let unused: Vec<String> = app
        .unused_patterns()
        .iter()
        .map(|p| format!("{p:02X}"))
        .collect();
    if !unused.is_empty() {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            format!("  not in the order: {}", unused.join(" ")),
            Style::default().fg(FG_DIM),
        )));
    }
    f.render_widget(Paragraph::new(lines), area);
}

fn draw_instruments(f: &mut Frame, area: Rect, app: &App) {
    let [list, form] =
        Layout::horizontal([Constraint::Length(28), Constraint::Min(20)]).areas(area);

    let mut items: Vec<Line> = Vec::new();
    for (i, inst) in app.song.instruments.iter().enumerate() {
        let sel = i == app.inst_sel;
        let style = if sel {
            Style::default().bg(BG_CURSOR).add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        items.push(Line::from(Span::styled(
            format!(" {i:02X} {}", inst.name),
            style,
        )));
    }
    f.render_widget(
        Paragraph::new(items).block(
            Block::default()
                .borders(Borders::RIGHT)
                .title(" Instruments "),
        ),
        list,
    );

    let mut lines: Vec<Line> = Vec::new();
    for (i, (label, value)) in app.instrument_fields().iter().enumerate() {
        let sel = i == app.inst_field;
        let style = if sel {
            Style::default().bg(BG_CURSOR)
        } else {
            Style::default()
        };
        lines.push(Line::from(vec![
            Span::styled(
                format!(" {label:<12}"),
                Style::default().fg(FG_DIM).patch(style),
            ),
            Span::styled(value.clone(), style),
        ]));
    }
    lines.push(Line::raw(""));
    if let Some(inst) = app.song.instruments.get(app.inst_sel) {
        lines.extend(waveform_lines(
            &inst.pcm(),
            usize::from(form.width.saturating_sub(4)),
        ));
    }
    f.render_widget(Paragraph::new(lines), form);
}

/// A small text plot of the first part of a waveform.
fn waveform_lines(pcm: &[i8], width: usize) -> Vec<Line<'static>> {
    const H: usize = 9;
    if pcm.is_empty() || width < 8 {
        return Vec::new();
    }
    let n = pcm.len();
    let mut grid = vec![vec![' '; width]; H];
    for (x, col) in (0..width).enumerate() {
        let lo = x * n / width;
        let hi = (((x + 1) * n / width).max(lo + 1)).min(n);
        let (mut min, mut max) = (127i32, -128i32);
        for v in &pcm[lo..hi] {
            min = min.min(i32::from(*v));
            max = max.max(i32::from(*v));
        }
        let y = |v: i32| ((127 - v) * (H as i32 - 1) / 255) as usize;
        for cells in &mut grid[y(max)..=y(min)] {
            cells[col] = '█';
        }
    }
    let mid = H / 2;
    for (x, ch) in grid[mid].iter_mut().enumerate() {
        if *ch == ' ' && x % 2 == 0 {
            *ch = '·';
        }
    }
    grid.into_iter()
        .map(|r| {
            Line::from(Span::styled(
                format!("  {}", r.into_iter().collect::<String>()),
                Style::default().fg(FG_INST),
            ))
        })
        .collect()
}

fn draw_song(f: &mut Frame, area: Rect, app: &App) {
    let fields = app.song_fields();
    let mut lines: Vec<Line> = Vec::new();
    let mut last_group = String::new();
    let mut selected_line = 0;
    for (i, (group, label, value)) in fields.iter().enumerate() {
        if *group != last_group {
            if !last_group.is_empty() {
                lines.push(Line::raw(""));
            }
            lines.push(Line::from(Span::styled(
                format!(" {group}"),
                Style::default()
                    .add_modifier(Modifier::BOLD)
                    .fg(Color::Cyan),
            )));
            last_group = group.clone();
        }
        let sel = i == app.song_field;
        if sel {
            selected_line = lines.len();
        }
        let style = if sel {
            Style::default().bg(BG_CURSOR)
        } else {
            Style::default()
        };
        lines.push(Line::from(vec![
            Span::styled(
                format!("   {label:<16}"),
                Style::default().fg(FG_DIM).patch(style),
            ),
            Span::styled(value.clone(), style),
        ]));
    }
    let height = usize::from(area.height);
    let scroll = selected_line.saturating_sub(height / 2);
    let shown: Vec<Line> = lines.into_iter().skip(scroll).take(height).collect();
    f.render_widget(Paragraph::new(shown), area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::NullAudio;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use sirc_umf::song::Song;

    fn screen(app: &App, w: u16, h: u16) -> String {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| draw(f, app)).unwrap();
        let buf = term.backend().buffer().clone();
        (0..h)
            .map(|y| {
                (0..w)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn app() -> App {
        let mut s = Song::default();
        s.patterns[0][0][0] = Cell {
            note: NoteCell::On(39),
            inst: Some(1),
            fine: Some(-5),
        };
        App::new(s, None, Box::new(NullAudio::default()))
    }

    #[test]
    fn pattern_screen_shows_cells() {
        let a = app();
        let s = screen(&a, 100, 24);
        assert!(s.contains("C-4 01 -0005"), "{s}");
        assert!(s.contains("CH1"));
        assert!(s.contains("F1 Pattern"));
    }

    #[test]
    fn narrow_terminals_scroll_channels() {
        let mut a = app();
        a.cur_ch = 5;
        let s = screen(&a, 60, 20);
        assert!(s.contains("CH6"), "{s}");
        assert!(!s.contains("CH1 "), "{s}");
    }

    #[test]
    fn other_tabs_draw() {
        let mut a = app();
        a.tab = Tab::Instruments;
        let s = screen(&a, 100, 30);
        assert!(s.contains("Sine"), "{s}");
        assert!(s.contains("Attack"));
        a.tab = Tab::Song;
        let s = screen(&a, 100, 30);
        assert!(s.contains("Master volume"), "{s}");
    }

    #[test]
    fn the_arrange_screen_lists_the_order() {
        let mut a = app();
        a.song.patterns.push(a.song.patterns[0].clone());
        a.song.patterns.push(a.song.patterns[0].clone());
        a.song.order = vec![0, 1];
        a.tab = Tab::Arrange;
        let s = screen(&a, 100, 24);
        for text in ["F4 Arrange", "from row", "not in the order: 02"] {
            assert!(s.contains(text), "{text}: {s}");
        }
        let _ = screen(&a, 1, 1);
    }

    #[test]
    fn the_euclid_dialog_shows_its_rhythm() {
        let mut a = app();
        a.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('g'),
            crossterm::event::KeyModifiers::CONTROL,
        ));
        let s = screen(&a, 80, 24);
        assert!(s.contains("Euclidean rhythm: pattern 00, CH1"), "{s}");
        for text in ["x..x..x.", "00 Sine", "Shift more", "Esc cancel"] {
            assert!(s.contains(text), "{text}: {s}");
        }
        assert!(!s.contains("^S save"), "{s}");
    }

    #[test]
    fn the_loop_marker_is_only_on_the_entry_that_loops() {
        let mut a = app();
        a.song.order = vec![0, 0];
        a.song.loop_to = Some(sirc_umf::song::Position { entry: 1, row: 0 });
        assert!(!screen(&a, 100, 24).contains("L000"));
        a.cur_entry = 1;
        let s = screen(&a, 100, 24);
        assert!(s.contains("L000"), "{s}");
        assert!(s.contains("Used by 2 entries"), "{s}");
    }

    #[test]
    fn a_short_terminal_scrolls_the_help() {
        let mut a = app();
        a.dialog = Some(Dialog::Help { scroll: 0 });
        assert!(!screen(&a, 80, 14).contains("^Q quit"));
        a.dialog = Some(Dialog::Help { scroll: 99 });
        let s = screen(&a, 80, 14);
        assert!(s.contains("^Q quit") && s.contains("? this help"), "{s}");
    }

    #[test]
    fn help_that_wraps_in_a_narrow_terminal_scrolls_to_its_end() {
        let mut a = app();
        a.dialog = Some(Dialog::Help { scroll: 0 });
        assert!(!screen(&a, 60, 19).contains("? this help"));
        // Down goes as far as the last line and no further, so Up answers at once.
        for _ in 0..50 {
            a.handle_key(crossterm::event::KeyEvent::from(
                crossterm::event::KeyCode::Down,
            ));
        }
        let s = screen(&a, 60, 19);
        assert!(s.contains("? this help"), "{s}");
        assert!(
            matches!(a.dialog, Some(Dialog::Help { scroll }) if scroll == a.help_end.get()),
            "{s}"
        );
    }

    #[test]
    fn the_pattern_header_of_a_shared_pattern_fits_while_playing() {
        let mut a = app();
        a.song.order = vec![0, 0];
        a.handle_key(crossterm::event::KeyEvent::from(
            crossterm::event::KeyCode::F(5),
        ));
        let title: String = pattern_title(&a)
            .spans
            .iter()
            .map(|s| s.content.to_string())
            .collect();
        assert!(title.contains("Used by 2 entries"), "{title}");
        // The longest it gets, with what is playing.
        assert!(
            title.chars().count() + " · Playing FF/FF".len() <= 80,
            "{title}"
        );
    }

    #[test]
    fn prompt_is_drawn() {
        let mut a = app();
        a.dialog = Some(Dialog::Prompt(Prompt {
            kind: crate::app::PromptKind::Save,
            buf: "tune.erence".into(),
        }));
        let s = screen(&a, 100, 24);
        assert!(s.contains("Save as"), "{s}");
        assert!(s.contains("tune.erence_"));
    }

    #[test]
    fn the_midi_picker_lists_parts_and_their_channels() {
        let mut a = app();
        let data = crate::midi::tests::file(500_000, &[&[(0, 96, 0, 60)], &[(0, 96, 0, 72)]]);
        a.dialog = Some(Dialog::Midi(MidiPick {
            file: crate::midi::MidiFile::parse(&data).unwrap(),
            selected: 1,
            assign: [&[1][..], &[], &[0, 1], &[], &[], &[]].map(|p| p.iter().copied().collect()),
            max_rows: 512,
            keep_tempo: false,
        }));
        let s = screen(&a, 100, 24);
        assert!(s.contains("..3...  Track 1"), "{s}");
        assert!(s.contains("1.3...  Track 2"), "{s}");
        assert!(s.contains("limit: 512 rows"), "{s}");
        assert!(s.contains("Replaces pattern 00"), "{s}");
        assert!(s.contains("the file's 120 BPM"), "{s}");
        // The whole of the key hint fits an ordinary terminal.
        assert!(screen(&a, 80, 24).contains("Esc cancel"));
        let _ = screen(&a, 1, 1);
    }

    #[test]
    fn the_check_line_shows_memory_or_the_error() {
        let mut a = app();
        assert!(screen(&a, 100, 24).contains("checking..."));
        // No instrument has this number.
        a.song.patterns[0][0][0].inst = Some(200);
        for _ in 0..2000 {
            a.refresh();
            if a.checker.report().is_some_and(|(_, current)| current) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let s = screen(&a, 100, 24);
        assert!(s.contains("error: "), "{s}");
    }

    #[test]
    fn the_help_screen_lists_every_tab_in_an_ordinary_terminal() {
        let mut a = app();
        assert!(screen(&a, 80, 24).contains("? all keys"));
        a.dialog = Some(Dialog::Help { scroll: 0 });
        for (tab, own) in [
            (Tab::Pattern, "Space play or stop"),
            (Tab::Instruments, "audition"),
            (Tab::Song, "Enter edit text"),
            (Tab::Arrange, "delete unused patterns"),
        ] {
            a.tab = tab;
            let s = screen(&a, 80, 24);
            for text in [own, "^R import MIDI", "^Q quit", "any other key closes"] {
                assert!(s.contains(text), "{text}: {s}");
            }
        }
        let _ = screen(&a, 1, 1);
    }

    #[test]
    fn the_file_browser_is_drawn_over_the_pattern() {
        let mut a = app();
        let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let browser = Browser::new(crate::app::PromptKind::Open, here).unwrap();
        a.dialog = Some(Dialog::Browser(Box::new(browser)));
        let s = screen(&a, 100, 24);
        for text in ["Open: ", "src/", "Tab or / type a path"] {
            assert!(s.contains(text), "{text}: {s}");
        }
        let _ = screen(&a, 1, 1);
    }

    #[test]
    fn tiny_terminal_does_not_panic() {
        let a = app();
        let _ = screen(&a, 20, 5);
        let _ = screen(&a, 1, 1);
    }
}
