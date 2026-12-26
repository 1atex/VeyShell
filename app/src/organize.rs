use crate::{
    profiles::Profile,
    projects::api::{self, Endpoint},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::mpsc::{self, Receiver},
};
use veyra_i18n::tr;
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::PostMessageW,
};
use zeroize::Zeroizing;

const PAGE: usize = 24;
pub const MAX: usize = 480;
fn msg_invalid() -> &'static str {
    tr!("Ответ модели не прошёл проверку. Список серверов не изменён.")
}
fn msg_prompt() -> &'static str {
    tr!(
        r#"Упорядочь профили SSH. Верни только JSON вида {"items":[{"id":1,"name":"API A1","group":"Продакшен"}]}.
Для каждого id верни ровно одну запись. Используй в каждой строке только точные метки из name и group этого id через один пробел без повторов.
A с числом обозначает скрытое название или номер. Сохрани их различия. Предпочитай роль и номер в имени, проект или окружение в группе.
Для метки «Сервер» верни имя «Сервер», номер добавит клиент. Сохрани осмысленные группы.
Если данных мало, оставь пустую строку для сохранения исходного поля. Не добавляй других полей."#
    )
}

type Changes = Result<Vec<(Profile, Profile)>, String>;

pub struct Batch {
    system: &'static str,
    rows: Vec<Profile>,
    hints: Vec<Hint>,
    aliases: HashMap<String, String>,
    pages: Vec<String>,
}

#[derive(Serialize)]
struct Hint {
    id: usize,
    name: Vec<String>,
    group: Vec<String>,
    #[serde(skip)]
    local_number: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    items: Vec<Suggestion>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Suggestion {
    id: usize,
    name: String,
    group: String,
}

fn label(word: &str) -> Option<&'static str> {
    Some(match word {
        "production" | "prod" | "прод" | "продакшен" | "боевой" => {
            tr!("Продакшен")
        }
        "dev" | "development" | "разработка" => tr!("Разработка"),
        "test" | "testing" | "тест" | "тесты" | "qa" => tr!("Тесты"),
        "stage" | "staging" | "стейдж" | "предпрод" => tr!("Предпрод"),
        "demo" | "демо" => tr!("Демо"),
        "db" | "database" | "бд" | "база" => tr!("БД"),
        "pg" | "postgres" | "postgresql" => "PostgreSQL",
        "mysql" => "MySQL",
        "redis" => "Redis",
        "api" => "API",
        "web" | "веб" => tr!("Веб"),
        "app" | "приложение" => tr!("Приложение"),
        "front" | "frontend" | "фронтенд" => tr!("Фронтенд"),
        "back" | "backend" | "бэкенд" => tr!("Бэкенд"),
        "worker" | "воркер" => tr!("Воркер"),
        "proxy" | "прокси" => tr!("Прокси"),
        "vpn" => "VPN",
        "dns" => "DNS",
        "backup" | "бэкап" | "резерв" => tr!("Резерв"),
        "monitor" | "monitoring" | "мониторинг" => tr!("Мониторинг"),
        "mail" | "почта" => tr!("Почта"),
        "ci" => "CI",
        "docker" => "Docker",
        "k8s" | "kubernetes" => "Kubernetes",
        _ => return None,
    })
}

fn local_number(name: &str) -> Option<String> {
    let address = name.trim().rsplit('@').next()?;
    let ip = address
        .parse::<SocketAddr>()
        .map(|socket| socket.ip())
        .or_else(|_| address.trim_matches(['[', ']']).parse::<IpAddr>())
        .ok()?;
    Some(match ip {
        IpAddr::V4(v4) => v4.octets()[3].to_string(),
        IpAddr::V6(v6) => format!("{:x}", v6.segments()[7]),
    })
}

fn tokens(value: &str, user: &str, aliases: &mut HashMap<String, String>) -> Vec<String> {
    let mut result = Vec::new();
    let user = user.to_lowercase();
    for part in value.split_whitespace() {
        let host = part.rsplit('@').next().unwrap_or_default();
        if host.contains([':', '/', '\\']) || host.parse::<std::net::IpAddr>().is_ok() {
            continue;
        }
        let first = host.split('.').next().unwrap_or_default();
        for word in first
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
        {
            let lower = word.to_lowercase();
            if lower == user
                || matches!(
                    lower.as_str(),
                    "root" | "ssh" | "openssh" | "mobaxterm" | "личные" | "personal"
                )
            {
                continue;
            }
            let stem = word.trim_end_matches(|c: char| c.is_ascii_digit());
            let (known, private) = if let Some(known) = label(&lower) {
                (Some(known), "")
            } else if let Some(known) = label(&stem.to_lowercase()) {
                (Some(known), &word[stem.len()..])
            } else {
                (None, word)
            };
            if let Some(known) = known
                && !result.iter().any(|s| s == known)
            {
                result.push(known.into());
            }
            if !private.is_empty() {
                let next = aliases.len() + 1;
                let code = aliases
                    .entry(private.to_string())
                    .or_insert_with(|| format!("A{next}"));
                if !result.contains(code) {
                    result.push(code.clone());
                }
            }
        }
    }
    result
}

impl Batch {
    pub fn new(rows: Vec<Profile>) -> Result<Self, String> {
        if rows.is_empty() || rows.len() > MAX || !rows.iter().all(Profile::valid) {
            return Err(tr!(format!("Выберите от 1 до {MAX} корректных профилей.")));
        }
        let mut aliases = HashMap::new();
        let hints: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let local_number = local_number(&row.name);
                Hint {
                    id: i + 1,
                    name: if local_number.is_some() {
                        vec![tr!("Сервер").into()]
                    } else {
                        tokens(&row.name, &row.user, &mut aliases)
                    },
                    group: tokens(&row.group, &row.user, &mut aliases),
                    local_number,
                }
            })
            .collect();
        let pages = hints
            .chunks(PAGE)
            .map(|page| {
                serde_json::to_string(page)
                    .map_err(|_| tr!("Не удалось подготовить список профилей."))
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            system: msg_prompt(),
            rows,
            hints,
            aliases: aliases.into_iter().map(|(text, id)| (id, text)).collect(),
            pages,
        })
    }

    pub fn preview(&self) -> String {
        let note = if self.hints.iter().any(|h| h.local_number.is_some()) {
            tr!(" Для имён из IP клиент добавит последний сегмент адреса локально.")
        } else {
            ""
        };
        tr!(format!(
            "Профилей — {}. Запросов — {}. Частные названия заменены кодами.{note}\n\n{}\n\n{}",
            self.rows.len(),
            self.pages.len(),
            self.system,
            self.pages.join("\n\n")
        ))
    }

    pub fn start(
        self,
        hwnd: HWND,
        url: &str,
        model: &str,
        key: Zeroizing<String>,
    ) -> Result<Receiver<Changes>, String> {
        let system = self.system;
        let url = url.trim().to_owned();
        let model = model.trim().to_owned();
        let endpoint =
            move || Endpoint::parse(&url).ok_or(tr!("Проверьте HTTPS-адрес Chat Completions."));
        let key = endpoint()?.credentials(&model, key)?;
        let window = hwnd.0 as usize;
        let (send, recv) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("veyra-organize".into())
            .spawn(move || {
                let result = self.run(|page| {
                    let endpoint = endpoint()?;
                    let mut body = json!({"model":model,"messages":[
                        {"role":"system","content":system},
                        {"role":"user","content":page}
                    ]});
                    if endpoint.openai() {
                        body["store"] = json!(false);
                        body["max_completion_tokens"] = json!(4096);
                    }
                    api::complete(endpoint, key.clone(), body.to_string())
                });
                drop(key);
                if send.send(result).is_ok() {
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(window as *mut _)),
                            crate::NETWORK,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            })
            .map_err(|_| tr!("Не удалось запустить группировку."))?;
        Ok(recv)
    }

    fn run(&self, mut request: impl FnMut(&str) -> Result<api::Reply, String>) -> Changes {
        let mut proposed = self.rows.clone();
        for (page, hints) in self.pages.iter().zip(self.hints.chunks(PAGE)) {
            let answer = request(page)?;
            if !answer.is_final
                || answer.content.len() > 32 * 1024
                || !answer.content.trim_start().starts_with('{')
            {
                return Err(msg_invalid().into());
            }
            let mut reply: Response =
                serde_json::from_str(&answer.content).map_err(|_| msg_invalid())?;
            reply.items.sort_unstable_by_key(|r| r.id);
            if reply.items.len() != hints.len() {
                return Err(msg_invalid().into());
            }
            for (item, hint) in reply.items.into_iter().zip(hints) {
                if item.id != hint.id {
                    return Err(msg_invalid().into());
                }
                let row = &mut proposed[hint.id - 1];
                let available = || hint.name.iter().chain(&hint.group);
                let mut used = Vec::new();
                for (value, field) in [(&item.name, &mut row.name), (&item.group, &mut row.group)] {
                    if value.is_empty() {
                        continue;
                    }
                    let mut parts = Vec::new();
                    for token in value.split(' ') {
                        if used.contains(&token) || !available().any(|s| s == token) {
                            return Err(msg_invalid().into());
                        }
                        used.push(token);
                        parts.push(self.aliases.get(token).map_or(token, String::as_str));
                    }
                    *field = parts.join(" · ");
                }
                if !item.name.is_empty() {
                    if let Some(number) = &hint.local_number {
                        row.name.push_str(" · ");
                        row.name.push_str(number);
                    }
                    for code in &hint.name {
                        if !used.contains(&code.as_str())
                            && let Some(local) = self.aliases.get(code)
                        {
                            row.name.push_str(" · ");
                            row.name.push_str(local);
                        }
                    }
                }
                if !available().any(|code| !self.aliases.contains_key(code)) || !row.valid() {
                    row.clone_from(&self.rows[hint.id - 1]);
                }
            }
        }
        let mut changes = Vec::new();
        for (original, mut next) in self.rows.iter().zip(proposed) {
            if *original == next {
                continue;
            }
            let base = next.name.clone();
            let mut suffix = 1;
            while self
                .rows
                .iter()
                .any(|r| r != original && r.conflicts(&next))
                || changes.iter().any(|(_, other)| next.conflicts(other))
            {
                suffix += 1;
                next.name = format!("{base} · {suffix}");
                if !next.valid() {
                    return Err(tr!("Не удалось различить длинные имена профилей.").into());
                }
            }
            changes.push((original.clone(), next));
        }
        Ok(changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn profile(name: &str, group: &str) -> Profile {
        Profile {
            name: name.into(),
            group: group.into(),
            user: "helper".into(),
            host: "node.private.invalid".into(),
            port: 2201,
            badge: Default::default(),
        }
    }

    fn reply(items: Value) -> Result<api::Reply, String> {
        let content = json!({"items":items}).to_string();
        api::Reply::decode(
            json!({"choices":[{"message":{"content":content}}]})
                .to_string()
                .as_bytes(),
        )
    }

    #[test]
    fn only_fixed_terms_and_masked_aliases_leave_the_book() {
        let rows = vec![
            profile("helper@Secret-api03-prod.private.invalid", "Secret"),
            profile("helper@192.0.2.1:2222", "Личные"),
            profile("[2001:db8::1]", "MobaXterm"),
        ];
        let batch = Batch::new(rows.clone()).unwrap();
        let preview = batch.preview();
        assert!(preview.contains(msg_prompt()));
        for forbidden in [
            "Secret", "helper", "192.", "db8", "2201", "2222", "private", "invalid", "03",
        ] {
            assert!(!preview.contains(forbidden));
        }
        let changes = batch
            .run(|page| {
                assert!(preview.contains(page));
                assert_eq!(
                    serde_json::from_str::<Value>(page).unwrap(),
                    json!([
                        {"id":1,"name":["A1","API","A2","Продакшен"],"group":["A1"]},
                        {"id":2,"name":["Сервер"],"group":[]},
                        {"id":3,"name":["Сервер"],"group":[]}
                    ])
                );
                reply(json!([
                    {"id":2,"name":"","group":""},
                    {"id":3,"name":"","group":""},
                    {"id":1,"name":"API","group":"A1 Продакшен"}
                ]))
            })
            .unwrap();
        assert_eq!(
            changes,
            vec![(rows[0].clone(), profile("API · 03", "Secret · Продакшен"))]
        );
    }

    #[test]
    fn loopback_posts_only_the_previewed_messages() {
        use std::{
            io::{BufRead, BufReader, Read, Write},
            net::TcpListener,
            time::Duration,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://{}/v1/chat/completions",
            listener.local_addr().unwrap()
        );
        let original = profile("helper@Sensitive-api-prod.private.invalid", "Личные");
        let batch = Batch::new(vec![original.clone()]).unwrap();
        let page = batch.pages[0].clone();
        assert!(batch.preview().contains(&page));
        let peer = std::thread::spawn(move || {
            let (mut client, _) = listener.accept().unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&client);
            let length = reader
                .by_ref()
                .lines()
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .filter_map(|line| line.strip_prefix("Content-Length: ")?.parse::<usize>().ok())
                .last()
                .unwrap();
            assert!(length < 8192);
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&body).unwrap(),
                json!({
                    "model":"local","messages":[
                        {"role":"system","content":msg_prompt()},
                        {"role":"user","content":page}
                    ]
                })
            );
            let content =
                json!({"items":[{"id":1,"name":"API A1","group":"Продакшен"}]}).to_string();
            let body = json!({"choices":[{"message":{"content":content}}]}).to_string();
            write!(
                client,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        let recv = batch
            .start(HWND::default(), &url, "local", Zeroizing::default())
            .unwrap();
        let changes = recv.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        peer.join().unwrap();
        assert_eq!(
            changes,
            vec![(original, profile("API · Sensitive", "Продакшен"))]
        );
    }

    #[test]
    fn ip_labels_keep_their_suffix_local_and_never_derive_a_role() {
        let batch = Batch::new(vec![
            profile("helper@192.0.2.198:2201", ""),
            profile("[2001:db8::abcf]", ""),
            profile("192.0.3.198", ""),
        ])
        .unwrap();
        let preview = batch.preview();
        for forbidden in ["helper", "192", "198", "abcf", "db8", "2201"] {
            assert!(!preview.contains(forbidden));
        }
        let changes = batch
            .run(|_| {
                reply(json!([
                    {"id":1,"name":"Сервер","group":""},
                    {"id":2,"name":"Сервер","group":""},
                    {"id":3,"name":"Сервер","group":""}
                ]))
            })
            .unwrap();
        assert_eq!(changes[0].1.name, "Сервер · 198");
        assert_eq!(changes[1].1.name, "Сервер · abcf");
        assert_eq!(changes[2].1.name, "Сервер · 198 · 2");
    }

    #[test]
    fn rejects_invented_or_incomplete_rows_and_nonfinal_replies() {
        let batch = Batch::new(vec![profile("prod-api", ""), profile("test-db", "")]).unwrap();
        let valid = json!({"id":2,"name":"БД","group":"Тесты"});
        for bad in [
            json!({"id":1,"name":"БД","group":""}),
            json!({"id":1,"name":"API API","group":""}),
            json!({"id":1,"name":"API","group":"A7"}),
            json!({"id":1,"name":"API","group":"","host":"elsewhere"}),
            json!({"id":1,"name":"API\n","group":""}),
            json!({"id":1,"group":""}),
            valid.clone(),
        ] {
            assert!(batch.run(|_| reply(json!([bad, valid]))).is_err());
        }
        assert!(batch.run(|_| reply(json!([valid]))).is_err());
        assert!(
            batch
                .run(|_| {
                    let mut answer = reply(json!([{"id":1,"name":"","group":""},valid]))?;
                    answer.is_final = false;
                    Ok(answer)
                })
                .is_err()
        );
    }

    #[test]
    fn pages_are_atomic_and_collisions_are_stable_across_pages() {
        assert!(Batch::new(vec![]).is_err());
        assert!(Batch::new(vec![profile("api", ""); MAX + 1]).is_err());
        let rows = (0..PAGE + 1)
            .map(|i| profile(&format!("api.{i}.invalid"), "prod"))
            .collect();
        let batch = Batch::new(rows).unwrap();
        assert_eq!(batch.pages.len(), 2);
        let mut calls = 0;
        let changes = batch
            .run(|page| {
                calls += 1;
                let ids: Value = serde_json::from_str(page).unwrap();
                let items = ids
                    .as_array()
                    .unwrap()
                    .iter()
                    .rev()
                    .map(|row| json!({"id":row["id"],"name":"API","group":"Продакшен"}))
                    .collect::<Vec<_>>();
                reply(Value::Array(items))
            })
            .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(changes[0].1.name, "API");
        assert_eq!(changes[PAGE].1.name, "API · 25");
        assert!(
            batch
                .run(|page| {
                    if page == batch.pages[1] {
                        return Err("offline".into());
                    }
                    reply(json!(
                        (1..=PAGE)
                            .map(|id| json!({"id":id,"name":"API","group":""}))
                            .collect::<Vec<_>>()
                    ))
                })
                .is_err()
        );
    }
}
