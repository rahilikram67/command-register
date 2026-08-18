use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Privilege {
    #[default]
    Normal,
    Root,
}

impl Privilege {
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Root => "Root / Administrator",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandKind {
    #[default]
    Command,
    Script,
}

impl CommandKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Command => "Command",
            Self::Script => "Script",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InputKind {
    #[default]
    Text,
    Number,
    Path,
    Secret,
}

impl InputKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Number => "Number",
            Self::Path => "Path",
            Self::Secret => "Secret",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct CommandInput {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub kind: InputKind,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct PlatformBodies {
    #[serde(default)]
    pub linux: String,
    #[serde(default)]
    pub macos: String,
    #[serde(default)]
    pub windows: String,
}

impl PlatformBodies {
    pub fn current(&self) -> &str {
        #[cfg(target_os = "linux")]
        return &self.linux;
        #[cfg(target_os = "macos")]
        return &self.macos;
        #[cfg(target_os = "windows")]
        return &self.windows;
        #[allow(unreachable_code)]
        ""
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RegisteredCommand {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub privilege: Privilege,
    #[serde(default)]
    pub kind: CommandKind,
    #[serde(default)]
    pub bodies: PlatformBodies,
    #[serde(default)]
    pub inputs: Vec<CommandInput>,
}

impl RegisteredCommand {
    pub fn blank(privilege: Privilege) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: String::new(),
            description: String::new(),
            privilege,
            kind: CommandKind::Command,
            bodies: PlatformBodies::default(),
            inputs: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct AppSettings {
    #[serde(default)]
    pub last_backup_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AppData {
    pub schema_version: u32,
    #[serde(default)]
    pub commands: Vec<RegisteredCommand>,
    #[serde(default)]
    pub settings: AppSettings,
}

impl Default for AppData {
    fn default() -> Self {
        Self {
            schema_version: 1,
            commands: Vec::new(),
            settings: AppSettings::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_data_round_trips() {
        let mut data = AppData::default();
        let mut command = RegisteredCommand::blank(Privilege::Root);
        command.name = "Update packages".into();
        command.bodies.linux = "apt update".into();
        data.commands.push(command);

        let encoded = serde_json::to_string(&data).unwrap();
        let decoded: AppData = serde_json::from_str(&encoded).unwrap();

        assert_eq!(decoded, data);
    }
}
