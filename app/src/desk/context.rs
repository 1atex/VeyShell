use super::{Workspace, projects::server};
use veyra_i18n::tr;

pub(super) struct Summary {
    pub brief: String,
    pub message: String,
}

impl Workspace {
    pub(super) fn agent_context(&self) -> [Option<Summary>; 5] {
        let tab = &self.tabs[self.current];
        if !tab.is_online() {
            return Default::default();
        }
        let [metrics, docker, services, logs] = tab.monitor.summaries();
        let projects = &self.projects;
        let technology = projects
            .current(&server(tab))
            .and_then(|i| {
                projects
                    .snapshot
                    .as_ref()
                    .filter(|s| s.binding == projects.entries[i])
            })
            .and_then(|snapshot| {
                let hints = snapshot.hints();
                (!hints.is_empty()).then(|| Summary {
                    brief: hints.clone(),
                    message: tr!(format!(
                        "Проект · признаки технологий по SFTP · {hints} · {} с назад",
                        snapshot.when.elapsed().as_secs()
                    )),
                })
            });
        [metrics, docker, services, logs, technology]
    }
}
