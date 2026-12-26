use super::{Event, Events};
use anyhow::{Result, bail, ensure};
use russh::{client, keys::HashAlg, keys::PublicKeyOrCertificate};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::Path,
};
use tokio::sync::oneshot;
use veyra_i18n::tr;

pub struct Verifier {
    pub(super) x11: super::x11::Gate,
    pub gateway: bool,
    pub address: String,
    pub pins: std::path::PathBuf,
    pub events: Events,
    pub expected: Option<String>,
    pub fingerprint: Option<oneshot::Sender<(String, String)>>,
    pub lifetime: Option<oneshot::Sender<()>>,
}

pub(super) fn verify(path: &Path, address: &str, fingerprint: &str, save: bool) -> Result<bool> {
    fs::create_dir_all(path.parent().unwrap())?;
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)?;
    file.lock()?;
    let mut pins = String::new();
    file.read_to_string(&mut pins)?;
    for line in pins.lines() {
        let Some((name, key)) = line.split_once(' ') else {
            tr!(bail!("Повреждён файл ключей серверов"))
        };
        if name == address {
            tr!(ensure!(
                key == fingerprint,
                "Ключ сервера изменился. Подключение заблокировано.\nСохранённый ключ: {key}\nПолучен: {fingerprint}"
            ));
            return Ok(true);
        }
    }
    if save {
        writeln!(file, "{address} {fingerprint}")?;
        file.sync_data()?;
    }
    Ok(save)
}

impl client::Handler for Verifier {
    type Error = anyhow::Error;
    async fn server_channel_open_x11(
        &mut self,
        channel: russh::Channel<client::Msg>,
        _: &str,
        _: u32,
        reply: client::ChannelOpenHandle,
        _: &mut client::Session,
    ) -> Result<()> {
        self.x11.incoming(channel, reply).await;
        Ok(())
    }
    async fn disconnected(&mut self, reason: client::DisconnectReason<Self::Error>) -> Result<()> {
        // An explicit SSH disconnect is a server decision, not a lost network.
        match reason {
            client::DisconnectReason::ReceivedDisconnect(_) => {
                if let Some(tx) = self.lifetime.take() {
                    let _ = tx.send(());
                }
                Ok(())
            }
            client::DisconnectReason::Error(e) => Err(e),
        }
    }
    async fn check_server_key(&mut self, host: &PublicKeyOrCertificate) -> Result<bool> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = host else {
            tr!(bail!("Сертификаты хоста не поддерживаются"))
        };
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        if let Some(expected) = &self.expected {
            tr!(ensure!(
                &fingerprint == expected,
                "Изменился отпечаток сервера. Подключение заблокировано"
            ));
        } else if !verify(&self.pins, &self.address, &fingerprint, false)? {
            let (reply, accept) = oneshot::channel();
            self.events.send(Event::Verify {
                gateway: self.gateway,
                address: self.address.clone(),
                fingerprint: fingerprint.clone(),
                reply,
            })?;
            tr!(ensure!(accept.await?, "Ключ сервера отклонён"));
            verify(&self.pins, &self.address, &fingerprint, true)?;
        }
        if let Some(tx) = self.fingerprint.take() {
            let _ = tx.send((fingerprint, key.to_openssh()?));
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::{
        client::Handler,
        keys::{Algorithm, PrivateKey},
    };
    use std::{
        sync::{Arc, mpsc},
        time::Duration,
    };

    #[tokio::test(flavor = "current_thread")]
    async fn second_handshake_accepts_only_first_host_without_another_prompt() {
        let host = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
        let key = host.public_key();
        let presented = PublicKeyOrCertificate::from(key.clone());
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        let dir = tempfile::tempdir().unwrap();
        let pins = dir.path().join("pins");
        let (tx, events) = mpsc::sync_channel(2);
        let mut verifier = Verifier {
            x11: Default::default(),
            gateway: false,
            address: "[test]:22".into(),
            pins: pins.clone(),
            events: Events {
                tx,
                wake: Arc::new(|| {}),
                pending: Default::default(),
            },
            expected: Some("different".into()),
            fingerprint: None,
            lifetime: Some(oneshot::channel().0),
        };
        let attempt = tokio::time::timeout(
            Duration::from_secs(1),
            verifier.check_server_key(&presented),
        )
        .await
        .unwrap();
        assert!(attempt.is_err());
        verifier.expected = Some(fingerprint);
        assert!(
            tokio::time::timeout(
                Duration::from_secs(1),
                verifier.check_server_key(&presented)
            )
            .await
            .unwrap()
            .unwrap()
        );
        assert!(!pins.exists());
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn first_use_pins_once_and_blocks_replacement() {
        let dir = std::env::temp_dir().join(format!("veyra-test-{}", std::process::id()));
        let path = dir.join("pins");
        assert!(!verify(&path, "a:22", "k1", false).unwrap());
        assert!(verify(&path, "a:22", "k1", true).unwrap());
        assert!(verify(&path, "a:22", "k1", false).unwrap());
        assert!(verify(&path, "a:22", "k2", true).is_err());
        assert!(!verify(&path, "a:23", "k2", false).unwrap());
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
