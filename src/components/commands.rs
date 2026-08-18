use std::collections::HashMap;

use dioxus::prelude::*;
use tokio::sync::watch;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::{
    app::{AppContext, Notice},
    models::{CommandInput, CommandKind, InputKind, Privilege, RegisteredCommand},
    services::executor::{self, ExecutionOutput},
};

#[component]
pub fn CommandsPage() -> Element {
    let context = consume_context::<AppContext>();
    let mut active_tab = use_signal(|| Privilege::Normal);
    let mut editing = use_signal(|| None::<RegisteredCommand>);
    let mut run_target = use_signal(|| None::<RegisteredCommand>);
    let mut delete_target = use_signal(|| None::<Uuid>);
    let running = use_signal(|| false);
    let mut output = use_signal(|| None::<ExecutionOutput>);
    let cancel_sender = use_signal(|| None::<watch::Sender<bool>>);
    let mut save_context = context.clone();
    let mut delete_context = context.clone();
    let run_notice = context.notice;

    let visible_commands = context
        .data
        .read()
        .commands
        .iter()
        .filter(|command| command.privilege == active_tab())
        .cloned()
        .collect::<Vec<_>>();

    rsx! {
        section { class: "page",
            header { class: "page-header",
                div {
                    p { class: "eyebrow", "COMMAND LIBRARY" }
                    h1 { "Your commands" }
                    p { class: "page-subtitle",
                        "Save repeatable commands and scripts, then run them with the right privileges."
                    }
                }
                button {
                    class: "button primary",
                    onclick: move |_| editing.set(Some(RegisteredCommand::blank(active_tab()))),
                    span { "＋" }
                    "New command"
                }
            }

            div { class: "tabs", role: "tablist",
                button {
                    class: if active_tab() == Privilege::Normal { "tab active" } else { "tab" },
                    role: "tab",
                    aria_selected: active_tab() == Privilege::Normal,
                    onclick: move |_| active_tab.set(Privilege::Normal),
                    span { class: "tab-dot normal" }
                    "Normal"
                }
                button {
                    class: if active_tab() == Privilege::Root { "tab active" } else { "tab" },
                    role: "tab",
                    aria_selected: active_tab() == Privilege::Root,
                    onclick: move |_| active_tab.set(Privilege::Root),
                    span { class: "tab-dot root" }
                    "Root / Administrator"
                }
            }

            if visible_commands.is_empty() {
                div { class: "empty-state",
                    div { class: "empty-icon", "›_" }
                    h2 {
                        if active_tab() == Privilege::Normal {
                            "No normal commands yet"
                        } else {
                            "No elevated commands yet"
                        }
                    }
                    p { "Create a command to make frequent terminal work one click away." }
                    button {
                        class: "button secondary",
                        onclick: move |_| editing.set(Some(RegisteredCommand::blank(active_tab()))),
                        "Create your first command"
                    }
                }
            } else {
                div { class: "command-grid",
                    for command in visible_commands {
                        CommandCard {
                            key: "{command.id}",
                            command: command.clone(),
                            on_edit: move |command| editing.set(Some(command)),
                            on_delete: move |id| delete_target.set(Some(id)),
                            on_run: move |command: RegisteredCommand| {
                                let linux_password_needed = cfg!(target_os = "linux")
                                    && command.privilege == Privilege::Root;
                                if command.inputs.is_empty() && !linux_password_needed {
                                    launch_execution(
                                        command,
                                        HashMap::new(),
                                        None,
                                        running,
                                        output,
                                        context.notice,
                                        cancel_sender,
                                    );
                                } else {
                                    run_target.set(Some(command));
                                }
                            }
                        }
                    }
                }
            }

            if let Some(result) = output.read().clone() {
                OutputPanel {
                    result,
                    running: running(),
                    on_cancel: move |_| {
                        if let Some(sender) = cancel_sender.read().as_ref() {
                            let _ = sender.send(true);
                        }
                    },
                    on_close: move |_| output.set(None)
                }
            }

            if let Some(command) = editing.read().clone() {
                CommandEditor {
                    command,
                    on_cancel: move |_| editing.set(None),
                    on_save: move |saved: RegisteredCommand| {
                        {
                            let mut data = save_context.data.write();
                            if let Some(existing) = data.commands.iter_mut().find(|item| item.id == saved.id) {
                                *existing = saved;
                            } else {
                                data.commands.push(saved);
                            }
                        }
                        save_context.persist();
                        editing.set(None);
                    }
                }
            }

            if let Some(command) = run_target.read().clone() {
                RunDialog {
                    command,
                    running: running(),
                    on_cancel: move |_| run_target.set(None),
                    on_run: move |request: RunRequest| {
                        launch_execution(
                            request.command,
                            request.values,
                            request.password.map(Zeroizing::new),
                            running,
                            output,
                            run_notice,
                            cancel_sender,
                        );
                        run_target.set(None);
                    }
                }
            }

            if let Some(id) = delete_target() {
                ConfirmDialog {
                    title: "Delete command?".to_string(),
                    message: "This removes the command from this device. Your next backup will also reflect the deletion.".to_string(),
                    on_cancel: move |_| delete_target.set(None),
                    on_confirm: move |_| {
                        delete_context.data.write().commands.retain(|command| command.id != id);
                        delete_context.persist();
                        delete_target.set(None);
                    }
                }
            }

            if running() {
                div { class: "running-pill", span { class: "spinner" } "Command is running…" }
            }
        }
    }
}

fn launch_execution(
    command: RegisteredCommand,
    values: HashMap<String, String>,
    password: Option<Zeroizing<String>>,
    mut running: Signal<bool>,
    mut output: Signal<Option<ExecutionOutput>>,
    mut notice: Signal<Option<Notice>>,
    mut cancel_sender: Signal<Option<watch::Sender<bool>>>,
) {
    running.set(true);
    output.set(Some(ExecutionOutput {
        exit_code: None,
        stdout: String::new(),
        stderr: String::new(),
    }));
    let (event_sender, mut events) = tokio::sync::mpsc::unbounded_channel();
    let (cancel_tx, cancel_rx) = watch::channel(false);
    cancel_sender.set(Some(cancel_tx));
    spawn(async move {
        let mut execution = Box::pin(executor::execute_streaming(
            &command,
            &values,
            password,
            event_sender,
            cancel_rx,
        ));
        let result = loop {
            tokio::select! {
                result = &mut execution => break result,
                event = events.recv() => {
                    if let Some(event) = event {
                        let mut current = output.write();
                        let current = current.as_mut().expect("live output initialized");
                        match event {
                            executor::ExecutionEvent::Stdout(line) => current.stdout.push_str(&line),
                            executor::ExecutionEvent::Stderr(line) => current.stderr.push_str(&line),
                        }
                    }
                }
            }
        };
        match result {
            Ok(result) => {
                let message = if result.success() {
                    format!("{} completed successfully", command.name)
                } else {
                    format!("{} exited with {:?}", command.name, result.exit_code)
                };
                notice.set(Some(if result.success() {
                    Notice::success(message)
                } else {
                    Notice::error(message)
                }));
                output.set(Some(result));
            }
            Err(error) => notice.set(Some(Notice::error(error.to_string()))),
        }
        running.set(false);
        cancel_sender.set(None);
    });
}

#[component]
fn CommandCard(
    command: RegisteredCommand,
    on_edit: EventHandler<RegisteredCommand>,
    on_delete: EventHandler<Uuid>,
    on_run: EventHandler<RegisteredCommand>,
) -> Element {
    let body = command.bodies.current().to_owned();
    rsx! {
        article { class: "command-card",
            div { class: "card-top",
                div {
                    span { class: if command.kind == CommandKind::Script { "badge script" } else { "badge command" },
                        "{command.kind.label()}"
                    }
                    if !command.inputs.is_empty() {
                        span { class: "badge inputs", "{command.inputs.len()} inputs" }
                    }
                }
                div { class: "card-actions",
                    button {
                        class: "icon-button",
                        aria_label: "Edit command",
                        onclick: {
                            let command = command.clone();
                            move |_| on_edit.call(command.clone())
                        },
                        "✎"
                    }
                    button {
                        class: "icon-button danger",
                        aria_label: "Delete command",
                        onclick: {
                            let id = command.id;
                            move |_| on_delete.call(id)
                        },
                        "×"
                    }
                }
            }
            h2 { "{command.name}" }
            if !command.description.is_empty() {
                p { class: "card-description", "{command.description}" }
            }
            details { class: "code-preview", open: command.kind == CommandKind::Command,
                summary {
                    if command.kind == CommandKind::Script { "View script" } else { "Command" }
                }
                pre {
                    if body.trim().is_empty() {
                        "Not configured for this operating system"
                    } else {
                        "{body}"
                    }
                }
            }
            button {
                class: "button run",
                disabled: body.trim().is_empty(),
                onclick: {
                    let command = command.clone();
                    move |_| on_run.call(command.clone())
                },
                span { "▶" }
                "Run"
            }
        }
    }
}

#[component]
fn CommandEditor(
    command: RegisteredCommand,
    on_save: EventHandler<RegisteredCommand>,
    on_cancel: EventHandler<()>,
) -> Element {
    let mut draft = use_signal(|| command);
    let mut error = use_signal(String::new);
    let script_mode = draft.read().kind == CommandKind::Script;

    rsx! {
        div { class: "modal-backdrop", role: "presentation",
            section { class: "modal editor-modal", role: "dialog", aria_modal: "true", aria_label: "Command editor",
                header { class: "modal-header",
                    div {
                        p { class: "eyebrow", "COMMAND DEFINITION" }
                        h2 { if draft.read().name.is_empty() { "New command" } else { "Edit command" } }
                    }
                    button { class: "icon-button", onclick: move |_| on_cancel.call(()), "×" }
                }
                form {
                    id: "editor-form",
                    class: "modal-body",
                    onsubmit: move |event| {
                        event.prevent_default();
                        let value = draft.read().clone();
                        if value.name.trim().is_empty() {
                            error.set("A command name is required.".into());
                        } else if value.bodies.linux.trim().is_empty()
                            && value.bodies.macos.trim().is_empty()
                            && value.bodies.windows.trim().is_empty()
                        {
                            error.set("Configure at least one platform command or script.".into());
                        } else {
                            on_save.call(value);
                        }
                    },
                    div { class: "form-grid two",
                        label { class: "field",
                            span { "Name" }
                            input {
                                value: "{draft.read().name}",
                                placeholder: "Update system packages",
                                oninput: move |event| draft.write().name = event.value()
                            }
                        }
                        label { class: "field",
                            span { "Privilege" }
                            select {
                                onchange: move |event| {
                                    draft.write().privilege = if event.value() == "root" {
                                        Privilege::Root
                                    } else {
                                        Privilege::Normal
                                    };
                                },
                                option { value: "normal", selected: draft.read().privilege == Privilege::Normal, "Normal" }
                                option { value: "root", selected: draft.read().privilege == Privilege::Root, "Root / Administrator" }
                            }
                        }
                    }
                    label { class: "field",
                        span { "Description" }
                        textarea {
                            rows: "2",
                            value: "{draft.read().description}",
                            placeholder: "What does this command do?",
                            oninput: move |event| draft.write().description = event.value()
                        }
                    }
                    fieldset { class: "segmented-field",
                        legend { "Type" }
                        label {
                            input {
                                r#type: "radio",
                                name: "kind",
                                checked: !script_mode,
                                onchange: move |_| draft.write().kind = CommandKind::Command
                            }
                            "Single command"
                        }
                        label {
                            input {
                                r#type: "radio",
                                name: "kind",
                                checked: script_mode,
                                onchange: move |_| draft.write().kind = CommandKind::Script
                            }
                            "Whole script"
                        }
                    }
                    p { class: "hint",
                        "Use {{input_key}} where prompted input should be inserted. Values are shell-escaped before execution."
                    }
                    div { class: "platform-editors",
                        BodyField {
                            label: (if script_mode { "Linux Bash script" } else { "Linux command" }).to_string(),
                            multiline: script_mode,
                            value: draft.read().bodies.linux.clone(),
                            on_change: move |value| draft.write().bodies.linux = value
                        }
                        BodyField {
                            label: (if script_mode { "macOS Bash script" } else { "macOS command" }).to_string(),
                            multiline: script_mode,
                            value: draft.read().bodies.macos.clone(),
                            on_change: move |value| draft.write().bodies.macos = value
                        }
                        BodyField {
                            label: (if script_mode { "Windows PowerShell script" } else { "Windows PowerShell command" }).to_string(),
                            multiline: script_mode,
                            value: draft.read().bodies.windows.clone(),
                            on_change: move |value| draft.write().bodies.windows = value
                        }
                    }
                    div { class: "section-heading",
                        div {
                            h3 { "Command inputs" }
                            p { "Users will be prompted for these values before the command runs." }
                        }
                        button {
                            class: "button ghost small",
                            r#type: "button",
                            onclick: move |_| draft.write().inputs.push(CommandInput::default()),
                            "＋ Add input"
                        }
                    }
                    if draft.read().inputs.is_empty() {
                        p { class: "inline-empty", "No inputs configured." }
                    }
                    for index in 0..draft.read().inputs.len() {
                        InputEditor {
                            key: "{index}",
                            index,
                            input: draft.read().inputs[index].clone(),
                            on_change: move |input| draft.write().inputs[index] = input,
                            on_remove: move |_| {
                                draft.write().inputs.remove(index);
                            }
                        }
                    }
                    if !error().is_empty() {
                        p { class: "form-error", "{error}" }
                    }
                }
                footer { class: "modal-footer",
                    button { class: "button ghost", onclick: move |_| on_cancel.call(()), "Cancel" }
                    button {
                        class: "button primary",
                        r#type: "submit",
                        form: "editor-form",
                        "Save command"
                    }
                }
            }
        }
    }
}

#[component]
fn BodyField(
    label: String,
    multiline: bool,
    value: String,
    on_change: EventHandler<String>,
) -> Element {
    rsx! {
        label { class: "field",
            span { "{label}" }
            if multiline {
                textarea {
                    class: "code-input",
                    rows: "7",
                    value,
                    placeholder: "#!/usr/bin/env bash",
                    oninput: move |event| on_change.call(event.value())
                }
            } else {
                input {
                    class: "code-input",
                    value,
                    placeholder: "echo Hello",
                    oninput: move |event| on_change.call(event.value())
                }
            }
        }
    }
}

#[component]
fn InputEditor(
    index: usize,
    input: CommandInput,
    on_change: EventHandler<CommandInput>,
    on_remove: EventHandler<()>,
) -> Element {
    let mut value = use_signal(|| input);
    rsx! {
        div { class: "input-definition",
            div { class: "input-number", "{index + 1}" }
            label { class: "field",
                span { "Key" }
                input {
                    value: "{value.read().key}",
                    placeholder: "directory",
                    oninput: move |event| {
                        value.write().key = event.value();
                        on_change.call(value.read().clone());
                    }
                }
            }
            label { class: "field",
                span { "Label" }
                input {
                    value: "{value.read().label}",
                    placeholder: "Backup directory",
                    oninput: move |event| {
                        value.write().label = event.value();
                        on_change.call(value.read().clone());
                    }
                }
            }
            label { class: "field",
                span { "Type" }
                select {
                    onchange: move |event| {
                        value.write().kind = match event.value().as_str() {
                            "number" => InputKind::Number,
                            "path" => InputKind::Path,
                            "secret" => InputKind::Secret,
                            _ => InputKind::Text,
                        };
                        on_change.call(value.read().clone());
                    },
                    for kind in [InputKind::Text, InputKind::Number, InputKind::Path, InputKind::Secret] {
                        option {
                            value: "{kind.label().to_lowercase()}",
                            selected: value.read().kind == kind,
                            "{kind.label()}"
                        }
                    }
                }
            }
            label { class: "check-field",
                input {
                    r#type: "checkbox",
                    checked: value.read().required,
                    onchange: move |event| {
                        value.write().required = event.checked();
                        on_change.call(value.read().clone());
                    }
                }
                "Required"
            }
            button { class: "icon-button danger", r#type: "button", onclick: move |_| on_remove.call(()), "×" }
        }
    }
}

#[derive(Clone, Debug)]
struct RunRequest {
    command: RegisteredCommand,
    values: HashMap<String, String>,
    password: Option<String>,
}

#[component]
fn RunDialog(
    command: RegisteredCommand,
    running: bool,
    on_run: EventHandler<RunRequest>,
    on_cancel: EventHandler<()>,
) -> Element {
    let mut values = use_signal(HashMap::<String, String>::new);
    let mut password = use_signal(String::new);
    let needs_password = cfg!(target_os = "linux") && command.privilege == Privilege::Root;

    rsx! {
        div { class: "modal-backdrop",
            section { class: "modal run-modal", role: "dialog", aria_modal: "true",
                header { class: "modal-header",
                    div {
                        p { class: "eyebrow", "{command.privilege.label()}" }
                        h2 { "Run {command.name}?" }
                    }
                    button { class: "icon-button", onclick: move |_| on_cancel.call(()), "×" }
                }
                form {
                    id: "run-form",
                    class: "modal-body",
                    onsubmit: {
                        let command = command.clone();
                        move |event| {
                            event.prevent_default();
                            on_run.call(RunRequest {
                                command: command.clone(),
                                values: values.read().clone(),
                                password: needs_password.then(|| password()),
                            })
                        }
                    },
                    for input in command.inputs.clone() {
                        label { class: "field",
                            span {
                                "{input.label}"
                                if input.required { sup { " *" } }
                            }
                            input {
                                r#type: if input.kind == InputKind::Secret { "password" } else if input.kind == InputKind::Number { "number" } else { "text" },
                                value: values.read().get(&input.key).cloned().or(input.default_value.clone()).unwrap_or_default(),
                                placeholder: "{input.kind.label()}",
                                oninput: {
                                    let key = input.key.clone();
                                    move |event| {
                                        values.write().insert(key.clone(), event.value());
                                    }
                                }
                            }
                        }
                    }
                    if needs_password {
                        div { class: "security-callout",
                            strong { "Linux sudo authentication" }
                            p { "The password is sent only to sudo through stdin and is cleared from memory after use. It is never saved." }
                        }
                        label { class: "field",
                            span { "Root password" }
                            input {
                                r#type: "password",
                                value: "{password}",
                                autocomplete: "current-password",
                                oninput: move |event| password.set(event.value())
                            }
                        }
                    } else if command.privilege == Privilege::Root {
                        div { class: "security-callout",
                            strong { "Administrator approval required" }
                            p { "Your operating system will display its native authorization prompt." }
                        }
                    }
                }
                footer { class: "modal-footer",
                    button { class: "button ghost", onclick: move |_| on_cancel.call(()), "Cancel" }
                    button {
                        class: "button primary",
                        r#type: "submit",
                        form: "run-form",
                        disabled: running || (needs_password && password().is_empty()),
                        "Run now"
                    }
                }
            }
        }
    }
}

#[component]
fn OutputPanel(
    result: ExecutionOutput,
    running: bool,
    on_cancel: EventHandler<()>,
    on_close: EventHandler<()>,
) -> Element {
    rsx! {
        section { class: "output-panel",
            header {
                div {
                    span { class: if running { "result-status" } else if result.success() { "result-status success" } else { "result-status error" },
                        if running { "Running" } else if result.success() { "Completed" } else { "Failed" }
                    }
                    if !running {
                        span { class: "exit-code", "Exit code: {result.exit_code.map(|code| code.to_string()).unwrap_or_else(|| \"unknown\".into())}" }
                    }
                }
                div {
                    if running {
                        button { class: "button danger-button small", onclick: move |_| on_cancel.call(()), "Cancel process" }
                    } else {
                        button { class: "icon-button", onclick: move |_| on_close.call(()), "×" }
                    }
                }
            }
            if !result.stdout.is_empty() {
                h3 { "Output" }
                pre { "{result.stdout}" }
            }
            if !result.stderr.is_empty() {
                h3 { "Errors / details" }
                pre { class: "stderr", "{result.stderr}" }
            }
            if result.stdout.is_empty() && result.stderr.is_empty() {
                p { class: "inline-empty", "The command produced no output." }
            }
        }
    }
}

#[component]
fn ConfirmDialog(
    title: String,
    message: String,
    on_confirm: EventHandler<()>,
    on_cancel: EventHandler<()>,
) -> Element {
    rsx! {
        div { class: "modal-backdrop",
            section { class: "modal confirm-modal", role: "alertdialog", aria_modal: "true",
                header { class: "modal-header", h2 { "{title}" } }
                div { class: "modal-body", p { "{message}" } }
                footer { class: "modal-footer",
                    button { class: "button ghost", onclick: move |_| on_cancel.call(()), "Cancel" }
                    button { class: "button danger-button", onclick: move |_| on_confirm.call(()), "Delete" }
                }
            }
        }
    }
}
