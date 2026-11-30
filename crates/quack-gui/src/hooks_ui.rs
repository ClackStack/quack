//! Declarative hook setup draft state and custom MCP env/header binding models.

use std::collections::{BTreeMap, HashSet};

use quack_protocol::{
    HookConnection, HookConnectionDraft, HookCredentialChange, HookDescriptor, HookField,
    HookPreset, HookSetupInfo, KeySource, McpSecretValue, SecretText,
};

/// How one secret field on a hook connection should be updated on save.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HookSecretMode {
    #[default]
    Keep,
    Replace,
    Remove,
    Env,
    File,
    Keyring,
    Cmd,
}

impl HookSecretMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Keep => "Keep",
            Self::Replace => "Replace",
            Self::Remove => "Remove",
            Self::Env => "env:",
            Self::File => "file:",
            Self::Keyring => "keyring:",
            Self::Cmd => "cmd:",
        }
    }

    pub fn external_source(self) -> Option<&'static str> {
        match self {
            Self::Env => Some("env"),
            Self::File => Some("file"),
            Self::Keyring => Some("keyring"),
            Self::Cmd => Some("cmd"),
            _ => None,
        }
    }
}

/// Editable draft for one secret field on a hook connection.
#[derive(Debug, Clone, Default)]
pub struct HookSecretDraft {
    pub existing: Option<KeySource>,
    pub mode: HookSecretMode,
    pub value: String,
}

impl HookSecretDraft {
    pub fn to_change(&self) -> HookCredentialChange {
        match self.mode {
            HookSecretMode::Keep => HookCredentialChange::Keep,
            HookSecretMode::Remove => HookCredentialChange::Remove,
            HookSecretMode::Replace => {
                if self.value.trim().is_empty() {
                    HookCredentialChange::Keep
                } else {
                    HookCredentialChange::Replace {
                        value: SecretText(self.value.clone()),
                    }
                }
            }
            mode => {
                if let Some(src) = mode.external_source() {
                    HookCredentialChange::External {
                        source: src.to_owned(),
                        location: SecretText(self.value.trim().to_owned()),
                    }
                } else {
                    HookCredentialChange::Keep
                }
            }
        }
    }
}

/// Editable draft for one hook connection.
#[derive(Debug, Clone)]
pub struct HookConnDraftState {
    pub id: String,
    pub preset: String,
    pub enabled: bool,
    pub values: BTreeMap<String, String>,
    pub credentials: BTreeMap<String, HookSecretDraft>,
}

impl HookConnDraftState {
    pub fn to_protocol_draft(&self) -> HookConnectionDraft {
        let mut creds = BTreeMap::new();
        for (k, draft) in &self.credentials {
            let change = draft.to_change();
            if change != HookCredentialChange::Keep {
                creds.insert(k.clone(), change);
            }
        }
        HookConnectionDraft {
            connection: HookConnection {
                id: self.id.clone(),
                preset: self.preset.clone(),
                enabled: self.enabled,
                values: self.values.clone(),
            },
            credentials: creds,
        }
    }
}

/// Full interactive state for configuring one hook's connections & credentials.
#[derive(Debug, Default)]
pub struct HookSetupState {
    pub hook_id: String,
    pub request_seq: u64,
    pub active_request: Option<u64>,
    pub loading: bool,
    pub saving: bool,
    pub checking_request: Option<u64>,
    pub check_result: Option<(String, String)>,
    pub error: Option<String>,
    pub note: Option<String>,
    pub info: Option<HookSetupInfo>,
    pub connections: Vec<HookConnDraftState>,
    pub removed_ids: HashSet<String>,
    pub selected_conn: Option<usize>,
    pub show_advanced: bool,
    pub sample_url: String,
}

impl HookSetupState {
    pub fn next_request(&mut self) -> u64 {
        self.request_seq = self.request_seq.wrapping_add(1).max(1);
        self.request_seq
    }

    pub fn begin_inspect(&mut self, hook_id: String) -> u64 {
        let req = self.next_request();
        self.hook_id = hook_id;
        self.active_request = Some(req);
        self.loading = true;
        self.saving = false;
        self.checking_request = None;
        self.check_result = None;
        self.error = None;
        self.note = None;
        self.info = None;
        self.connections.clear();
        self.removed_ids.clear();
        self.selected_conn = None;
        self.show_advanced = false;
        self.sample_url.clear();
        req
    }

    pub fn load_info(&mut self, info: HookSetupInfo, note: Option<String>) {
        self.loading = false;
        self.saving = false;
        self.error = info.problem.clone();
        self.note = note;
        self.connections = info
            .connections
            .iter()
            .map(|ci| {
                let mut credentials = BTreeMap::new();
                for field in &info.descriptor.fields {
                    if field.kind == "secret" {
                        let existing = ci.credentials.get(&field.id).cloned();
                        let mode = if existing.is_some() {
                            HookSecretMode::Keep
                        } else {
                            HookSecretMode::Replace
                        };
                        credentials.insert(
                            field.id.clone(),
                            HookSecretDraft {
                                existing,
                                mode,
                                value: String::new(),
                            },
                        );
                    }
                }
                HookConnDraftState {
                    id: ci.connection.id.clone(),
                    preset: ci.connection.preset.clone(),
                    enabled: ci.connection.enabled,
                    values: ci.connection.values.clone(),
                    credentials,
                }
            })
            .collect();
        if self
            .selected_conn
            .is_none_or(|i| i >= self.connections.len())
        {
            self.selected_conn = (!self.connections.is_empty()).then_some(0);
        }
        if self.sample_url.is_empty()
            && let Some(idx) = self.selected_conn
            && let Some(conn) = self.connections.get(idx)
            && let Some(base) = conn.values.get(&info.descriptor.scope_field)
        {
            self.sample_url = base.clone();
        }
        self.info = Some(info);
    }

    pub fn add_from_preset(&mut self, preset_id: &str) {
        let Some(info) = &self.info else {
            return;
        };
        let preset = info.descriptor.presets.iter().find(|p| p.id == preset_id);
        let base_id = if preset_id.is_empty() {
            "connection"
        } else {
            preset_id
        };
        let mut id = base_id.to_owned();
        let mut n = 2usize;
        while self.connections.iter().any(|c| c.id == id) || self.removed_ids.contains(&id) {
            id = format!("{base_id}-{n}");
            n += 1;
        }

        let mut values = BTreeMap::new();
        for field in &info.descriptor.fields {
            if field.kind != "secret" && !field.default.is_empty() {
                values.insert(field.id.clone(), field.default.clone());
            }
        }
        if let Some(p) = preset {
            for (k, v) in &p.values {
                values.insert(k.clone(), v.clone());
            }
            apply_derived(p, &mut values);
        }

        let mut credentials = BTreeMap::new();
        for field in &info.descriptor.fields {
            if field.kind == "secret" {
                credentials.insert(
                    field.id.clone(),
                    HookSecretDraft {
                        existing: None,
                        mode: HookSecretMode::Replace,
                        value: String::new(),
                    },
                );
            }
        }

        if let Some(base) = values.get(&info.descriptor.scope_field)
            && !base.is_empty()
        {
            self.sample_url = base.clone();
        }

        self.connections.push(HookConnDraftState {
            id,
            preset: preset_id.to_owned(),
            enabled: true,
            values,
            credentials,
        });
        self.selected_conn = Some(self.connections.len() - 1);
        self.check_result = None;
    }

    pub fn remove_selected(&mut self) {
        let Some(idx) = self.selected_conn else {
            return;
        };
        if idx < self.connections.len() {
            let removed = self.connections.remove(idx);
            self.removed_ids.insert(removed.id);
            if self.connections.is_empty() {
                self.selected_conn = None;
            } else {
                self.selected_conn = Some(idx.min(self.connections.len() - 1));
            }
            self.check_result = None;
        }
    }

    pub fn update_field_value(&mut self, field_id: &str, value: String) {
        let Some(idx) = self.selected_conn else {
            return;
        };
        let preset_clone = self.info.as_ref().and_then(|info| {
            let pid = &self.connections.get(idx)?.preset;
            info.descriptor
                .presets
                .iter()
                .find(|p| p.id == *pid)
                .cloned()
        });
        let scope_field = self
            .info
            .as_ref()
            .map(|i| i.descriptor.scope_field.clone())
            .unwrap_or_default();

        if let Some(conn) = self.connections.get_mut(idx) {
            conn.values.insert(field_id.to_owned(), value);
            if let Some(p) = preset_clone {
                apply_derived(&p, &mut conn.values);
            }
            if field_id == scope_field
                && let Some(v) = conn.values.get(&scope_field)
            {
                self.sample_url = v.clone();
            }
        }
    }

    pub fn build_drafts(&self) -> Vec<HookConnectionDraft> {
        self.connections
            .iter()
            .map(HookConnDraftState::to_protocol_draft)
            .collect()
    }
}

/// Expand `{field}` templates defined by a preset's `derived` map.
pub fn apply_derived(preset: &HookPreset, values: &mut BTreeMap<String, String>) {
    for (target, template) in &preset.derived {
        let mut rendered = template.clone();
        for (k, v) in values.iter() {
            let needle = format!("{{{k}}}");
            let trimmed = v.trim_end_matches('/');
            if rendered.contains(&needle) {
                rendered = rendered.replace(&needle, trimmed);
            }
        }
        if !rendered.contains('{') {
            values.insert(target.clone(), rendered);
        }
    }
}

/// Return whether a field is currently visible/relevant given `show_advanced` and `required_when`.
pub fn field_visible(field: &HookField, conn: &HookConnDraftState, show_advanced: bool) -> bool {
    if !field.required_when.is_empty() {
        let satisfied = field.required_when.iter().all(|(k, allowed)| {
            let cur = conn.values.get(k).map(String::as_str).unwrap_or("");
            allowed.iter().any(|a| a == cur)
        });
        if !satisfied {
            return false;
        }
    }
    !field.advanced || show_advanced
}

/// Effective choices for a choice field (preset overrides take precedence over descriptor defaults).
pub fn field_choices<'a>(
    field: &'a HookField,
    descriptor: &'a HookDescriptor,
    preset_id: &str,
) -> &'a [String] {
    if let Some(p) = descriptor.presets.iter().find(|p| p.id == preset_id)
        && let Some(c) = p.choices.get(&field.id)
        && !c.is_empty()
    {
        return c.as_slice();
    }
    field.choices.as_slice()
}

/// Human-readable label for a [`KeySource`].
pub fn format_key_source(src: &KeySource) -> String {
    match src {
        KeySource::Keyring { name } => format!("keyring:{name}"),
        KeySource::Env { var } => format!("env:{var}"),
        KeySource::File { path } => format!("file:{path}"),
        KeySource::Cmd => "cmd".to_owned(),
        KeySource::Value => "inline value".to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Full Custom MCP Server Env / Header Bindings
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum McpBindingKind {
    #[default]
    Env,
    Keyring,
    Plain,
    Keep,
}

impl McpBindingKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Env => "env var",
            Self::Keyring => "keyring",
            Self::Plain => "literal",
            Self::Keep => "keep existing",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Env => Self::Keyring,
            Self::Keyring => Self::Plain,
            Self::Plain => Self::Env,
            Self::Keep => Self::Env,
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct McpBindingRow {
    pub key: String,
    pub kind: McpBindingKind,
    pub value: String,
    /// Optional format template for `Env` bindings (e.g. `"Bearer {}"`).
    pub format: String,
}

impl std::fmt::Debug for McpBindingRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpBindingRow")
            .field("key", &self.key)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl McpBindingRow {
    pub fn to_secret_value(&self) -> Option<(String, McpSecretValue)> {
        let k = self.key.trim();
        let v = self.value.trim();
        if k.is_empty() || (v.is_empty() && self.kind != McpBindingKind::Keep) {
            return None;
        }
        let secret = match self.kind {
            McpBindingKind::Keep => McpSecretValue::Keep,
            McpBindingKind::Env => McpSecretValue::Env {
                env: v.to_owned(),
                format: (!self.format.trim().is_empty()).then(|| self.format.trim().to_owned()),
            },
            McpBindingKind::Keyring => McpSecretValue::Keyring {
                keyring: v.to_owned(),
            },
            McpBindingKind::Plain => McpSecretValue::Plain {
                value: SecretText(self.value.clone()),
            },
        };
        Some((k.to_owned(), secret))
    }

    fn existing(key: String, source: quack_config::Secret) -> Self {
        use quack_config::Secret;

        let (kind, value, format) = match source {
            Secret::Env { env, format } => (McpBindingKind::Env, env, format.unwrap_or_default()),
            Secret::Keyring { keyring } => (McpBindingKind::Keyring, keyring, String::new()),
            _ => (McpBindingKind::Keep, String::new(), String::new()),
        };
        Self {
            key,
            kind,
            value,
            format,
        }
    }
}

#[derive(Debug, Clone)]
pub struct McpEditor {
    pub scope: quack_protocol::WriteScope,
    pub description: String,
    pub command: String,
    pub args: String,
    pub cwd: String,
    pub url: String,
    pub sandbox: Option<bool>,
    pub env: Vec<McpBindingRow>,
    pub headers: Vec<McpBindingRow>,
}

impl McpEditor {
    pub fn load(config: &quack_config::Loaded, id: &str) -> Result<Self, String> {
        use quack_config::{ItemState, LayerKind, McpServerFile};
        use quack_protocol::WriteScope;

        let item = quack_config::load_mcp(config)
            .into_iter()
            .find(|item| item.id == id)
            .ok_or_else(|| format!("MCP server {id} was removed"))?;
        let scope = match item.layer {
            LayerKind::User => WriteScope::User,
            LayerKind::Project if config.project == quack_config::ProjectStatus::Trusted => {
                WriteScope::Project
            }
            _ => {
                return Err(
                    "Only user servers and servers in trusted projects can be edited here".into(),
                );
            }
        };
        if item.path.file_stem().and_then(|stem| stem.to_str()) != Some(id) {
            return Err(
                "The server ID differs from its filename · edit the TOML file directly".into(),
            );
        }
        let file = match item.state {
            ItemState::Loaded(file) => file,
            _ => quack_config::read_item_file::<McpServerFile>(&item.path)
                .ok_or_else(|| "Could not read the server file · check its TOML".to_owned())?,
        };
        file.transport()?;
        Ok(Self {
            scope,
            description: file.description,
            command: file.command,
            args: serde_json::to_string(&file.args).map_err(|err| err.to_string())?,
            cwd: file.cwd,
            url: file.url,
            sandbox: file.sandbox,
            env: file
                .env
                .into_iter()
                .map(|(key, value)| McpBindingRow::existing(key, value))
                .collect(),
            headers: file
                .headers
                .into_iter()
                .map(|(key, value)| McpBindingRow::existing(key, value))
                .collect(),
        })
    }
}
