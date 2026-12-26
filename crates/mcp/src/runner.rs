use crate::snapshot::Snapshot;
use crate::{
    protocol::{Server, error},
    site,
};
use std::{
    env,
    io::{self, BufRead, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};
use veyra_i18n::tr;

const MAX_LINE: u64 = 128 * 1024;

pub(super) fn local_path(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        {
            return false;
        }
    }
    path.is_absolute() && path.file_name().is_some()
}

fn snapshot_path() -> Option<PathBuf> {
    let mut args = env::args_os().skip(1);
    let path = match args.next() {
        None => PathBuf::from(env::var_os("LOCALAPPDATA")?).join("Veyra/mcp.json"),
        Some(option) if option == "--snapshot" => PathBuf::from(args.next()?),
        _ => return None,
    };
    (args.next().is_none() && local_path(&path)).then_some(path)
}

fn serve(
    mut input: impl BufRead,
    mut output: impl Write,
    path: &Path,
    mut server: Server,
) -> io::Result<()> {
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = input
            .by_ref()
            .take(MAX_LINE + 1)
            .read_until(b'\n', &mut line)?;
        if n == 0 {
            return Ok(());
        }
        let response = if n as u64 > MAX_LINE {
            if !line.ends_with(b"\n") {
                input.skip_until(b'\n')?;
            }
            error(&serde_json::Value::Null, -32600, "Message too large")
        } else {
            let Some(reply) = server.handle(&line, || Snapshot::read(path)) else {
                continue;
            };
            reply
        };
        serde_json::to_writer(&mut output, &response)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
}

pub fn serve_agent(agent: Box<dyn crate::Agent>) -> io::Result<()> {
    let mut server = Server::default();
    server.agent = Some(agent);
    serve(
        io::stdin().lock(),
        io::stdout().lock(),
        Path::new(""),
        server,
    )
}

pub fn main() -> ExitCode {
    if env::args_os().nth(1).is_some_and(|s| s == "--task") {
        let Ok(args) = env::args_os()
            .skip(2)
            .map(|s| s.into_string())
            .collect::<Result<Vec<_>, _>>()
        else {
            tr!(eprintln!("VeyShell: неверные параметры задания"));
            return ExitCode::from(2);
        };
        return match site::task(&args) {
            Ok(report) => {
                println!("{report}");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("VeyShell: {err}");
                ExitCode::FAILURE
            }
        };
    }
    let mut server = Server::default();
    let path = if env::args_os().nth(1).is_some_and(|s| s == "--site") {
        let args = env::args_os()
            .skip(2)
            .map(|s| s.into_string())
            .collect::<Result<Vec<_>, _>>();
        let Ok(site) = args
            .map_err(|_| ())
            .and_then(|a| site::Site::from_args(&a).map_err(|_| ()))
        else {
            tr!(eprintln!(
                "veyra-mcp.exe --site <каталог> <логин> <сервер> <порт> <каталог выпусков> [--key <путь>]"
            ));
            return ExitCode::from(2);
        };
        server.site = Some(site);
        PathBuf::new()
    } else if let Some(path) = snapshot_path() {
        path
    } else {
        tr!(eprintln!(
            "veyra-mcp.exe [--snapshot <абсолютный локальный путь>]"
        ));
        return ExitCode::from(2);
    };
    match serve(io::stdin().lock(), io::stdout().lock(), &path, server) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_after_bad_and_oversized_lines() {
        let mut input = vec![b'x'; MAX_LINE as usize + 8];
        input.extend_from_slice(b"\n\xff\n");
        input.extend_from_slice(
            br#"{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","method":"ping","id":"ok"}
"#,
        );
        let mut output = Vec::new();
        serve(
            &input[..],
            &mut output,
            Path::new("unused"),
            Server::default(),
        )
        .unwrap();
        let replies: Vec<serde_json::Value> = std::str::from_utf8(&output)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        assert_eq!(replies.len(), 3);
        assert_eq!(replies[0]["error"]["code"], -32600);
        assert_eq!(replies[1]["error"]["code"], -32700);
        assert_eq!(replies[2]["id"], "ok");
    }

    #[cfg(windows)]
    #[test]
    fn requires_absolute_disk_path() {
        assert!(local_path(Path::new(r"C:\Veyra\mcp.json")));
        for bad in [
            r".\mcp.json",
            r"\\server\share\mcp.json",
            r"\\.\pipe\bad",
            r"C:mcp.json",
        ] {
            assert!(!local_path(Path::new(bad)));
        }
    }
}
