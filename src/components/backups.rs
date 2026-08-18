use dioxus::prelude::*;

use crate::{
    app::{AppContext, Notice},
    services::{
        gdrive::{BackupEnvelope, GoogleCredentials, GoogleDriveService},
        secrets::KeyringSecretStore,
    },
};

#[component]
pub fn BackupsPage() -> Element {
    let context = consume_context::<AppContext>();
    let service = use_hook(|| GoogleDriveService::new(KeyringSecretStore));
    let initial_connection = use_hook(|| match service.is_configured() {
        Ok(value) => (value, None),
        Err(error) => (false, Some(error.to_string())),
    });
    let mut configured = use_signal(|| initial_connection.0);
    let mut client_id = use_signal(String::new);
    let mut client_secret = use_signal(String::new);
    let mut busy = use_signal(|| None::<String>);
    let mut pending_restore = use_signal(|| None::<BackupEnvelope>);
    let backup_context = context.clone();
    let mut restore_notice = context.notice;
    let mut disconnect_notice = context.notice;
    let mut connect_notice = context.notice;
    let mut restore_context = context.clone();

    let initial_error = initial_connection.1.clone();
    let mut notice = context.notice;
    use_effect(move || {
        if let Some(error) = initial_error.clone() {
            notice.set(Some(Notice::error(format!("Credential store: {error}"))));
        }
    });

    rsx! {
        section { class: "page",
            header { class: "page-header",
                div {
                    p { class: "eyebrow", "CLOUD BACKUPS" }
                    h1 { "Backups" }
                    p { class: "page-subtitle",
                        "Keep command definitions and settings recoverable without uploading passwords or input values."
                    }
                }
            }

            div { class: "backup-layout",
                article { class: "service-card",
                    div { class: "service-card-header",
                        div { class: "gdrive-logo",
                            span { class: "drive-blue" }
                            span { class: "drive-green" }
                            span { class: "drive-yellow" }
                        }
                        div {
                            h2 { "Google Drive" }
                            p { "Private application-data backup" }
                        }
                        span { class: if configured() { "connection connected" } else { "connection" },
                            if configured() { "Connected" } else { "Not connected" }
                        }
                    }

                    if configured() {
                        div { class: "backup-summary",
                            div {
                                span { "Commands" }
                                strong { "{context.data.read().commands.len()}" }
                            }
                            div {
                                span { "Last backup" }
                                strong {
                                    {context.data.read().settings.last_backup_at
                                        .map(|date| date.format("%Y-%m-%d %H:%M UTC").to_string())
                                        .unwrap_or_else(|| "Never".into())}
                                }
                            }
                            div {
                                span { "Stored in" }
                                strong { "Hidden app folder" }
                            }
                        }
                        div { class: "service-actions",
                            button {
                                class: "button primary",
                                disabled: busy.read().is_some(),
                                onclick: {
                                    let service = service.clone();
                                    move |_| {
                                        let service = service.clone();
                                        let mut context = backup_context.clone();
                                        let snapshot = context.data.read().clone();
                                        busy.set(Some("Uploading backup…".into()));
                                        spawn(async move {
                                            match service.backup(snapshot).await {
                                                Ok(timestamp) => {
                                                    context.data.write().settings.last_backup_at = Some(timestamp);
                                                    context.persist();
                                                    context.notice.set(Some(Notice::success("Google Drive backup completed")));
                                                }
                                                Err(error) => context.notice.set(Some(Notice::error(error.to_string()))),
                                            }
                                            busy.set(None);
                                        });
                                    }
                                },
                                "Back up now"
                            }
                            button {
                                class: "button secondary",
                                disabled: busy.read().is_some(),
                                onclick: {
                                    let service = service.clone();
                                    move |_| {
                                        let service = service.clone();
                                        busy.set(Some("Downloading backup…".into()));
                                        spawn(async move {
                                            match service.restore().await {
                                                Ok(backup) => pending_restore.set(Some(backup)),
                                                Err(error) => restore_notice.set(Some(Notice::error(error.to_string()))),
                                            }
                                            busy.set(None);
                                        });
                                    }
                                },
                                "Restore"
                            }
                            button {
                                class: "button ghost",
                                disabled: busy.read().is_some(),
                                onclick: {
                                    let service = service.clone();
                                    move |_| match service.disconnect() {
                                        Ok(()) => {
                                            configured.set(false);
                                            disconnect_notice.set(Some(Notice::success("Google Drive disconnected")));
                                        }
                                        Err(error) => disconnect_notice.set(Some(Notice::error(error.to_string()))),
                                    }
                                },
                                "Disconnect"
                            }
                        }
                    } else {
                        div { class: "setup-panel",
                            h3 { "Connect your Google account" }
                            p {
                                "Create an OAuth Desktop app in Google Cloud, enable the Drive API, then enter its client credentials. Your browser will open for consent."
                            }
                            label { class: "field",
                                span { "OAuth client ID" }
                                input {
                                    value: "{client_id}",
                                    placeholder: "…apps.googleusercontent.com",
                                    oninput: move |event| client_id.set(event.value())
                                }
                            }
                            label { class: "field",
                                span { "OAuth client secret" }
                                input {
                                    r#type: "password",
                                    value: "{client_secret}",
                                    autocomplete: "off",
                                    oninput: move |event| client_secret.set(event.value())
                                }
                            }
                            button {
                                class: "button primary",
                                disabled: busy.read().is_some() || client_id().trim().is_empty() || client_secret().trim().is_empty(),
                                onclick: {
                                    let service = service.clone();
                                    move |_| {
                                        let service = service.clone();
                                        let credentials = GoogleCredentials {
                                            client_id: client_id(),
                                            client_secret: client_secret(),
                                        };
                                        busy.set(Some("Waiting for Google authorization…".into()));
                                        spawn(async move {
                                            match service.connect(credentials).await {
                                                Ok(()) => {
                                                    client_secret.set(String::new());
                                                    configured.set(true);
                                                    connect_notice.set(Some(Notice::success("Google Drive connected")));
                                                }
                                                Err(error) => connect_notice.set(Some(Notice::error(error.to_string()))),
                                            }
                                            busy.set(None);
                                        });
                                    }
                                },
                                "Connect Google Drive"
                            }
                        }
                    }

                    if let Some(message) = busy.read().clone() {
                        div { class: "busy-row", span { class: "spinner" } "{message}" }
                    }
                }

                aside { class: "backup-info",
                    h3 { "What is backed up?" }
                    ul {
                        li { span { "✓" } "Command names and descriptions" }
                        li { span { "✓" } "Linux/macOS Bash and Windows PowerShell definitions" }
                        li { span { "✓" } "Input schemas and non-secret settings" }
                    }
                    h3 { "What stays local?" }
                    ul {
                        li { span { "—" } "Root passwords" }
                        li { span { "—" } "Prompted command values" }
                        li { span { "—" } "Google OAuth tokens" }
                    }
                    p { class: "privacy-note",
                        "Google access is limited to this app's hidden Drive data folder. Command Register cannot read your regular Drive files."
                    }
                }
            }

            if let Some(backup) = pending_restore.read().clone() {
                div { class: "modal-backdrop",
                    section { class: "modal confirm-modal", role: "alertdialog", aria_modal: "true",
                        header { class: "modal-header", h2 { "Restore Google Drive backup?" } }
                        div { class: "modal-body",
                            p {
                                {format!(
                                    "This backup was created {} and contains {} commands.",
                                    backup.created_at.format("%Y-%m-%d at %H:%M UTC"),
                                    backup.data.commands.len()
                                )}
                            }
                            div { class: "warning-callout",
                                "Your current local command definitions will be replaced. This action cannot be undone unless you back them up first."
                            }
                        }
                        footer { class: "modal-footer",
                            button { class: "button ghost", onclick: move |_| pending_restore.set(None), "Cancel" }
                            button {
                                class: "button primary",
                                onclick: move |_| {
                                    restore_context.replace_and_persist(backup.data.clone());
                                    pending_restore.set(None);
                                    restore_context.notice.set(Some(Notice::success("Backup restored")));
                                },
                                "Restore backup"
                            }
                        }
                    }
                }
            }
        }
    }
}
