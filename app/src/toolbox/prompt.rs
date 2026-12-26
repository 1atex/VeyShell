use veyra_i18n::tr;
use veyra_ssh::monitor::shell::Script;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Lagoon,
    Sage,
    Slate,
}

pub const STYLES: [Style; 3] = [Style::Lagoon, Style::Sage, Style::Slate];

pub struct Prompt {
    pub bash: bool,
    pub style: Style,
    pub git: bool,
    pub completion: bool,
    pub tools: bool,
}

impl Default for Prompt {
    fn default() -> Self {
        Self {
            bash: false,
            style: Style::Lagoon,
            git: true,
            completion: true,
            tools: true,
        }
    }
}

impl Prompt {
    pub fn shell(&self) -> &'static str {
        if self.bash { "bash" } else { "zsh" }
    }

    pub fn script(&self, remove: bool) -> Result<Script, String> {
        let template = include_str!("../../../presets/Prompt.sh");
        let body = template
            .find("set -euo pipefail")
            .ok_or(tr!("Не найден сценарий настройки оболочки."))?;
        let style = match self.style {
            Style::Lagoon => "lagoon",
            Style::Sage => "sage",
            Style::Slate => "slate",
        };
        let action = if remove { "remove" } else { "install" };
        Script::parse(&format!(
            "TARGET={}\nSTYLE={style}\nACTION={action}\nBRANCH={}\nCOMPLETION={}\nTOOLS={}\n\n{}",
            self.shell(),
            self.git as u8,
            self.completion as u8,
            self.tools as u8,
            &template[body..],
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_options_only_change_header() {
        let base = Prompt::default().script(false).unwrap();
        let body = base.text().split_once("\n\n").unwrap().1;
        assert!(base.text().starts_with(
            "TARGET=zsh\nSTYLE=lagoon\nACTION=install\nBRANCH=1\nCOMPLETION=1\nTOOLS=1\n"
        ));
        assert!(body.starts_with("set -euo pipefail\n"));
        for (style, name) in STYLES.into_iter().zip(["lagoon", "sage", "slate"]) {
            let custom = Prompt {
                bash: true,
                style,
                git: false,
                completion: false,
                tools: false,
            };
            let script = custom.script(true).unwrap();
            let (header, rest) = script.text().split_once("\n\n").unwrap();
            assert_eq!(
                header,
                format!(
                    "TARGET=bash\nSTYLE={name}\nACTION=remove\nBRANCH=0\nCOMPLETION=0\nTOOLS=0"
                )
            );
            assert_eq!(body, rest);
        }
    }
}
