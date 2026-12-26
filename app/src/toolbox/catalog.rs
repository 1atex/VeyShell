pub struct Pack {
    pub title: &'static str,
    pub detail: &'static str,
    pub icon: &'static str,
    pub steps: &'static [(&'static str, &'static str)],
}

pub static PACKS: veyra_i18n::Pair<&[Pack]> = veyra_i18n::pair!(&[
    Pack {
        title: "Интерфейсы",
        detail: "Адреса, маршруты и потери",
        icon: "lan",
        steps: &[
            (
                "Адреса и состояние",
                r#"(set -o pipefail; ip -brief address show | sed -n '1,30p')"#,
            ),
            ("Маршрут IPv4", r#"ip -4 route show default"#),
            ("Маршрут IPv6", r#"ip -6 route show default"#),
            (
                "Ошибки RX и TX",
                r#"(set -o pipefail; ip -s link show | sed -n '1,36p')"#,
            ),
        ],
    },
    Pack {
        title: "TCP и UDP",
        detail: "Очереди, потери, ретрансляции",
        icon: "swap_horiz",
        steps: &[
            ("Сводка сокетов", r#"ss -s"#),
            (
                "Локальные слушатели",
                r#"(set -o pipefail; ss -lntu | sed -n '1,30p')"#,
            ),
            (
                "Отброшенные пакеты",
                r#"nstat -asz TcpRetransSegs TcpExtListenDrops TcpExtListenOverflows UdpRcvbufErrors"#,
            ),
        ],
    },
    Pack {
        title: "Ресурсы",
        detail: "CPU, память и ожидание I/O",
        icon: "equalizer",
        steps: &[
            ("Доступные CPU", r#"nproc"#),
            ("Загрузка системы", r#"uptime"#),
            ("Память и swap", r#"free -m"#),
            ("Три секунды замеров", r#"vmstat -w 1 4"#),
        ],
    },
    Pack {
        title: "HTTP · 8 проб",
        detail: "2 потока на 127.0.0.1:8080",
        icon: "science",
        steps: &[
            ("Очередь до теста", r#"ss -lnt 'sport = :8080'"#),
            (
                "8 GET по два сразу",
                r#"seq 8 | xargs -P2 -n1 sh -c 'curl -q --noproxy "*" -sS --max-time 2 -o /dev/null -w "probe=$0 code=%{http_code} total=%{time_total}s\n" http://127.0.0.1:8080/health'"#,
            ),
            ("Очередь после теста", r#"ss -lnt 'sport = :8080'"#),
        ],
    },
    Pack {
        title: "Кластер",
        detail: "Контекст и готовность узлов",
        icon: "orbit",
        steps: &[
            ("Текущий контекст", r#"kubectl config current-context"#),
            (
                "Готовность API",
                r#"timeout 10s kubectl --request-timeout=5s get --raw=/readyz"#,
            ),
            (
                "Состояние узлов",
                r#"(set -o pipefail; timeout 12s kubectl --request-timeout=5s get nodes | sed -n '1,26p')"#,
            ),
        ],
    },
    Pack {
        title: "Приложения",
        detail: "Kubernetes · namespace default",
        icon: "deployed_code",
        steps: &[
            (
                "Реплики Deployment",
                r#"(set -o pipefail; timeout 12s kubectl --request-timeout=5s -n default get deployments | sed -n '1,26p')"#,
            ),
            (
                "Готовность Pod",
                r#"(set -o pipefail; timeout 12s kubectl --request-timeout=5s -n default get pods | sed -n '1,26p')"#,
            ),
            (
                "Завершение Job",
                r#"(set -o pipefail; timeout 12s kubectl --request-timeout=5s -n default get jobs | sed -n '1,26p')"#,
            ),
        ],
    },
    Pack {
        title: "Ответ HTTP",
        detail: "Код, первый байт, размер",
        icon: "language",
        steps: &[
            ("Порт HTTP", r#"ss -lnt 'sport = :80'"#),
            (
                "Статус и размер",
                r#"curl -q --noproxy '*' -sS --max-time 4 -o /dev/null -w 'code=%{http_code} bytes=%{size_download}\n' http://127.0.0.1/"#,
            ),
            (
                "Время ответа",
                r#"curl -q --noproxy '*' -sS --max-time 4 -o /dev/null -w 'connect=%{time_connect}s first=%{time_starttransfer}s total=%{time_total}s\n' http://127.0.0.1/"#,
            ),
        ],
    },
    Pack {
        title: "Nginx",
        detail: "Служба и рабочие процессы",
        icon: "settings_applications",
        steps: &[
            ("Версия сервера", r#"nginx -v 2>&1"#),
            (
                "Состояние systemd",
                r#"systemctl show nginx.service --no-pager -p LoadState -p ActiveState -p SubState -p Result -p NRestarts"#,
            ),
            (
                "Процессы Nginx",
                r#"ps -C nginx -o pid,etimes,pcpu,rss,stat,comm | sed -n '1,21p'"#,
            ),
        ],
    },
    Pack {
        title: "Видеомонтаж",
        detail: "FFmpeg, активность и прогресс",
        icon: "play_arrow",
        steps: &[
            (
                "Активные процессы",
                r#"ps -C ffmpeg -o pid,etimes,time,pcpu,rss,stat,comm | sed -n '1,21p'"#,
            ),
            (
                "Чтение и запись",
                r#"for pid in $(pgrep -x ffmpeg | head -n 20); do if test -r "/proc/$pid/io"; then echo "PID $pid"; awk '/^(rchar|wchar|read_bytes|write_bytes):/' "/proc/$pid/io"; fi; done"#,
            ),
            ("Очередь CPU и I/O", r#"vmstat -w 1 3"#),
        ],
    },
    Pack {
        title: "Диск и GPU",
        detail: "Место, задержки и NVIDIA",
        icon: "hard_drive",
        steps: &[
            ("Свободное место", r#"df -hP / /tmp"#),
            ("Свободные inode", r#"df -iP / /tmp"#),
            ("Ожидание диска", r#"cat /proc/pressure/io"#),
            (
                "GPU и кодировщик",
                r#"timeout 5s nvidia-smi dmon -s u -c 1"#,
            ),
            (
                "Видеопамять",
                r#"timeout 5s nvidia-smi --query-gpu=index,memory.used,memory.total,temperature.gpu --format=csv"#,
            ),
        ],
    },
]);

#[cfg(test)]
mod tests {
    use super::*;
    use veyra_ssh::monitor::shell::{Command, Script};

    #[test]
    fn catalog_has_valid_commands_icons_and_matching_reference() {
        let sprite = include_str!("../../../design/assets/symbols.js");
        let documented = include_str!("tests/preset_commands.txt").trim_end();
        let mut script = String::new();
        for pack in *PACKS {
            assert!(sprite.contains(&format!(r#"id="i-{}""#, pack.icon)));
            assert!((3..=5).contains(&pack.steps.len()));
            for &(label, command) in pack.steps {
                assert_eq!(Command::parse(command).unwrap().as_str(), command);
                assert!(command.len() <= 500);
                assert!(!label.trim().is_empty());
                script.push_str(command);
                script.push('\n');
            }
        }
        assert_eq!(
            Script::parse(&script).unwrap().text().trim_end(),
            documented
        );
    }
}
