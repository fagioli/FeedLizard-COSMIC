// SPDX-License-Identifier: MPL-2.0
use super::*;
use feedlizard_storage::SmartFolder;

const DAYS: [u8; 4] = [0, 1, 7, 30];

#[derive(Clone)]
pub enum Rule {
    Terms(String),
    Name(String),
    Source(usize),
    Period(usize),
    Unread(bool),
    Starred(bool),
    Later(bool),
    Apply,
    Delete,
}

#[derive(PartialEq, Eq)]
enum Source {
    All,
    Folder(String),
    Feed(String),
}

pub(super) struct Editor {
    folder: Box<SmartFolder>,
    sources: Vec<(Source, String)>,
    other_names: Vec<String>,
}

impl Editor {
    fn selected(&self) -> usize {
        let filter = &self.folder.filter;
        self.sources
            .iter()
            .position(|(source, _)| match source {
                Source::All => filter.feed_id.is_none() && filter.folder_id.is_none(),
                Source::Feed(id) => filter.feed_id.as_ref() == Some(id),
                Source::Folder(id) => filter.folder_id.as_ref() == Some(id),
            })
            .unwrap_or(self.sources.len())
    }

    fn problem(&self) -> Option<&'static str> {
        let name = self.folder.name.trim();
        if self.selected() == self.sources.len() {
            return Some("This source is unavailable. Choose another source.");
        }
        if self.folder.id.is_some() && name.is_empty() {
            return Some("Enter a smart folder name.");
        }
        if name.chars().count() > 80 || name.contains('\0') {
            return Some("Use up to 80 characters for the name.");
        }
        if self
            .other_names
            .iter()
            .any(|n| n.eq_ignore_ascii_case(name))
        {
            return Some("That smart folder name is already in use.");
        }
        if !self.folder.filter.valid() {
            return Some(if self.folder.filter.terms.trim().is_empty() {
                "Choose a filter or enter a keyword."
            } else {
                "Use up to 20 words and 256 characters."
            });
        }
        None
    }

    pub(super) fn view(&self) -> Element<'_, Msg> {
        let filter = &self.folder.filter;
        let editing = self.folder.id.is_some();
        let mut labels = self
            .sources
            .iter()
            .map(|(_, s)| s.clone())
            .collect::<Vec<_>>();
        let selected = self.selected();
        if selected == labels.len() {
            labels.push("Source unavailable".to_string());
        }
        let period = DAYS.iter().position(|&n| n == filter.days);
        let mut controls = w::Column::new()
            .width(Fill)
            .spacing(10)
            .push(
                w::text_input("Keywords in articles or feed names", &filter.terms)
                    .id(field_id())
                    .on_input(|s| Msg::Rule(Rule::Terms(s)))
                    .on_submit(|_| Msg::Submit),
            )
            .push(w::dropdown(labels, Some(selected), |i| Msg::Rule(Rule::Source(i))).width(Fill))
            .push(
                w::dropdown(
                    vec!["Any time", "Today", "Last 7 days", "Last 30 days"],
                    period,
                    |i| Msg::Rule(Rule::Period(i)),
                )
                .width(Fill),
            )
            .push(w::divider::horizontal::light())
            .push(text::caption_heading("Match all selected conditions"))
            .push(
                w::checkbox(filter.unread)
                    .label("Unread")
                    .on_toggle(|v| Msg::Rule(Rule::Unread(v))),
            )
            .push(
                w::checkbox(filter.starred)
                    .label("Starred")
                    .on_toggle(|v| Msg::Rule(Rule::Starred(v))),
            )
            .push(
                w::checkbox(filter.later)
                    .label("In Read Later")
                    .on_toggle(|v| Msg::Rule(Rule::Later(v))),
            )
            .push(w::divider::horizontal::light())
            .push(text::heading(if editing {
                "Smart folder name"
            } else {
                "Save as a smart folder"
            }))
            .push(
                w::text_input(
                    if editing {
                        "Name"
                    } else {
                        "Optional name, e.g. Weekend reads"
                    },
                    &self.folder.name,
                )
                .on_input(|s| Msg::Rule(Rule::Name(s)))
                .on_submit(|_| Msg::Submit),
            );
        if let Some(issue) = self.problem() {
            controls = controls.push(text::caption(issue));
        } else if !editing {
            controls = controls.push(text::caption("Name this filter to keep it in the sidebar."));
        }
        if editing {
            controls = controls
                .push(button::text("Delete Smart Folder…").on_press(Msg::Rule(Rule::Delete)));
        }
        let label = if editing {
            "Save Changes"
        } else if self.folder.name.trim().is_empty() {
            "Apply"
        } else {
            "Save & Apply"
        };
        sheet(
            if editing {
                "Edit Smart Folder"
            } else {
                "Filter Articles"
            },
            controls,
            if editing { 584. } else { 560. },
        )
        .primary_action(submit(label, self.problem().is_none()))
        .into()
    }
}

impl Dialogs {
    pub fn open_filters(
        &mut self,
        folder: Box<SmartFolder>,
        feeds: &[FeedRecord],
        folders: &[FolderRecord],
        smart: &[SmartFolder],
    ) -> Vec<Effect> {
        let mut sources = vec![(Source::All, "All feeds".to_string())];
        for f in folders {
            let label = f
                .parent_id
                .and_then(|id| folders.iter().find(|p| p.id == id))
                .map_or_else(|| f.name.clone(), |p| format!("{} / {}", p.name, f.name));
            sources.push((
                Source::Folder(f.stable_id.clone()),
                format!("Folder · {label}"),
            ));
        }
        for f in feeds {
            sources.push((
                Source::Feed(f.stable_id.clone()),
                format!("Feed · {}", f.display_name),
            ));
        }
        let other_names = smart
            .iter()
            .filter(|f| f.id != folder.id)
            .map(|f| f.name.clone())
            .collect();
        let active = self.is_open();
        self.enqueue(Screen::Filters(Box::new(Editor {
            folder,
            sources,
            other_names,
        })));
        if active { vec![] } else { vec![focus()] }
    }

    pub(super) fn rule(&mut self, rule: Rule) -> Vec<Effect> {
        let Some(Screen::Filters(editor)) = self.screen.as_mut() else {
            return vec![];
        };
        let filter = &mut editor.folder.filter;
        match rule {
            Rule::Terms(s) => filter.terms = s,
            Rule::Name(s) => editor.folder.name = s,
            Rule::Unread(v) => filter.unread = v,
            Rule::Starred(v) => filter.starred = v,
            Rule::Later(v) => filter.later = v,
            Rule::Source(index) => {
                if let Some((source, _)) = editor.sources.get(index) {
                    filter.folder_id = if let Source::Folder(id) = source {
                        Some(id.clone())
                    } else {
                        None
                    };
                    filter.feed_id = if let Source::Feed(id) = source {
                        Some(id.clone())
                    } else {
                        None
                    };
                }
            }
            Rule::Period(index) => {
                if let Some(&days) = DAYS.get(index) {
                    filter.days = days
                }
            }
            Rule::Delete => {
                if let Some(id) = editor.folder.id {
                    self.screen = Some(Screen::Confirm {
                        title: "Delete smart folder?",
                        label: "Delete",
                        detail: format!(
                            "Remove “{}” from the sidebar? Your articles and subscriptions will stay in the library.",
                            editor.folder.name.trim()
                        ),
                        command: Storage::DeleteSmart(id),
                    });
                }
            }
            Rule::Apply => {
                if editor.problem().is_some() {
                    return vec![];
                }
                let mut entry = editor.folder.clone();
                entry.filter.terms = entry.filter.terms.trim().to_owned();
                entry.name = entry.name.trim().to_owned();
                self.dismiss();
                return vec![if entry.name.is_empty() {
                    Effect::Filter(entry)
                } else {
                    Effect::Storage(Storage::SaveSmart(entry))
                }];
            }
        }
        vec![]
    }
}
