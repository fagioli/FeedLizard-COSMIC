// SPDX-License-Identifier: MPL-2.0
//! The native panel process only knows about FeedLizard's session service.
mod bus;
mod view;

use bus::{Action, Status};
use cosmic::app::{Core, Task};
use cosmic::iced::{self, widget::image::Handle, window::Id};
use cosmic::surface::action::destroy_popup;
use cosmic::{Action::App, Element};
use std::time::Duration;

fn main() -> iced::Result {
    cosmic::applet::run::<Applet>(())
}

struct Applet {
    core: Core,
    logo: Handle,
    status: Status,
    popup: Option<Id>,
    pending: Option<Action>,
    notice: Option<Notice>,
}

#[derive(Clone, Copy, PartialEq)]
enum Notice {
    RefreshRequested,
    Error(&'static str),
}

#[derive(Clone, Debug)]
enum Message {
    Status(Status),
    Surface(cosmic::surface::Action<Message>),
    Closed(Id),
    Invoke(Action, Option<String>),
    Finished(Id, Action, Option<String>, Result<(), &'static str>),
    ClearNotice(Id),
}

impl Applet {
    fn dismiss(&mut self) -> Task<Message> {
        if let Some(id) = self.popup.take() {
            self.notice = None;
            return cosmic::task::message(cosmic::Action::Surface(destroy_popup(id)));
        }
        Task::none()
    }
}

impl cosmic::Application for Applet {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = ();
    type Message = Message;
    const APP_ID: &'static str = "io.github.feedlizard.FeedLizardApplet";

    fn core(&self) -> &Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, _: ()) -> (Self, Task<Message>) {
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        let events = futures_util::stream::unfold(rx, |mut rx| async {
            rx.recv().await.map(|status| (status, rx))
        });
        let app = Self {
            core,
            logo: view::logo(),
            status: Status::Offline,
            popup: None,
            pending: None,
            notice: None,
        };
        (
            app,
            Task::batch([
                Task::perform(bus::watch(tx), |()| {
                    App(Message::Status(Status::Unavailable))
                }),
                Task::run(events, |status| App(Message::Status(status))),
            ]),
        )
    }

    fn on_close_requested(&self, id: Id) -> Option<Message> {
        Some(Message::Closed(id))
    }

    fn on_escape(&mut self) -> Task<Message> {
        self.dismiss()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Status(status) => {
                if self.status.owner() != status.owner()
                    || matches!(self.notice, Some(Notice::Error(_)))
                {
                    self.notice = None;
                }
                let badge_changed = self.status.panel_badge() != status.panel_badge();
                self.status = status;
                if badge_changed {
                    // COSMIC measures the previous layout before applying a bus update.
                    // Give it another turn to resize even when the pointer is idle.
                    return Task::perform(tokio::task::yield_now(), |()| cosmic::Action::None);
                }
            }
            Message::Surface(action) => {
                return cosmic::task::message(cosmic::Action::Surface(action));
            }
            Message::Closed(id) if self.popup == Some(id) => {
                self.popup = None;
                self.notice = None;
            }
            Message::Invoke(action, owner) => {
                let Some(id) = self.popup else {
                    return Task::none();
                };
                if self.pending.is_some() || self.status.owner() != owner.as_deref() {
                    return Task::none();
                }
                self.notice = None;
                self.pending = Some(action);
                return Task::perform(bus::invoke(action, owner.clone()), move |result| {
                    App(Message::Finished(id, action, owner.clone(), result))
                });
            }
            Message::Finished(id, action, owner, result) => {
                self.pending = None;
                // A delayed response must never close a newly opened popup.
                if self.popup != Some(id)
                    || (action != Action::Launch && self.status.owner() != owner.as_deref())
                {
                    return Task::none();
                }
                match result {
                    Ok(()) if action == Action::Refresh => {
                        self.notice = Some(Notice::RefreshRequested);
                        return Task::perform(tokio_sleep(), move |_| {
                            App(Message::ClearNotice(id))
                        });
                    }
                    Ok(()) => return self.dismiss(),
                    Err(reason) => self.notice = Some(Notice::Error(reason)),
                }
            }
            Message::ClearNotice(id)
                if self.popup == Some(id) && self.notice == Some(Notice::RefreshRequested) =>
            {
                self.notice = None;
            }
            _ => (),
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        self.panel()
    }

    fn style(&self) -> Option<iced::theme::Style> {
        Some(cosmic::applet::style())
    }
}

async fn tokio_sleep() {
    tokio::time::sleep(Duration::from_secs(2)).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmic::Application;
    use feedlizard_integration::IntegrationState;

    #[test]
    fn panel_remeasures_on_badge_changes_without_pointer_input() {
        let (mut applet, _startup) = Applet::init(Core::default(), ());
        let live = |total_unread| {
            Status::Live(
                ":1.7".into(),
                IntegrationState {
                    protocol_version: 1,
                    total_unread,
                    folders: vec![],
                },
            )
        };
        let mut resized = |status| applet.update(Message::Status(status)).units() > 0;
        assert!(!resized(live(0)));
        assert!(resized(live(9)));
        assert!(resized(live(10)));
        assert!(resized(live(100)));
        assert!(!resized(live(101))); // Both display 99+.
        assert!(resized(Status::Offline));
    }
}
