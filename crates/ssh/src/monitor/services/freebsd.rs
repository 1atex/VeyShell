use super::{MAX_ROWS, Unit};
use anyhow::{Context, Result, bail, ensure};
use veyra_i18n::tr;

// Keep this on one line for SSH accounts with csh as their login shell.
// Only query services returned by service -e. One-shot rc scripts often lack a
// status command, so only an explicit negative response means "stopped".
pub const FREEBSD_SERVICES: &str = concat!(
    "exec /bin/sh -c 'export LC_ALL=C PATH=/sbin:/bin:/usr/sbin:/usr/bin; ",
    "paths=$(/usr/sbin/service -e) || exit 1; ",
    r#"printf "%s\n" "$paths" | grep -E "^(/usr/local)?/etc/rc[.]d/[A-Za-z0-9_][A-Za-z0-9_.-]*$" | "#,
    "head -n 512 | while IFS= read -r path; do ",
    r#"if reply=$(/usr/bin/timeout -k 1 1 /usr/sbin/service "${path##*/}" status </dev/null 2>/dev/null); "#,
    r#"then state=running; else case "$reply" in *"not running"*) state=stopped;; *) state=unknown;; esac; fi; "#,
    r#"printf "%s\t%s\n" "$path" "$state"; done'"#,
);

pub(super) fn rc_name(name: &str) -> Result<&str> {
    tr!(ensure!(
        (1..=255).contains(&name.len())
            && !name.starts_with(['-', '.'])
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)),
        "Некорректное имя службы FreeBSD"
    ));
    Ok(name)
}

pub fn parse_freebsd_services(raw: &str) -> Result<Vec<Unit>> {
    let bad = tr!("Неизвестный формат списка служб FreeBSD");
    raw.lines()
        .filter(|s| !s.trim().is_empty())
        .take(MAX_ROWS)
        .map(|line| {
            let (path, sub) = line.split_once('\t').context(bad)?;
            let name = path
                .strip_prefix("/etc/rc.d/")
                .or_else(|| path.strip_prefix("/usr/local/etc/rc.d/"))
                .context(bad)?;
            let active = match sub {
                "running" => "active",
                "stopped" => "inactive",
                "unknown" => "unknown",
                _ => bail!(bad),
            };
            Ok(Unit {
                name: rc_name(name)?.into(),
                load: "enabled".into(),
                active: active.into(),
                sub: sub.into(),
                description: path.into(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::{Action, Source, control, logs};
    use super::*;

    #[test]
    fn enabled_is_independent_of_daemon_status() {
        let rows = parse_freebsd_services(
            "/etc/rc.d/sshd\trunning\n/usr/local/etc/rc.d/php-fpm\tstopped\n/etc/rc.d/cleanvar\tunknown\n",
        ).unwrap();
        assert_eq!(rows[0].active, "active");
        assert_eq!(rows[1].name, "php-fpm");
        assert_eq!(rows[1].active, "inactive");
        assert_eq!(rows[1].load, "enabled");
        assert_eq!(rows[2].sub, "unknown");
        assert_eq!(rows[2].active, "unknown");
        assert!(parse_freebsd_services("").unwrap().is_empty());
        assert!(parse_freebsd_services("/tmp/sshd\trunning").is_err());
        assert!(parse_freebsd_services("/etc/rc.d/sshd\tbogus").is_err());
        assert!(!FREEBSD_SERVICES.contains(['!', '\n']));
    }

    #[test]
    fn rc_actions_require_exact_service_names() {
        let rc = Source::Rc("php-fpm_8.3".into());
        assert!(
            control(&rc, Action::Restart)
                .unwrap()
                .ends_with("/usr/sbin/service 'php-fpm_8.3' restart")
        );
        assert!(logs(&rc, false, None).is_err());
        for bad in [
            "",
            "-R",
            "../sh",
            "/etc/rc.d/sshd",
            "a;id",
            "a\nb",
            "a'",
            "a b",
            "a*",
            "$(id)",
            &"x".repeat(256),
        ] {
            assert!(control(&Source::Rc(bad.into()), Action::Start).is_err());
            assert!(parse_freebsd_services(&format!("/etc/rc.d/{bad}\trunning")).is_err());
        }
    }

    #[test]
    fn freebsd_logs_are_fixed_read_only_targets() {
        for (src, file) in [
            (Source::Messages, "/var/log/messages"),
            (Source::Auth, "/var/log/auth.log"),
        ] {
            let tail = logs(&src, false, None).unwrap();
            assert!(tail.ends_with(&format!(" {file}'")));
            assert!(tail.contains("/usr/bin/tail -n 200"));
            let follow = logs(&src, true, None).unwrap();
            assert!(follow.ends_with(&format!(" {file}'")));
            assert!(follow.contains("timeout -k 3 600 /usr/bin/tail -F -n 200"));
            assert!(logs(&src, false, Some(3)).is_err());
            assert!(control(&src, Action::Stop).is_err());
        }
    }
}
