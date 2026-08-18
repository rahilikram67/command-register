use dioxus::prelude::*;

use crate::{
    components::{backups::BackupsPage, commands::CommandsPage},
    models::AppData,
    services::storage::AppStore,
};

const APP_CSS: &str = include_str!("../assets/main.css");

#[derive(Clone, Debug)]
pub struct AppContext {
    pub data: Signal<AppData>,
    pub notice: Signal<Option<Notice>>,
    pub store: AppStore,
}

impl AppContext {
    pub fn persist(&mut self) {
        let snapshot = self.data.read().clone();
        match self.store.save(&snapshot) {
            Ok(()) => self.notice.set(Some(Notice::success("Changes saved"))),
            Err(error) => self
                .notice
                .set(Some(Notice::error(format!("Could not save: {error}")))),
        }
    }

    pub fn replace_and_persist(&mut self, data: AppData) {
        self.data.set(data);
        self.persist();
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Notice {
    pub message: String,
    pub is_error: bool,
}

impl Notice {
    pub fn success(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            is_error: false,
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            is_error: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Routable)]
pub enum Route {
    #[layout(Shell)]
    #[route("/")]
    Commands {},
    #[route("/backups")]
    Backups {},
}

#[component]
pub fn App() -> Element {
    let store = use_hook(|| AppStore::discover().expect("application data directory unavailable"));
    let loaded = use_hook(|| match store.load() {
        Ok(data) => (data, None),
        Err(error) => (
            AppData::default(),
            Some(Notice::error(format!(
                "Could not load saved commands: {error}"
            ))),
        ),
    });
    let data = use_signal(|| loaded.0.clone());
    let notice = use_signal(|| loaded.1.clone());

    use_context_provider(|| AppContext {
        data,
        notice,
        store,
    });

    rsx! {
        style { dangerous_inner_html: APP_CSS }
        Router::<Route> {}
    }
}

#[component]
fn Shell() -> Element {
    let route = use_route::<Route>();
    let mut context = consume_context::<AppContext>();
    let notice = context.notice.read().clone();

    rsx! {
        div { class: "app-shell",
            aside { class: "sidebar",
                div { class: "brand",
                    div { class: "brand-mark", "CR" }
                    div {
                        strong { "Command Register" }
                        span { "Desktop command library" }
                    }
                }
                nav { class: "nav-list", aria_label: "Main navigation",
                    Link {
                        class: if matches!(route, Route::Commands {}) { "nav-item active" } else { "nav-item" },
                        to: Route::Commands {},
                        span { class: "nav-icon", "›_" }
                        "Commands"
                    }
                    Link {
                        class: if matches!(route, Route::Backups {}) { "nav-item active" } else { "nav-item" },
                        to: Route::Backups {},
                        span { class: "nav-icon", "☁" }
                        "Backups"
                    }
                }
                div { class: "sidebar-footer",
                    span { class: "status-dot" }
                    "Local-first · Cross-platform"
                }
            }
            main { class: "main-content",
                if let Some(notice) = notice {
                    div {
                        class: if notice.is_error { "notice error" } else { "notice success" },
                        role: "status",
                        span { "{notice.message}" }
                        button {
                            class: "icon-button",
                            aria_label: "Dismiss message",
                            onclick: move |_| context.notice.set(None),
                            "×"
                        }
                    }
                }
                Outlet::<Route> {}
            }
        }
    }
}

#[component]
fn Commands() -> Element {
    rsx! { CommandsPage {} }
}

#[component]
fn Backups() -> Element {
    rsx! { BackupsPage {} }
}
