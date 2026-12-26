use super::{
    tree::{Entry, Paths},
    *,
};
use futures_util::{StreamExt, stream};
use std::collections::HashMap;
use veyra_i18n::tr;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Move,
    Child,
    Existing,
    Skip,
}
pub(super) struct Plan(Vec<Action>);
fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}
impl Plan {
    pub fn skip(&self, i: usize) -> bool {
        self.0[i] == Action::Skip
    }
    pub fn new_node(&self, i: usize) -> bool {
        matches!(self.0[i], Action::Move | Action::Child)
    }
    pub async fn prepare(
        s: &Remote,
        job: &Record,
        tree: &[Entry],
        existing: Option<Entry>,
        task: &Transfer,
    ) -> Result<Self> {
        let mut actions = vec![Action::Child; tree.len()];
        let Some(root) = existing else {
            actions[0] = Action::Move;
            return Ok(Self(actions));
        };
        tr!(ensure!(
            job.spec.merge && root.is_dir() && tree[0].is_dir(),
            "Имя назначения уже занято"
        ));
        actions[0] = Action::Existing;
        let mut parents = HashMap::from([("", Action::Existing)]);
        let mut first = 1;
        while first < tree.len() {
            let depth = tree[first].path.split('/').count();
            let end = first
                + tree[first..]
                    .iter()
                    .take_while(|e| e.path.split('/').count() == depth)
                    .count();
            let mut work = vec![];
            for i in first..end {
                match parents[parent(&tree[i].path)] {
                    Action::Skip => actions[i] = Action::Skip,
                    Action::Existing => work.push(i),
                    _ => {}
                }
            }
            let mut pending = stream::iter(work)
                .map(|i| async move {
                    let p = job.paths(&tree[i].path, false)?;
                    let action = match tree::destination(s, &p, job.spec.upload).await? {
                        None => Action::Move,
                        Some(found) if found.is_dir() && tree[i].is_dir() => Action::Existing,
                        Some(_) => Action::Skip,
                    };
                    Ok::<_, anyhow::Error>((i, action))
                })
                .buffered(s.parallel);
            while let Some(row) = pending.next().await {
                task.ready().await?;
                let (i, a) = row?;
                actions[i] = a;
            }
            for i in first..end {
                if tree[i].is_dir() {
                    parents.insert(tree[i].path.as_str(), actions[i]);
                }
            }
            first = end;
        }
        Ok(Self(actions))
    }
    pub async fn publish(
        &self,
        s: &Remote,
        job: &Record,
        tree: &[Entry],
        resume: bool,
        task: &Transfer,
    ) -> Result<()> {
        if self.0[0] == Action::Move {
            move_one(s, job, "").await?;
        } else {
            for (i, e) in tree.iter().enumerate() {
                if self.0[i] == Action::Existing {
                    task.ready().await?;
                    let p = job.paths(&e.path, false)?;
                    tr!(ensure!(
                        tree::destination(s, &p, job.spec.upload)
                            .await?
                            .is_some_and(|v| v.is_dir()),
                        "Папка назначения изменилась · {}",
                        e.path
                    ));
                }
            }
            for (i, e) in tree.iter().enumerate() {
                if self.0[i] == Action::Move {
                    task.ready().await?;
                    move_one(s, job, &e.path)
                        .await
                        .with_context(|| tr!(format!("Не удалось добавить {}", e.path)))?;
                }
            }
            if resume {
                return tree::discard_tree(s, job, tree).await;
            }
            for (i, e) in tree.iter().enumerate().rev() {
                if self.0[i] == Action::Existing {
                    let Paths { local, remote } = job.paths(&e.path, true)?;
                    if job.spec.upload {
                        s.rmdir(remote).await?;
                    } else {
                        fs::remove_dir(local).await?;
                    }
                }
            }
        }
        job.forget()
    }
}
async fn move_one(s: &Remote, job: &Record, path: &str) -> Result<()> {
    let src = job.paths(path, true)?;
    let dest = job.paths(path, false)?;
    if job.spec.upload {
        free_name(s, &dest.remote).await?;
        s.rename(src.remote, dest.remote).await?;
    } else {
        move_local(src.local, dest.local).await?;
    }
    Ok(())
}
