use super::*;
use crate::{auth::ai, native::dialog, toolbox::approve};
use veyra_i18n::tr;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING;
use zeroize::{Zeroize, Zeroizing};

impl Desk {
    pub(super) fn ai_editor(&self) -> bool {
        matches!(
            self.kind,
            AiSettings
                | Project(crate::projects::Action::Configure)
                | Ops(crate::toolbox::Action::RequestNames)
                | Ask(assistant::Action::Configure | assistant::Action::Commands)
        )
    }
    pub(super) fn api_defaults(&mut self) {
        self.saved_api = None;
        if self.ai_editor()
            && let Ok(Some(provider)) = ai::load()
        {
            self.edit[0] = provider.url.clone();
            self.edit[1] = provider.model;
            self.saved_api = Some(provider.url);
        }
    }
    fn matches_saved_url(&self) -> bool {
        self.saved_api.as_deref() == Some(self.edit[0].trim())
    }
    pub(super) fn ai_key_label(&self) -> &'static str {
        if self.edit[2].is_empty() && self.matches_saved_url() {
            tr!("Ключ сохранён в Windows · введите новый для замены")
        } else if self.kind == AiSettings {
            tr!("Ключ API · хранить в Windows для этого URL")
        } else if self.saved_api.is_some() && !self.matches_saved_url() {
            tr!("Другой URL · сохранённый ключ не используется")
        } else {
            tr!("Ключ API · разовый, пока не нажмёте «Запомнить»")
        }
    }
    pub(super) fn take_ai_key(&mut self) -> Result<Zeroizing<String>, String> {
        let typed = Zeroizing::new(std::mem::take(&mut self.edit[2]));
        if !typed.is_empty() || !self.matches_saved_url() {
            return Ok(typed);
        }
        ai::load()?
            .filter(|entry| entry.url == self.edit[0].trim())
            .map(|entry| entry.key)
            .ok_or_else(|| tr!("Сохранённый ключ изменился. Откройте настройки заново.").into())
    }
}

impl Workspace {
    pub(super) fn ai_settings(&mut self, action: Act, editor: bool) {
        let d = &mut self.desk;

        if action == AiSettings {
            d.edit(
                AiSettings,
                vec![
                    crate::assistant::DEFAULT_URL.into(),
                    crate::assistant::DEFAULT_MODEL.into(),
                    String::with_capacity(16384),
                ],
            );
            d.edit_idx = 2;
            return;
        }
        if !editor || !d.ai_editor() {
            return;
        }
        d.panel = Some(Panel::Editor);
        let forget = action == ForgetAiKey;
        let result = if forget {
            if !approve(
                self.hwnd,
                tr!(
                    "Удалить сохранённый ключ ИИ из диспетчера учётных данных Windows? Это затронет все вкладки VeyShell."
                ),
            ) {
                return;
            }
            ai::forget()
        } else {
            if d.saved_api.is_some()
                && !d.edit[2].is_empty()
                && !approve(
                    self.hwnd,
                    tr!("Заменить сохранённый ключ и настройки API для всех вкладок VeyShell?"),
                )
            {
                return;
            }
            d.take_ai_key()
                .and_then(|key| ai::Provider::new(d.edit[0].trim(), d.edit[1].trim(), key))
                .and_then(|provider| ai::save(&provider))
        };
        if let Err(message) = result {
            dialog(self.hwnd, &message, MB_ICONWARNING);
            return;
        }
        d.edit[2].zeroize();
        d.edit[2].reserve_exact(4 * 4096);
        d.saved_api = (!forget).then(|| d.edit[0].trim().to_owned());
        for t in &mut self.tabs {
            t.assistant.clear_preview();
        }
        if d.kind == AiSettings {
            let notice = if forget {
                tr!("Ключ ИИ удалён из Windows.")
            } else {
                tr!("Настройки API сохранены в Windows.")
            };
            d.info(notice);
        }
    }
}

impl Frame<'_> {
    pub(super) fn ai_key_control(&self, r: Rect) {
        let d = self.d;
        if d.saved_api.is_some() && (d.edit[2].is_empty() || d.kind == AiSettings) {
            self.button(r, ForgetAiKey, tr!("Забыть ключ"), "delete", false);
        } else if d.kind != AiSettings {
            self.button(r, SaveAiKey, tr!("Запомнить в Windows"), "key", false);
        } else {
            self.small(r, tr!("Для всех вкладок VeyShell"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_key_overrides_storage_and_never_follows_url_edits() {
        let mut d = Desk::new();
        d.kind = AiSettings;
        let url = "https://example.invalid/v1/complete";
        d.saved_api = Some(url.into());
        d.edit = vec![url.into(), "model".into(), "one-shot".into()];
        assert!(d.matches_saved_url());
        assert_eq!(d.take_ai_key().unwrap().as_str(), "one-shot");
        assert!(d.edit[2].is_empty());
        for other in [
            "https://example.invalid/v2/complete",
            "https://example.invalid:8000/v1/complete",
            "https://other.invalid/v1/complete",
            "http://127.0.0.1/test",
        ] {
            d.edit[0] = other.into();
            assert!(d.take_ai_key().unwrap().is_empty());
        }
    }
}
