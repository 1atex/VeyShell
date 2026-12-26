use super::valid_destination;
use anyhow::{Result, bail, ensure};
use std::net::{Ipv4Addr, Ipv6Addr};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use veyra_i18n::tr;

pub(super) async fn reply(stream: &mut (impl AsyncWrite + Unpin), code: u8) -> Result<()> {
    stream.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
    Ok(())
}

pub(super) async fn connect(
    stream: &mut (impl AsyncRead + AsyncWrite + Unpin),
) -> Result<(String, u16)> {
    tr!(ensure!(stream.read_u8().await? == 5, "Требуется SOCKS5"));
    let n = usize::from(stream.read_u8().await?);
    let mut buf = [0; 255];
    stream.read_exact(&mut buf[..n]).await?;
    if !buf[..n].contains(&0) {
        stream.write_all(&[5, 255]).await?;
        tr!(bail!("Неподдерживаемый метод SOCKS"));
    }
    stream.write_all(&[5, 0]).await?;
    stream.read_exact(&mut buf[..4]).await?;
    if buf[..3] != [5, 1, 0] {
        reply(stream, 7).await?;
        tr!(bail!("Поддерживается только CONNECT"));
    }
    let host = match buf[3] {
        1 => Ipv4Addr::from(stream.read_u32().await?).to_string(),
        4 => Ipv6Addr::from(stream.read_u128().await?).to_string(),
        3 => {
            let n = usize::from(stream.read_u8().await?);
            stream.read_exact(&mut buf[..n]).await?;
            std::str::from_utf8(&buf[..n])
                .unwrap_or_default()
                .to_owned()
        }
        _ => {
            reply(stream, 8).await?;
            tr!(bail!("Неизвестный тип адреса"));
        }
    };
    let port = stream.read_u16().await?;
    if !valid_destination(&host, port) {
        reply(stream, 8).await?;
        tr!(bail!("Недопустимый адрес"));
    }
    Ok((host, port))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    #[tokio::test]
    async fn socks_domain_is_forwarded_without_lookup_or_consuming_payload() -> Result<()> {
        let (mut client, mut server) = duplex(128);
        client
            .write_all(b"\x05\x02\x02\x00\x05\x01\x00\x03\x0bfoo.invalid\x01\xbbGET")
            .await?;
        assert_eq!(connect(&mut server).await?, ("foo.invalid".into(), 443));
        assert_eq!(client.read_u16().await?, 0x0500);
        let mut data = [0; 3];
        server.read_exact(&mut data).await?;
        assert_eq!(&data, b"GET");
        Ok(())
    }

    #[tokio::test]
    async fn socks_supports_both_ip_families() -> Result<()> {
        for (request, host) in [
            (b"\x01\x7f\0\0\x01".as_slice(), "127.0.0.1"),
            (b"\x04\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x01".as_slice(), "::1"),
        ] {
            let (mut client, mut server) = duplex(128);
            client.write_all(b"\x05\x01\0\x05\x01\0").await?;
            client.write_all(request).await?;
            client.write_u16(22).await?;
            assert_eq!(connect(&mut server).await?, (host.to_owned(), 22));
        }
        Ok(())
    }

    #[tokio::test]
    async fn socks_rejects_unsupported_commands_and_invalid_destinations() -> Result<()> {
        for (request, status) in [
            (b"\x05\x03\0\x01".as_slice(), 7),
            (b"\x05\x02\0\x03".as_slice(), 7),
            (b"\x05\x01\0\x08".as_slice(), 8),
            (b"\x05\x01\0\x03\x03a\0b\0\x50".as_slice(), 8),
            (b"\x05\x01\0\x01\x7f\0\0\x01\0\0".as_slice(), 8),
        ] {
            let (mut client, mut server) = duplex(128);
            client.write_all(b"\x05\x01\0").await?;
            client.write_all(request).await?;
            assert!(connect(&mut server).await.is_err());
            assert_eq!(client.read_u16().await?, 0x0500);
            assert_eq!(client.read_u16().await?, 0x0500 + status);
        }
        Ok(())
    }
}
