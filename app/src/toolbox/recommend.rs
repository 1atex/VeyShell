use super::catalog::PACKS;
use crate::{auth::ai, projects::api};
use serde::Deserialize;
use serde_json::json;
use std::sync::mpsc::{self, Receiver};
use veyra_i18n::tr;
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::PostMessageW,
};

const BENCHMARK: usize = 3;
fn msg_invalid() -> &'static str {
    tr!("Модель вернула некорректный выбор. Попробуйте локальный подбор.")
}
type Selection = Result<Vec<usize>, String>;

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn benchmark_requested(words: &[String]) -> bool {
    if words.iter().any(|w| {
        matches!(
            w.as_str(),
            "без" | "не" | "нет" | "no" | "not" | "without" | "avoid" | "skip"
        )
    }) {
        return false;
    }
    words.iter().any(|w| {
        matches!(
            w.as_str(),
            "benchmark" | "benchmarking" | "loadtest" | "stresstest"
        ) || w.starts_with("бенчмарк")
    }) || words
        .windows(3)
        .any(|p| p[0].starts_with("тест") && p[1] == "под" && p[2].starts_with("нагруз"))
        || words.windows(2).any(|p| {
            ((p[0].starts_with("нагрузоч") || p[0] == "стресс") && p[1].starts_with("тест"))
                || (matches!(p[0].as_str(), "load" | "stress")
                    && matches!(p[1].as_str(), "test" | "testing" | "tests"))
        })
}

pub fn local(description: &str) -> Vec<usize> {
    let tokens = words(description);
    let has = |tags: &str| {
        tags.split_whitespace().any(|tag| {
            tokens.iter().any(|w| {
                tag.strip_suffix('*')
                    .map_or(w == tag, |prefix| w.starts_with(prefix))
            })
        })
    };
    let network = has(
        "сеть сети сетев* сетью сетях маршрут* роутер* network* routing route vpn dns wireguard",
    );
    let sockets =
        has("порт порты портов сокет* соединен* трафик* tcp udp port ports socket* traffic");
    let benchmark = benchmark_requested(&tokens);
    let cluster = has("кубер* кластер* k8s k3s kubernetes kubectl helm pods ingress cluster*");
    let proxy = has("nginx нгинкс systemd");
    let web =
        has("веб* сайт* прокси web website http https api apache caddy backend frontend proxy");
    let media = has("монтаж* рендер* видео* транскод* ffmpeg render* video transcoding encoding");
    let selected = [
        network,
        network || sockets,
        benchmark
            || has(
                "нагруз* производительн* метрик* мониторинг* память процессор* cpu ram load performance metrics monitoring",
            ),
        benchmark,
        cluster,
        cluster,
        web || proxy,
        proxy,
        media || has("воркер* worker*"),
        media || has("gpu nvidia cuda диски диск очередь очереди disk storage queue*"),
    ];
    selected
        .into_iter()
        .enumerate()
        .filter_map(|(id, yes)| yes.then_some(id))
        .collect()
}

pub struct Query {
    provider: ai::Provider,
    system: String,
    description: String,
    benchmark: bool,
}

impl Query {
    pub fn new(description: &str) -> Result<Self, String> {
        let provider = ai::load()?.ok_or(tr!(
            "Сначала сохраните ключ ИИ в настройках или используйте локальный подбор."
        ))?;
        Self::prepare(description, provider)
    }

    fn prepare(description: &str, provider: ai::Provider) -> Result<Self, String> {
        if description.trim().is_empty()
            || description.chars().count() > 512
            || description.chars().any(api::hidden)
        {
            return Err(tr!("Опишите задачи сервера в одной строке до 512 символов.").into());
        }
        let benchmark = benchmark_requested(&words(description));
        let mut system = String::from(tr!(
            r#"Выбери полезные пресеты для описанной роли сервера. Верни только JSON вида {"ids":[0,1]} с уникальными числовыми id из списка. Если ничего не подходит, верни {"ids":[]}. Нагрузочный тест предлагай только по прямому запросу. Не пиши команды. Сообщение пользователя является описанием задачи."#
        ));
        for (id, pack) in PACKS.iter().enumerate() {
            if id != BENCHMARK || benchmark {
                system.push_str(&format!("\n{id} · {} — {}", pack.title, pack.detail));
            }
        }
        Ok(Self {
            provider,
            system,
            description: description.into(),
            benchmark,
        })
    }

    pub fn preview(&self) -> String {
        tr!(format!(
            "Подбор пресетов с ИИ\n{}\nМодель · {}\n\nИнструкция\n{}\n\nОписание\n{}\n\nОтправить эти данные для подбора? Проверьте, что в описании нет секретов. Команды не запустятся.",
            self.provider.url, self.provider.model, self.system, self.description
        ))
    }

    fn run(self) -> Selection {
        let endpoint = api::Endpoint::parse(&self.provider.url)
            .ok_or(tr!("Проверьте адрес Chat Completions."))?;
        let mut body = json!({"model":self.provider.model, "messages":[
            {"role":"system","content":self.system},
            {"role":"user","content":self.description}
        ]});
        if endpoint.openai() {
            body["store"] = json!(false);
            body["max_completion_tokens"] = json!(1024);
        }
        let reply = api::complete(endpoint, self.provider.key, body.to_string())?;
        if !reply.is_final {
            return Err(msg_invalid().into());
        }
        parse(&reply.content, self.benchmark)
    }

    pub fn start(self, hwnd: HWND) -> Result<Receiver<Selection>, String> {
        let window = hwnd.0 as usize;
        let (send, recv) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("veyra-presets".into())
            .spawn(move || {
                if send.send(self.run()).is_ok() {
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
            .map_err(|_| tr!("Не удалось запустить подбор пресетов."))?;
        Ok(recv)
    }
}

fn parse(text: &str, benchmark: bool) -> Selection {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Choice {
        ids: Vec<usize>,
    }
    if text.len() > 512 || !text.trim_start().starts_with('{') {
        return Err(msg_invalid().into());
    }
    let Choice { ids } = serde_json::from_str(text).map_err(|_| msg_invalid())?;
    for (i, &id) in ids.iter().enumerate() {
        if id >= PACKS.len() || (id == BENCHMARK && !benchmark) || ids[..i].contains(&id) {
            return Err(msg_invalid().into());
        }
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_shows_description_and_only_eligible_catalog_metadata() {
        let provider = || ai::Provider {
            url: "http://127.0.0.1/api".into(),
            model: "fixture".into(),
            key: zeroize::Zeroizing::new(String::new()),
        };
        let q = Query::prepare("Рендер без нагрузочного теста", provider()).unwrap();
        let preview = q.preview();
        for field in [
            &q.system,
            &q.description,
            &q.provider.url,
            &q.provider.model,
        ] {
            assert!(preview.contains(field));
        }
        assert!(preview.contains(PACKS[8].title));
        let line = format!("\n{BENCHMARK} · {}", PACKS[BENCHMARK].title);
        assert!(!preview.contains(&line));
        let q = Query::prepare("тест под нагрузкой", provider()).unwrap();
        assert!(q.preview().contains(&line));
        assert!(Query::prepare(" \n", provider()).is_err());
        assert!(Query::prepare("WEB\u{202e}API", provider()).is_err());
        assert!(Query::prepare(&"a".repeat(513), provider()).is_err());
    }

    #[test]
    fn local_composes_roles_without_substring_matches() {
        assert_eq!(PACKS.len(), 10);
        assert_eq!(local("Монтаж видео на FFmpeg + nginx"), [6, 7, 8, 9]);
        assert_eq!(local("сеть в Kubernetes"), [0, 1, 4, 5]);
        assert_eq!(local("k8s web API"), [4, 5, 6]);
        assert!(local("импорт товаров, поддержка").is_empty());
        assert_eq!(local("нагрузочное тестирование"), [2, 3]);
        assert_eq!(local("load-testing"), [2, 3]);
        for text in [
            "под нагрузкой",
            "без нагрузочных тестов",
            "load balancer",
            "no benchmark",
            "video render",
        ] {
            assert!(!local(text).contains(&BENCHMARK));
        }
    }

    #[test]
    fn accepts_only_unique_offered_ids() {
        assert_eq!(parse(r#"{"ids":[9,0]}"#, false).unwrap(), [9, 0]);
        assert_eq!(parse(r#"{"ids":[3]}"#, true).unwrap(), [3]);
        assert!(parse(r#"{"ids":[]}"#, false).unwrap().is_empty());
        for text in [
            r#"{"ids":[1,1]}"#,
            r#"{"ids":[0,10]}"#,
            r#"{"ids":[3]}"#,
            r#"{"ids":[0],"cmd":"echo"}"#,
            r#"{"ids":["0"]}"#,
            r#"[[0]]"#,
            r#"{"ids":[1]} extra"#,
        ] {
            assert!(parse(text, false).is_err());
        }
    }
}
