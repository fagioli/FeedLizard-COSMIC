// SPDX-License-Identifier: MPL-2.0
//! The native panel process only knows about FeedLizard's session service.
mod bus;
mod view;

use bus::{Action, Status};
use cosmic::app::{Core, Task};
use cosmic::applet::token::subscription::{
    TokenRequest, TokenUpdate, activation_token_subscription,
};
use cosmic::cctk::sctk::reexports::calloop::channel::Sender;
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
    tokens: Option<Sender<TokenRequest>>,
    activation: Option<(Id, String)>,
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
    Token(TokenUpdate),
    Surface(cosmic::surface::Action<Message>),
    Closed(Id),
    RequestActivation(Id),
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
            tokens: None,
            activation: None,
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

    fn subscription(&self) -> iced::Subscription<Message> {
        activation_token_subscription(0u8).map(Message::Token)
    }

    fn on_close_requested(&self, id: Id) -> Option<Message> {
        Some(Message::Closed(id))
    }

    fn on_escape(&mut self) -> Task<Message> {
        self.dismiss()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Token(TokenUpdate::Init(tx)) => self.tokens = Some(tx),
            Message::Token(TokenUpdate::Finished) => {
                self.tokens = None;
                self.activation = None;
            }
            Message::Closed(id) => {
                if self.popup == Some(id) {
                    self.popup = None;
                    self.notice = None;
                }
                // The panel releases its host keyboard grab a little after
                // the embedded popup closes. Earlier activation restores the
                // window but leaves keyboard shortcuts with the panel.
                if self
                    .activation
                    .as_ref()
                    .is_some_and(|(pending, _)| *pending == id)
                {
                    return Task::perform(
                        async { tokio::time::sleep(Duration::from_millis(150)).await },
                        move |()| App(Message::RequestActivation(id)),
                    );
                }
            }
            Message::RequestActivation(id) => {
                if let Some((pending, owner)) = &self.activation
                    && *pending == id
                    && self.popup.is_none()
                    && self.status.owner() == Some(owner)
                    && let Some(sender) = &self.tokens
                {
                    let _ = sender.send(TokenRequest {
                        app_id: bus::APP_ID.into(),
                        exec: id.to_string(),
                    });
                }
            }
            Message::Token(TokenUpdate::ActivationToken { token, exec }) => {
                if let Some((_, owner)) = self.activation.take_if(|(id, _)| exec == id.to_string())
                    && let Some(token) = token
                    && self.popup.is_none()
                    && self.status.owner() == Some(&owner)
                {
                    return Task::perform(bus::activate(owner, token), |()| cosmic::Action::None);
                }
            }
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
                    Ok(()) => {
                        self.activation = owner.map(|name| (id, name));
                        return self.dismiss();
                    }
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
    fn activation_is_single_use_and_bound_to_the_popup_and_reader() {
        let (mut applet, _startup) = Applet::init(Core::default(), ());
        let (tx, rx) = cosmic::cctk::sctk::reexports::calloop::channel::channel();
        let _ = applet.update(Message::Token(TokenUpdate::Init(tx)));
        let owner = ":1.7".to_string();
        applet.status = Status::Live(
            owner.clone(),
            IntegrationState {
                headlines: vec![],
                refreshing: false,
                supports_later: true,
                protocol_version: 1,
                total_unread: 0,
                folders: vec![],
            },
        );
        let response = |exec| {
            Message::Token(TokenUpdate::ActivationToken {
                token: Some("test-token".into()),
                exec,
            })
        };
        let id = Id::unique();
        let request_activation = |applet: &mut Applet, id| {
            applet.popup = Some(id);
            let _ = applet.update(Message::Finished(
                id,
                Action::Open,
                Some(owner.clone()),
                Ok(()),
            ));
            assert!(rx.try_recv().is_err());
            assert!(applet.update(Message::Closed(id)).units() > 0);
            let _ = applet.update(Message::RequestActivation(id));
        };
        request_activation(&mut applet, id);
        let request = rx.try_recv().unwrap();
        assert_eq!(request.app_id, bus::APP_ID);
        assert_eq!(applet.update(response("unrelated".into())).units(), 0);
        assert!(applet.update(response(request.exec.clone())).units() > 0);
        assert_eq!(applet.update(response(request.exec)).units(), 0);

        request_activation(&mut applet, Id::unique());
        applet.popup = Some(Id::unique());
        assert_eq!(
            applet.update(response(rx.try_recv().unwrap().exec)).units(),
            0
        );
        applet.popup = None;
        request_activation(&mut applet, Id::unique());
        applet.status = Status::Offline;
        assert_eq!(
            applet.update(response(rx.try_recv().unwrap().exec)).units(),
            0
        );
    }

    #[test]
    fn panel_remeasures_on_badge_changes_without_pointer_input() {
        let (mut applet, _startup) = Applet::init(Core::default(), ());
        let live = |total_unread| {
            Status::Live(
                ":1.7".into(),
                IntegrationState {
                    headlines: vec![],
                    refreshing: false,
                    supports_later: true,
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
