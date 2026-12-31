use super::{
    Reply, Ssh, fetch,
    services::{Container, DOCKER, MAX_ROWS, clean, parse_docker},
};
use anyhow::{Context, Result, ensure};
use veyra_i18n::tr;

// No kubeconfig or remote API for automatic discovery. Keep CRI labels,
// annotations and filesystem paths on the host.
const CRI: &str = r#"exec sh -c '
export PATH=/usr/local/bin:/usr/bin:/bin:/snap/bin LC_ALL=C
if [ -S /run/k3s/containerd/containerd.sock ] && command -v k3s >/dev/null; then
    set -- k3s crictl --runtime-endpoint unix:///run/k3s/containerd/containerd.sock
elif command -v crictl >/dev/null; then
    for socket in /run/containerd/containerd.sock /run/crio/crio.sock /run/k3s/containerd/containerd.sock /run/k0s/containerd.sock /var/snap/microk8s/common/run/containerd.sock; do
        [ -S "$socket" ] && break
    done
    [ -S "$socket" ] || exit 3
    set -- crictl --runtime-endpoint "unix://$socket"
else
    exit 3
fi
"$@" ps -o json | python3 -IS -c "
import json,sys
for c in json.load(sys.stdin).get(\"containers\",[])[:512]:
    l=c.get(\"labels\",{})
    pod=l.get(\"io.kubernetes.pod.name\")
    if pod:
        print(l.get(\"io.kubernetes.pod.namespace\",\"default\"),pod,c[\"metadata\"][\"name\"],c[\"image\"][\"image\"],c[\"state\"],c[\"metadata\"].get(\"attempt\",0),sep=\"\t\")
"
'"#;

// Only used after an explicit selection of the server's kubectl context.
pub(super) const CLUSTER: &str = r#"exec sh -c '
export PATH=/usr/local/bin:/usr/bin:/bin:/snap/bin LC_ALL=C
template="$1"
if command -v kubectl >/dev/null; then set -- kubectl
elif command -v k3s >/dev/null; then set -- k3s kubectl
elif command -v microk8s >/dev/null; then set -- microk8s kubectl
else echo "kubectl / k3s / microk8s unavailable" >&2; exit 1; fi
exec "$@" get pods --all-namespaces --request-timeout=8s -o go-template="$template"
' -- '{{range .items}}{{$ns := .metadata.namespace}}{{$pod := .metadata.name}}{{range .status.containerStatuses}}{{$ns}}{{"\t"}}{{$pod}}{{"\t"}}{{.name}}{{"\t"}}{{.image}}{{"\t"}}{{if .state.running}}{{if .ready}}running{{else}}NotReady{{end}}{{else if .state.waiting}}{{.state.waiting.reason}}{{else if .state.terminated}}{{.state.terminated.reason}}{{else}}unknown{{end}}{{"\t"}}{{.restartCount}}{{"\n"}}{{end}}{{end}}'"#;

impl Container {
    pub fn kubernetes(&self) -> bool {
        self.id.starts_with("k8s:")
    }

    pub fn jail(&self) -> bool {
        self.id.starts_with("jail:")
    }
}

// jls -n preserves empty address fields (for example VNET jails). Ask only
// for the properties we display, omitting filesystem paths and permissions.
pub(super) const JAILS: &str =
    "exec /usr/bin/env LC_ALL=C /usr/sbin/jls -n jid name ip4.addr ip6.addr host.hostname";

pub(super) fn jails(raw: &str) -> Result<Vec<Container>> {
    let bad = tr!("Неизвестный формат списка jails");
    raw.lines()
        .filter(|s| !s.trim().is_empty())
        .take(MAX_ROWS)
        .map(|line| {
            let mut fields = line.split_ascii_whitespace();
            let mut field = |key: &str| {
                let value = fields
                    .next()
                    .and_then(|s| s.strip_prefix(key))
                    .context(bad)?;
                Ok::<_, anyhow::Error>(if value == "\"\"" { "" } else { value })
            };
            let jid = field("jid=")?
                .parse::<std::num::NonZeroU32>()
                .context(bad)?;
            let name = field("name=")?;
            let ip4 = field("ip4.addr=")?;
            let ip6 = field("ip6.addr=")?;
            let hostname = field("host.hostname=")?;
            ensure!(!name.is_empty() && fields.next().is_none(), bad);
            let addresses = [ip4, ip6]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            Ok(Container {
                id: format!("jail:{jid}"),
                name: clean(name, 256),
                image: clean(hostname, 256),
                state: "running".into(),
                status: format!("JID {jid}"),
                ports: clean(&addresses, 256),
            })
        })
        .collect()
}

pub(super) fn kube(raw: &str) -> Result<Vec<Container>> {
    raw.lines()
        .filter(|s| !s.is_empty())
        .take(MAX_ROWS)
        .map(|line| {
            let fields: Vec<_> = line.split('\t').collect();
            tr!(ensure!(
                fields.len() == 6
                    && fields.iter().all(|v| !v.is_empty()
                        && v.len() <= 1024
                        && !v.chars().any(char::is_control)),
                "Неизвестный формат ответа Kubernetes"
            ));
            let [ns, pod, name, image, phase, restarts] = fields[..] else {
                unreachable!()
            };
            let restarts = restarts.parse::<u32>()?;
            let (state, label) = match phase {
                "CONTAINER_RUNNING" | "running" => ("running", "Running"),
                "Completed" => ("completed", "Completed"),
                "ContainerCreating" | "PodInitializing" => ("created", phase),
                _ => ("dead", phase),
            };
            Ok(Container {
                id: format!("k8s:{ns}/{pod}/{name}"),
                name: format!("{ns}/{pod} · {name}"),
                image: image.into(),
                status: format!("K8s · {label} · ↻ {restarts}"),
                state: state.into(),
                ports: String::new(),
            })
        })
        .collect()
}

pub(super) async fn local(ssh: &Ssh) -> Reply<Vec<Container>> {
    let (docker, k8s) = tokio::join!(fetch(ssh, DOCKER, parse_docker), fetch(ssh, CRI, kube));
    match (docker, k8s) {
        (Ok(mut d), Ok(mut k)) => {
            d.append(&mut k);
            Ok(d)
        }
        (Ok(d), _) => Ok(d),
        (_, Ok(k)) => Ok(k),
        (Err(d), Err(k)) => Err(format!("Docker · {d}\nK8s · {k}")),
    }
}

// Read only local sockets. No peer addresses leave the server.
pub(super) const PORTS: &str = r#"exec sh -c '
export LC_ALL=C
command -v ss >/dev/null || { echo "ss (iproute2) unavailable" >&2; exit 1; }
{ ss -Htan && echo DONE; } | awk "$1"
' -- '
$1=="LISTEN" {port=$4;sub(/^.*:/,"",port); listen[port]=1; next}
$1=="ESTAB" {
    port=$4; sub(/^.*:/,"",port); ip=$5; sub(/:[^:]+$/,"",ip)
    gsub(/^\[|\]$/,"",ip); sub(/^::ffff:/,"",ip)
    count[port]++
    if(!seen[port,ip]++) peers[port]++
}
$1=="DONE"{done=1}
END {if(!done) exit 1; for(p in listen) print p,count[p]+0,peers[p]+0}
'"#;

pub(super) fn ports(raw: &str) -> Result<Vec<(u16, u64, u64)>> {
    let mut rows = Vec::new();
    for line in raw.lines() {
        let v: Vec<_> = line.split_whitespace().collect();
        tr!(ensure!(v.len() == 3, "Неизвестный формат сводки TCP"));
        let row = (v[0].parse()?, v[1].parse()?, v[2].parse()?);
        tr!(ensure!(
            row.0 > 0 && row.1 >= row.2,
            "Некорректные счётчики TCP"
        ));
        rows.push(row);
    }
    rows.sort_unstable_by_key(|&(port, n, _)| (std::cmp::Reverse(n), port));
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jls_inventory_is_read_only_and_preserves_empty_addresses() {
        use super::super::services::{Action, Source, control, logs};
        let rows = jails(
            "jid=5 name=team.web ip4.addr=192.0.2.1,192.0.2.2 ip6.addr=2001:db8::1 host.hostname=web.example\n\
             jid=17 name=vnet ip4.addr= ip6.addr= host.hostname=\"\"\n",
        ).unwrap();
        assert!(rows[0].jail() && !rows[0].kubernetes());
        assert_eq!(rows[0].id, "jail:5");
        assert_eq!(rows[0].name, "team.web");
        assert_eq!(rows[0].image, "web.example");
        assert_eq!(rows[0].ports, "192.0.2.1,192.0.2.2, 2001:db8::1");
        assert_eq!(rows[1].status, "JID 17");
        assert!(rows[1].ports.is_empty());
        assert!(rows[1].image.is_empty());
        let target = Source::Docker(rows[0].id.clone());
        assert!(control(&target, Action::Restart).is_err());
        assert!(logs(&target, true, None).is_err());
        assert!(jails("").unwrap().is_empty());
        assert!(jails("jid=1 name=a").is_err());
        assert!(jails("jid=0 name=a ip4.addr= ip6.addr= host.hostname=x").is_err());
    }
    #[test]
    fn only_docker_ids_allow_changes() {
        let c=kube("prod\tapi-1\tapi\timage:v1\tCrashLoopBackOff\t4\nlocal\tcache-0\tredis\tx\tCONTAINER_RUNNING\t0").unwrap();
        assert_eq!(c[0].state, "dead");
        assert_eq!(c[1].state, "running");
        assert!(c[0].kubernetes());
        use super::super::services::{Action, Source, control};
        assert!(control(&Source::Docker(c[0].id.clone()), Action::Restart).is_err());
        assert!(kube("prod\tbad").is_err());
    }
    #[test]
    fn busiest_ports_first() {
        assert_eq!(ports("80 0 0\n443 4 2\n22 2 1").unwrap()[0], (443, 4, 2));
        assert!(ports("22 1 4").is_err());
    }
}
