use super::{Event, Events, Login, Method, trust::Verifier};
use anyhow::{Context, Result, bail, ensure};
use russh::{
    MethodKind,
    client::{AuthResult, Handle, KeyboardInteractiveAuthResponse as Response, Prompt},
    keys::{
        PrivateKeyWithHashAlg,
        agent::{AgentIdentity, client::AgentClient},
        load_secret_key,
    },
};
use std::sync::Arc;
use tokio::sync::oneshot;
use veyra_i18n::tr;
use zeroize::Zeroizing;

pub(super) async fn authenticate(
    login: &mut Login,
    ssh: &mut Handle<Verifier>,
    out: &Events,
    gateway: bool,
) -> Result<()> {
    let secret = std::mem::take(&mut login.secret);
    let user = login.user.as_str();
    let result = match login.method {
        Method::Interactive => return keyboard(login, ssh, out, gateway, None).await,
        Method::Agent => agent(ssh, user).await?,
        Method::Form => {
            if let Some(path) = &login.key {
                let pass = (!secret.is_empty()).then_some(secret.as_str());
                let key = load_secret_key(path, pass).context(tr!("Не удалось открыть ключ"))?;
                let hash = ssh.best_supported_rsa_hash().await?.flatten();
                ssh.authenticate_publickey(user, PrivateKeyWithHashAlg::new(Arc::new(key), hash))
                    .await?
            } else {
                // Discover methods on the verified transport before sending a secret.
                // A failed password attempt must never be retried through PAM.
                let AuthResult::Failure {
                    partial_success: false,
                    remaining_methods,
                } = ssh.authenticate_none(user).await?
                else {
                    tr!(bail!("Сервер отклонил данные для входа"));
                };
                if remaining_methods.contains(&MethodKind::Password) {
                    ssh.authenticate_password(user, secret.as_str()).await?
                } else if remaining_methods.contains(&MethodKind::KeyboardInteractive) {
                    return keyboard(login, ssh, out, gateway, Some(secret)).await;
                } else {
                    tr!(bail!("Сервер отклонил данные для входа"));
                }
            }
        }
    };
    drop(secret);
    match result {
        AuthResult::Success => Ok(()),
        AuthResult::Failure {
            partial_success: true,
            remaining_methods,
        } if remaining_methods.contains(&MethodKind::KeyboardInteractive) => {
            keyboard(login, ssh, out, gateway, None).await
        }
        AuthResult::Failure {
            partial_success: true,
            ..
        } => tr!(bail!(
            "Сервер требует дополнительный способ входа, отличный от keyboard-interactive"
        )),
        _ => tr!(bail!("Сервер отклонил данные для входа")),
    }
}

#[cfg(all(windows, test))]
pub(crate) fn pipe_name() -> &'static str {
    static PIPE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        format!(r"\\.\pipe\veyra-test-{:032x}", rand::random::<u128>())
    });
    &PIPE
}
#[cfg(all(windows, not(test)))]
fn pipe_name() -> &'static str {
    r"\\.\pipe\openssh-ssh-agent"
}

async fn agent(ssh: &mut Handle<Verifier>, user: &str) -> Result<AuthResult> {
    #[cfg(windows)]
    let mut pipe = AgentClient::connect_named_pipe(pipe_name())
        .await
        .context(tr!(
            "Не удалось подключиться к OpenSSH Authentication Agent в Windows"
        ))?;
    #[cfg(not(windows))]
    let mut pipe = AgentClient::connect_env().await?;
    if let Some(binding) = ssh.agent_session_binding() {
        // Older agents may return SSH_AGENT_FAILURE for session-bind.
        let _ = pipe.bind_session(binding, false).await;
    }
    let identities = pipe
        .request_identities()
        .await
        .context(tr!("Не удалось запросить ключи SSH Agent"))?;
    let hash = ssh.best_supported_rsa_hash().await?.flatten();
    let mut attempted = 0;
    for identity in identities {
        let AgentIdentity::PublicKey { key, .. } = identity else {
            continue;
        };
        attempted += 1;
        let result = ssh
            .authenticate_publickey_with(user, key, hash, &mut pipe)
            .await
            .context(tr!("SSH Agent не смог подписать запрос"))?;
        if !matches!(&result,AuthResult::Failure{partial_success:false,remaining_methods} if remaining_methods.contains(&MethodKind::PublicKey))
        {
            return Ok(result);
        }
        if attempted == 5 {
            break;
        }
    }
    tr!(ensure!(
        attempted > 0,
        "В SSH Agent нет обычных ключей. Добавьте ключ через ssh-add."
    ));
    tr!(bail!(
        "Сервер не принял ключи SSH Agent. Проверено ключей — {attempted}."
    ))
}

fn label(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(320)
        .collect()
}

fn pam_password(user: &str, name: &str, instructions: &str, prompts: &[Prompt]) -> bool {
    let [prompt] = prompts else {
        return false;
    };
    if prompt.echo || !name.is_empty() || !instructions.is_empty() {
        return false;
    }
    let text = prompt.prompt.trim_matches([' ', '\t']);
    if text.eq_ignore_ascii_case("Password:") {
        return true;
    }
    // FreeBSD OpenPAM's remote default is "Password for %u@%h:".
    // %h is the server's own hostname, which may differ from the dialed IP.
    let Some(host) = text
        .strip_prefix("Password for ")
        .and_then(|s| s.strip_prefix(user))
        .and_then(|s| s.strip_prefix('@'))
        .and_then(|s| s.strip_suffix(':'))
    else {
        return false;
    };
    !host.is_empty()
        && host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
}

async fn keyboard(
    login: &Login,
    ssh: &mut Handle<Verifier>,
    out: &Events,
    gateway: bool,
    mut password: Option<Zeroizing<String>>,
) -> Result<()> {
    let mut response = ssh
        .authenticate_keyboard_interactive_start(login.user.as_str(), None)
        .await?;
    let mut count = 0;
    for _ in 0..16 {
        match response {
            Response::Success => return Ok(()),
            Response::Failure { .. } => tr!(bail!("Сервер отклонил интерактивный вход")),
            Response::InfoRequest {
                name,
                instructions,
                prompts,
            } => {
                count += prompts.len();
                tr!(ensure!(
                    count <= 16,
                    "Слишком много запросов при интерактивном входе"
                ));
                let mut answers = Zeroizing::new(Vec::new());
                // Consume even on a mismatch. Subsequent rounds may be MFA.
                let mut automatic = password.take().filter(|value| {
                    !value.is_empty()
                        && value.len() <= 4096
                        && pam_password(&login.user, &name, &instructions, &prompts)
                });
                for prompt in prompts {
                    if let Some(mut answer) = automatic.take() {
                        answers.push(std::mem::take(&mut *answer));
                        continue;
                    }
                    let (reply, accept) = oneshot::channel();
                    let role = if gateway {
                        tr!("Шлюз")
                    } else {
                        tr!("Сервер")
                    };
                    let header = format!(
                        "{role} · {}@[{}] · {}",
                        label(&login.user),
                        login.host,
                        login.port
                    );
                    let details = [name.as_str(), instructions.as_str(), prompt.prompt.as_str()]
                        .into_iter()
                        .map(label)
                        .filter(|s| !s.trim().is_empty())
                        .collect::<Vec<_>>()
                        .join("\n");
                    out.post(Event::Challenge {
                        message: tr!(format!("{header}\nЗапрос от сервера\n{details}")),
                        reply,
                    })
                    .await?;
                    let mut answer = accept
                        .await
                        .ok()
                        .flatten()
                        .context(tr!("Интерактивный вход отменён"))?;
                    tr!(ensure!(answer.len() <= 4096, "Слишком длинный ответ"));
                    answers.push(std::mem::take(&mut *answer));
                }
                response = ssh
                    .authenticate_keyboard_interactive_respond(std::mem::take(&mut *answers))
                    .await?;
            }
        }
    }
    tr!(bail!("Сервер не завершил интерактивный вход"))
}

#[test]
fn pam_autofill_requires_one_unambiguous_hidden_password_prompt() {
    let prompt = |s: &str, echo| Prompt {
        prompt: s.into(),
        echo,
    };
    let matches = |s| pam_password("fixture", "", "", &[prompt(s, false)]);
    assert!(matches("Password: "));
    assert!(matches("Password for fixture@bsd.local:"));
    for other in [
        "Verification code:",
        "One-time password:",
        "New Password:",
        "Password for other@bsd.local:",
        "Password for fixture@bsd.local: OTP:",
        "Password:\n",
        "",
    ] {
        assert!(!matches(other));
    }
    let single = [prompt("Password:", false)];
    assert!(!pam_password("fixture", "MFA", "", &single));
    assert!(!pam_password("fixture", "", "Enter OTP", &single));
    assert!(!pam_password(
        "fixture",
        "",
        "",
        &[prompt("Password:", true)]
    ));
    assert!(!pam_password(
        "fixture",
        "",
        "",
        &[prompt("Password:", false), prompt("Code:", false)],
    ));
}
