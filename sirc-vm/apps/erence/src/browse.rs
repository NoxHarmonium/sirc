//! Choosing an existing file by looking for it, with `ratatui-explorer`'s list.

use std::path::{Path, PathBuf};

use crossterm::event::KeyCode;
use ratatui::style::{Modifier, Style};
use ratatui_explorer::{File, FileExplorer, Input, Theme};

use crate::app::PromptKind;

/// What a key did.
pub enum Chosen {
    /// Still looking.
    Nothing,
    File(PathBuf),
    Cancelled,
    /// The path is to be typed instead, starting with this.
    Type(String),
}

pub struct Browser {
    /// What the file is for.
    pub kind: PromptKind,
    pub explorer: FileExplorer,
    /// Why the last directory could not be opened.
    pub error: Option<String>,
}

/// The extensions worth listing for a kind of file.
fn extensions(kind: PromptKind) -> &'static [&'static str] {
    match kind {
        PromptKind::ImportMidi => &["mid", "midi", "rmi"],
        PromptKind::ImportSample => &["wav"],
        _ => &["erence"],
    }
}

impl Browser {
    /// Lists `directory` for a file of this kind.
    ///
    /// # Errors
    /// Fails if the directory cannot be read.
    pub fn new(kind: PromptKind, directory: &Path) -> std::io::Result<Self> {
        let mut explorer = FileExplorer::new()?;
        explorer.set_theme(
            Theme::new()
                .with_highlight_item_style(Style::new().add_modifier(Modifier::REVERSED))
                .with_highlight_dir_style(
                    Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD),
                )
                .with_dir_style(Style::new().add_modifier(Modifier::BOLD)),
        );
        explorer.set_filter_map(move |file: File| {
            let wanted = file.path.extension().is_some_and(|e| {
                extensions(kind)
                    .iter()
                    .any(|want| e.eq_ignore_ascii_case(want))
            });
            (file.is_dir || wanted).then_some(file)
        })?;
        explorer.set_cwd(directory)?;
        Ok(Self {
            kind,
            explorer,
            error: None,
        })
    }

    fn enter(&mut self, directory: PathBuf) {
        // The explorer stays where it was if this fails.
        self.error = self
            .explorer
            .set_cwd(directory)
            .err()
            .map(|e| e.to_string());
    }

    pub fn key(&mut self, code: KeyCode) -> Chosen {
        let input = match code {
            KeyCode::Esc => return Chosen::Cancelled,
            KeyCode::Char('/') => return Chosen::Type("/".to_string()),
            KeyCode::Tab => {
                // As in the editor's defaults, a path that is not UTF-8 is left to be typed.
                let mut here = self.explorer.cwd().to_str().unwrap_or_default().to_string();
                if !here.is_empty() && !here.ends_with('/') {
                    here.push('/');
                }
                return Chosen::Type(here);
            }
            KeyCode::Enter | KeyCode::Right => {
                let Some(file) = self.explorer.files().get(self.explorer.selected_idx()) else {
                    return Chosen::Nothing;
                };
                if file.is_dir {
                    let directory = file.path.clone();
                    self.enter(directory);
                    return Chosen::Nothing;
                }
                return if code == KeyCode::Enter {
                    Chosen::File(file.path.clone())
                } else {
                    Chosen::Nothing
                };
            }
            KeyCode::Left | KeyCode::Backspace => {
                if let Some(parent) = self.explorer.cwd().parent() {
                    let parent = parent.to_path_buf();
                    self.enter(parent);
                }
                return Chosen::Nothing;
            }
            KeyCode::Up => Input::Up,
            KeyCode::Down => Input::Down,
            KeyCode::Home => Input::Home,
            KeyCode::End => Input::End,
            KeyCode::PageUp => Input::PageUp,
            KeyCode::PageDown => Input::PageDown,
            KeyCode::Char('.') => Input::ToggleShowHidden,
            _ => return Chosen::Nothing,
        };
        // The explorer cannot move about an empty list.
        if !self.explorer.files().is_empty() {
            self.error = self.explorer.handle(input).err().map(|e| e.to_string());
        }
        Chosen::Nothing
    }
}
