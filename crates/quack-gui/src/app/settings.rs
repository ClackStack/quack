use std::path::PathBuf;

use iced::Task;
use quack_protocol::{Op, WriteScope};

use super::QuackApp;
use crate::TabId;
use crate::appinfo::SettingControl;
use crate::desktop;
use crate::domain::{SettingsSection, format_toml_string_array};
use crate::messages::Message;

impl QuackApp {
    pub(super) fn set_settings_section(&mut self, section: SettingsSection) -> Task<Message> {
        self.forms.settings_section = section;
        self.forms.settings_query.clear();
        Task::none()
    }

    pub(super) fn settings_query_changed(&mut self, query: String) -> Task<Message> {
        self.forms.settings_query = query;
        Task::none()
    }

    pub(super) fn settings_scope_changed(&mut self, scope: WriteScope) -> Task<Message> {
        self.forms.settings_scope = Some(scope);
        Task::none()
    }

    pub(super) fn settings_draft_changed(&mut self, key: String, value: String) -> Task<Message> {
        self.forms.settings_drafts.insert(key, value);
        Task::none()
    }

    pub(super) fn settings_save_row(&mut self, key: String) -> Task<Message> {
        let Some(mut value) = self.forms.settings_drafts.get(&key).cloned() else {
            return Task::none();
        };
        if matches!(
            self.setting_control(&key),
            Some(SettingControl::Text(_) | SettingControl::Folder(_))
        ) {
            value = toml::Value::String(value).to_string();
        }
        self.settings_save_value(key, value)
    }

    pub(super) fn settings_save_value(&mut self, key: String, value: String) -> Task<Message> {
        self.forms.settings_drafts.remove(&key);
        let reload = matches!(key.as_str(), "updates.check" | "catalog.refresh");
        self.send_active_op(Op::SaveSetting {
            key,
            value,
            scope: self.forms.settings_scope(),
        });
        if reload {
            self.send_active_op(Op::ReloadConfig);
        }
        Task::none()
    }

    pub(super) fn settings_browse(&self, key: String, path: &str) -> Task<Message> {
        let Some(tab) = self.active_tab else {
            return Task::none();
        };
        let expanded = quack_config::expand_home(path, &|k| std::env::var_os(k));
        let directory = expanded.is_dir().then_some(expanded);
        Task::perform(
            desktop::dialog::pick_folder("Choose a folder", directory),
            move |result| Message::SettingsFolderPicked(tab, key.clone(), result),
        )
    }

    pub(super) fn settings_folder_picked(
        &mut self,
        tab: TabId,
        key: String,
        result: Result<Option<PathBuf>, String>,
    ) -> Task<Message> {
        match result {
            Ok(Some(path)) if self.active_tab == Some(tab) => {
                self.settings_draft_changed(key, path.to_string_lossy().into_owned())
            }
            Ok(_) => Task::none(),
            Err(err) => {
                self.show_error_toast(err);
                Task::none()
            }
        }
    }

    pub(super) fn settings_list_add(&mut self, key: String) -> Task<Message> {
        if let Some(SettingControl::List(list)) = self.setting_control(&key)
            && let Some(item) = self.forms.settings_drafts.get(&key).map(|item| item.trim())
            && !item.is_empty()
        {
            let mut list = list.clone();
            list.push(item.to_owned());
            return self.settings_save_value(key, format_toml_string_array(&list));
        }
        Task::none()
    }

    pub(super) fn settings_list_remove(&mut self, key: String, item: &str) -> Task<Message> {
        let Some(SettingControl::List(list)) = self.setting_control(&key) else {
            return Task::none();
        };
        let remaining: Vec<_> = list
            .iter()
            .filter(|value| value.as_str() != item)
            .cloned()
            .collect();
        self.settings_save_value(key, format_toml_string_array(&remaining))
    }

    fn setting_control(&self, key: &str) -> Option<&SettingControl> {
        self.active_session()?
            .info
            .as_ref()?
            .settings
            .iter()
            .find(|row| row.key == key)
            .map(|row| &row.control)
    }
}
