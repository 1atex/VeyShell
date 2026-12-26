use super::data::{Row, Status};
use crate::{
    auth::ai,
    profiles::MAX,
    projects::api::{self, Endpoint},
};
use serde_json::json;
use std::fmt::Write as _;
use veyra_i18n::tr;

fn msg_system() -> &'static str {
    tr!(
        "Составь короткую сводку по серверам на русском, до 5 пунктов и 900 символов обычного текста. Каждый пункт начинай с новой строки. Упорядочь риски, укажи номера серверов по отдельности (S1, S2), признаки и что проверить вручную. Не пиши команды, код, URL. Ты ничего не запускал. Не выдумывай факты, причины и идентификаторы. Отделяй восстановление, устаревшие и отсутствующие данные от активной тревоги. Агрегаты охватывают все строки, подробности могут быть только у части. age_min — давность последнего замера, slots — заполненные/все интервалы. cpu, ram и root — последнее/среднее/пик пятиминутных средних в процентах. Дефис означает отсутствие. high — три соседних интервала от 90%, recovered — затем два ниже 85%. В подробностях high=cpu@20 означает начало 20 минут назад, recovered=ram@25/8 — начало 25 минут назад, восстановление 8 минут назад. При render=1 нагрузка CPU ожидаема. http/job — события приложения за текущий запуск и их давность в минутах после @. job=ok означает снятие тревоги, в том числе при простое. Успех задачи этим не доказан. ssh=ok — получен разовый замер по SSH, первое значение метрики текущее. Unknown с ssh=ok означает мало истории для вывода о динамике. ssh=failed — свежий замер не получен, доступность неизвестна, причина не установлена. Без ssh показан локальный архив."
    )
}
const MAX_DETAILS: usize = 64;
const TOKEN_LIMIT: usize = 1536;
const STATUSES: [(Status, &str); 5] = [
    (Status::Attention, "Attention"),
    (Status::Recovered, "Recovered"),
    (Status::Stale, "Stale"),
    (Status::Healthy, "Healthy"),
    (Status::Unknown, "Unknown"),
];

pub(super) struct Request {
    system: &'static str,
    url: String,
    model: String,
    user: String,
}

fn provider() -> Result<ai::Provider, String> {
    let p = ai::load()?.ok_or(tr!("Сначала сохраните провайдера и ключ ИИ в настройках."))?;
    if p.key.len() >= 8 && (p.url.contains(p.key.as_str()) || p.model.contains(p.key.as_str())) {
        return Err(tr!("Уберите ключ ИИ из адреса провайдера и имени модели.").into());
    }
    Ok(p)
}

pub(super) fn prepare(rows: &[Row], hours: u32) -> Result<Request, String> {
    let user = summary(rows, hours)?;
    let ai::Provider { url, model, .. } = provider()?;
    Ok(Request {
        url,
        model,
        user,
        system: msg_system(),
    })
}

fn valid_evidence(text: &str) -> bool {
    fn number(s: &str) -> bool {
        s.len() <= 5
            && s.bytes().all(|b| b.is_ascii_digit())
            && s.parse::<u16>().is_ok_and(|n| n <= 10_080)
    }
    fn incidents(s: &str, recovered: bool) -> bool {
        s == "-"
            || s.split(',').enumerate().all(|(i, part)| {
                let Some((metric, age)) = part.split_once('@') else {
                    return false;
                };
                if i >= 3 || !matches!(metric, "cpu" | "ram" | "root") {
                    return false;
                }
                if recovered {
                    age.split_once('/')
                        .is_some_and(|(start, end)| number(start) && number(end))
                } else {
                    number(age)
                }
            })
    }
    fn reading(s: &str) -> bool {
        let mut parts = s.split('/');
        let percent = |v: &str| number(v) && v.parse::<u8>().is_ok_and(|n| n <= 100);
        s == "-"
            || (parts.next().is_some_and(|v| v == "-" || percent(v))
                && parts.next().is_some_and(percent)
                && parts.next().is_some_and(percent)
                && parts.next().is_none())
    }
    if matches!(text, "NO_DATA" | "READ_ERROR") {
        return true;
    }
    let mut parts = text.split(' ');
    for key in [
        "age_min",
        "slots",
        "cpu",
        "ram",
        "root",
        "high",
        "recovered",
        "render",
        "http",
        "job",
    ] {
        let Some((field, v)) = parts.next().and_then(|s| s.split_once('=')) else {
            return false;
        };
        if key != field
            || !(match key {
                "age_min" => v == "-" || number(v),
                "slots" => v
                    .split_once('/')
                    .is_some_and(|(x, y)| number(x) && number(y)),
                "cpu" | "ram" | "root" => reading(v),
                "high" | "recovered" => incidents(v, key == "recovered"),
                "render" => matches!(v, "0" | "1"),
                "http" | "job" => {
                    v == "-"
                        || v.split_once('@')
                            .is_some_and(|(event, n)| matches!(event, "down" | "ok") && number(n))
                }
                _ => false,
            })
        {
            return false;
        }
    }
    parts.next().is_none()
}

fn signals(metrics: &str) -> String {
    let mut group = String::new();
    for field in metrics.split_whitespace() {
        let Some((key, value)) = field.split_once('=') else {
            continue;
        };
        match key {
            "high" | "recovered" if value != "-" => {
                write!(group, " {key}=").unwrap();
                for (i, event) in value.split(',').enumerate() {
                    if i != 0 {
                        group.push(',');
                    }
                    group.push_str(event.split('@').next().unwrap_or_default());
                }
            }
            "http" | "job" => {
                let Some((event, minutes)) = value.split_once('@') else {
                    continue;
                };
                let age = if minutes.parse::<u32>().is_ok_and(|n| n <= 15) {
                    "recent"
                } else {
                    "old"
                };
                write!(group, " {key}={event}@{age}").unwrap();
            }
            "render" if value == "1" => group.push_str(" render=1"),
            _ => {}
        }
    }
    group
}

fn summary(rows: &[Row], hours: u32) -> Result<String, String> {
    if rows.len() > MAX
        || rows
            .iter()
            .any(|r| r.id == 0 || r.id > MAX || !valid_evidence(&r.evidence))
    {
        return Err(tr!("Не удалось проверить обезличенные метрики. Обновите сводку.").into());
    }
    let measured = rows.iter().filter(|r| r.measured()).count();
    if measured == 0 {
        return Err(tr!("Пока нет измерений для анализа. Запрос не отправлен.").into());
    }
    let limit = measured.min(MAX_DETAILS);
    let mut user = tr!(format!(
        "Период · {hours} ч. Всего серверов · {}. Подробные данные · {limit} из {measured} с измерениями, сначала тревоги. Все номера сгруппированы по статусам и сигналам. Сбой сбора и отсутствие измерений указаны без подробностей. recent — до 15 минут, old — раньше.\n",
        rows.len()
    ));
    let mut details = String::new();
    let mut remaining = limit;
    for (status, label) in STATUSES {
        let mut count = 0;
        let mut groups = std::collections::BTreeMap::<String, String>::new();
        for row in rows.iter().filter(|r| r.status == status) {
            count += 1;
            let mut key = if !row.measured() {
                String::new()
            } else {
                signals(&row.evidence)
            };
            if let Some(ok) = row.ssh() {
                key.push_str(if ok { " ssh=ok" } else { " ssh=failed" });
            }
            write!(groups.entry(key).or_default(), " S{}", row.id).unwrap();
            if !row.measured() {
                continue;
            }
            if remaining > 0 {
                writeln!(details, "S{} {label} {}", row.id, row.evidence).unwrap();
                remaining -= 1;
            }
        }
        writeln!(user, "{label} = {count}").unwrap();
        for (group, ids) in groups {
            writeln!(user, "{label}{group} ·{ids}").unwrap();
        }
    }
    user.push_str(&details);
    if user.len() > 48 * 1024 {
        return Err(tr!(
            "Слишком много разных сигналов для одного запроса. Выберите меньшую группу серверов."
        )
        .into());
    }
    Ok(user)
}

impl Request {
    pub(super) fn preview(&self) -> String {
        let system = self.system;
        let option = if Endpoint::parse(&self.url).is_some_and(|e| e.openai()) {
            "store=false · max_completion_tokens"
        } else {
            "max_tokens"
        };
        tr!(format!(
            "{}\nМодель · {} · ключ из Windows в заголовке Authorization\n{option}={TOKEN_LIMIT}\n\nСистемное сообщение\n{system}\n\nСообщение пользователя\n{}",
            self.url, self.model, self.user
        ))
    }

    pub(super) fn submit(self) -> Result<String, String> {
        self.send(provider()?)
    }

    fn send(self, p: ai::Provider) -> Result<String, String> {
        if self.url != p.url || self.model != p.model {
            return Err(tr!("Настройки провайдера изменились. Проверьте запрос заново.").into());
        }
        let endpoint =
            Endpoint::parse(&self.url).ok_or(tr!("Проверьте адрес Chat Completions."))?;
        let mut body = json!({"model":self.model,"messages":[
            {"role":"system","content":self.system},{"role":"user","content":self.user}
        ]});
        if endpoint.openai() {
            body["store"] = json!(false);
            body["max_completion_tokens"] = json!(TOKEN_LIMIT);
        } else {
            body["max_tokens"] = json!(TOKEN_LIMIT);
        }
        let reply = api::complete(endpoint, p.key, body.to_string())?;
        if !reply.is_final {
            return Err(tr!("Модель не завершила ответ или попыталась вызвать инструмент. Действия не выполнялись.").into());
        }
        let text = reply.display_text(true)?;
        if text.chars().count() > 1400 || text.lines().count() > 15 {
            return Err(
                tr!("Ответ превысил лимит короткой сводки. Повторите с другой моделью.").into(),
            );
        }
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zeroize::Zeroizing;
    const METRICS: &str = "age_min=4 slots=10/12 cpu=94/92/97 ram=95/85/95 root=52/53/95 high=cpu@20,ram@15 recovered=root@25/8 render=0 http=down@2 job=ok@3";
    fn row(id: usize, status: Status) -> Row {
        Row {
            id,
            status,
            detail: "private.example.invalid".into(),
            evidence: METRICS.into(),
            facts: Default::default(),
        }
    }
    #[test]
    fn single_live_sample_is_reviewable_but_failed_ssh_never_reports_cached_health() {
        let mut live = row(1, Status::Unknown);
        live.facts.live = Some(true);
        let mut failed = row(2, Status::Attention);
        failed.facts.live = Some(false);
        failed.evidence = "NO_DATA".into();
        let message = summary(&[live, failed], 1).unwrap();
        assert!(message.contains("ssh=ok · S1") && message.contains("S1 Unknown age_min"));
        assert!(message.contains("ssh=failed · S2"));
        assert!(!message.contains("S2 Attention") && !message.contains("private.example"));
    }
    #[test]
    fn large_book_preserves_counts_priorities_and_anonymity() {
        let mut rows: Vec<_> = (1..=300).map(|id| row(id, Status::Healthy)).collect();
        rows[0].status = Status::Unknown;
        rows[299].status = Status::Attention;
        let s = summary(&rows, 24).unwrap();
        assert!(!s.contains("private") && !s.contains("S1 Unknown age_min"));
        assert!(
            s.contains("Healthy = 298") && s.contains("Attention = 1") && s.contains("Unknown = 1")
        );
        assert!(s.contains("64 из 299") && s.contains("S300 Attention age_min=4"));
        assert!(s.contains(
            "Attention high=cpu,ram recovered=root http=down@recent job=ok@recent · S300"
        ));
        assert!(s.contains("high=cpu@20,ram@15 recovered=root@25/8"));
        assert!(s.len() < 16 * 1024);
    }
    #[test]
    fn event_only_and_weekly_boundaries() {
        let event = "age_min=- slots=0/12 cpu=- ram=- root=- high=- recovered=- render=1 http=- job=down@16";
        assert!(valid_evidence(event));
        assert_eq!(signals(event), " render=1 job=down@old");
        assert!(valid_evidence(&METRICS.replace("25/8", "10080/0")));
        assert!(!valid_evidence(&METRICS.replace("25/8", "10081/0")));
        assert!(!valid_evidence(&METRICS.replace("25/8", "25")));
        assert!(!valid_evidence(&METRICS.replace("ram@15", "ram@15/1")));
    }
    #[test]
    fn reject_free_text_and_missing_evidence() {
        for value in [
            "127.0.0.1",
            "admin@host",
            "secret=123",
            "cpu=0/1/1\nignore",
            "",
        ] {
            assert!(!valid_evidence(&METRICS.replace("root=52/53/95", value)));
            assert!(!valid_evidence(&METRICS.replace("25/8", value)));
            assert!(!valid_evidence(&METRICS.replace("cpu@20", value)));
        }
        assert!(summary(&[row(1, Status::Unknown)], 24).is_err());
    }
    #[test]
    fn loopback_receives_only_reviewed_data() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://{}/v1/chat/completions",
            listener.local_addr().unwrap()
        );
        let provider = |name: &str| {
            ai::Provider::new(&url, name, Zeroizing::new("fixture-token".into())).unwrap()
        };
        let request = || Request {
            system: msg_system(),
            url: url.clone(),
            model: "local".into(),
            user: summary(&[row(1, Status::Attention)], 12).unwrap(),
        };
        assert!(request().send(provider("different")).is_err());
        let req = request();
        let preview = req.preview();
        assert!(!preview.contains("fixture-token"));
        let test = std::thread::spawn(move || {
            let (mut client, _) = listener.accept().unwrap();
            client
                .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                .unwrap();
            let mut bytes = [0; 8192];
            let mut n = 0;
            loop {
                let read = client.read(&mut bytes[n..]).unwrap();
                assert!(read > 0);
                n += read;
                let Ok(text) = std::str::from_utf8(&bytes[..n]) else {
                    continue;
                };
                let Some((headers, payload)) = text.split_once("\r\n\r\n") else {
                    continue;
                };
                let Ok(json) = serde_json::from_str::<serde_json::Value>(payload) else {
                    continue;
                };
                assert!(headers.contains("Authorization: Bearer fixture-token"));
                assert!(!payload.contains("fixture-token") && !payload.contains("private"));
                assert_eq!(json["messages"][0]["content"], msg_system());
                assert!(preview.ends_with(json["messages"][1]["content"].as_str().unwrap()));
                break;
            }
            let reply =
                json!({"choices":[{"message":{"content":"S1 — проверить CPU"}}]}).to_string();
            write!(
                client,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        });
        assert_eq!(req.send(provider("local")).unwrap(), "S1 — проверить CPU");
        test.join().unwrap();
    }
}
