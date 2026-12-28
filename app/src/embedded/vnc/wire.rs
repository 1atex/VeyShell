use super::{Frame, Shared, State};
use des::{
    Des,
    cipher::{Block, BlockCipherEncrypt, Key, KeyInit},
};
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use zeroize::{Zeroize, Zeroizing};

type Size = (u16, u16);
const PIXELS: usize = 4096 * 2160;
const DESKTOP_SIZE: i32 = -223;

async fn bytes<const N: usize>(r: &mut (impl AsyncRead + Unpin)) -> Result<[u8; N], State> {
    let mut buffer = [0; N];
    r.read_exact(&mut buffer).await?;
    Ok(buffer)
}

async fn discard(r: &mut (impl AsyncRead + Unpin), mut count: usize) -> Result<(), State> {
    if count > 1024 * 1024 {
        return Err(State::Invalid);
    }
    let mut scratch = [0; 4096];
    while count > 0 {
        let n = count.min(scratch.len());
        r.read_exact(&mut scratch[..n]).await?;
        count -= n;
    }
    Ok(())
}

async fn auth(
    stream: &mut (impl AsyncRead + AsyncWrite + Unpin),
    password: Zeroizing<String>,
) -> Result<(), State> {
    let version = match &bytes::<12>(stream).await? {
        b"RFB 003.008\n" => 8,
        b"RFB 003.007\n" => 7,
        b"RFB 003.003\n" => 3,
        _ => return Err(State::Invalid),
    };
    stream
        .write_all(match version {
            8 => b"RFB 003.008\n",
            7 => b"RFB 003.007\n",
            _ => b"RFB 003.003\n",
        })
        .await?;
    // Only allow None when the user explicitly left the password empty.
    let wanted = if password.is_empty() { 1u8 } else { 2 };
    let mut modes = [0; 255];
    let offered = if version == 3 {
        modes[0] = u8::try_from(stream.read_u32().await?).map_err(|_| State::Unsupported)?;
        if modes[0] == 0 {
            return Err(State::Denied);
        }
        &modes[..1]
    } else {
        let n = stream.read_u8().await? as usize;
        if n == 0 {
            return Err(State::Denied);
        }
        stream.read_exact(&mut modes[..n]).await?;
        &modes[..n]
    };
    if !offered.contains(&wanted) {
        return Err(if offered.contains(&2) {
            State::NeedPassword
        } else {
            State::Unsupported
        });
    }
    if version != 3 {
        stream.write_u8(wanted).await?;
    }
    if wanted == 2 {
        // Classic VNC reverses each byte's bit order in the DES key.
        let mut response = Zeroizing::new(bytes::<16>(stream).await?);
        let mut key = Key::<Des>::default();
        for (dst, src) in key.iter_mut().zip(password.bytes()) {
            *dst = src.reverse_bits();
        }
        let cipher = Des::new(&key);
        key.zeroize();
        for chunk in response.chunks_exact_mut(8) {
            let mut block = Block::<Des>::default();
            block.copy_from_slice(chunk);
            cipher.encrypt_block(&mut block);
            chunk.copy_from_slice(&block);
            block.zeroize();
        }
        drop(cipher);
        stream.write_all(&response[..]).await?;
    }
    drop(password);
    if (version == 8 || wanted == 2) && stream.read_u32().await? != 0 {
        return Err(State::Denied);
    }
    Ok(())
}

fn checked_size(w: u16, h: u16) -> Result<Size, State> {
    if w == 0 || h == 0 || w > 8192 || h > 8192 || w as usize * h as usize > PIXELS {
        Err(State::TooLarge)
    } else {
        Ok((w, h))
    }
}

pub(super) fn request((w, h): Size, incremental: bool) -> [u8; 10] {
    let [a, b] = w.to_be_bytes();
    let [c, d] = h.to_be_bytes();
    [3, incremental.into(), 0, 0, 0, 0, a, b, c, d]
}

pub(super) async fn start(
    stream: &mut (impl AsyncRead + AsyncWrite + Unpin),
    password: Zeroizing<String>,
) -> Result<Size, State> {
    auth(stream, password).await?;
    stream.write_u8(1).await?; // Always share the desktop with existing clients.
    let size = checked_size(stream.read_u16().await?, stream.read_u16().await?)?;
    let _ = bytes::<16>(stream).await?;
    let length = stream.read_u32().await?;
    discard(stream, length as usize).await?;
    // 32-bit little-endian true colour, R:16 G:8 B:0. Ignore server padding.
    stream
        .write_all(&[
            0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0,
        ])
        .await?;
    stream
        .write_all(&[2, 0, 0, 2, 0, 0, 0, 0, 255, 255, 255, 33])
        .await?;
    stream.write_all(&request(size, false)).await?;
    Ok(size)
}

struct Patch {
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    offset: usize,
}

fn publish(
    shared: &Shared,
    size: Size,
    patches: &[Patch],
    pixels: &mut Vec<u8>,
) -> Result<(), State> {
    let (width, height) = size;
    let stride = width as usize * 4;
    let mut locked = shared.state.lock().unwrap();
    if locked.0 == State::Congested {
        return Err(State::Congested);
    }
    // A single, full-screen raw rectangle is already the complete BGRA
    // desktop. Swap it in directly and recycle the previous allocation
    // when the renderer has finished with it.
    if patches.len() == 1 && pixels.len() == stride * height as usize {
        let previous = locked.1.replace(Arc::new(Frame {
            width,
            height,
            bgra: std::mem::take(pixels),
        }));
        locked.0 = State::Live;
        drop(locked);
        if let Some(frame) = previous.and_then(Arc::into_inner) {
            *pixels = frame.bgra;
        }
        return Ok(());
    }
    if locked
        .1
        .as_ref()
        .is_none_or(|f| f.width != width || f.height != height)
    {
        let length = stride * height as usize;
        let mut bgra = Vec::new();
        bgra.try_reserve_exact(length)
            .map_err(|_| State::TooLarge)?;
        bgra.resize(length, 0);
        bgra.iter_mut().skip(3).step_by(4).for_each(|p| *p = 255);
        locked.1 = Some(Arc::new(Frame {
            width,
            height,
            bgra,
        }));
    }
    let frame = Arc::make_mut(locked.1.as_mut().unwrap());
    for patch in patches {
        let row = patch.width * 4;
        for i in 0..patch.height {
            let dst = (patch.y + i) * stride + patch.x * 4;
            let src = patch.offset + i * row;
            frame.bgra[dst..dst + row].copy_from_slice(&pixels[src..src + row]);
        }
    }
    locked.0 = State::Live;
    Ok(())
}

pub(super) async fn update(
    reader: &mut (impl AsyncRead + Unpin),
    event: u8,
    size: Size,
    scratch: &mut Vec<u8>,
    shared: &Shared,
) -> Result<(Option<Size>, bool), State> {
    match event {
        0 => {}
        1 => {
            let _ = bytes::<3>(reader).await?;
            let n = reader.read_u16().await?;
            discard(reader, n as usize * 6).await?;
            return Ok((None, false));
        }
        2 => return Ok((None, false)), // Bell
        3 => {
            // No clipboard integration. Do not retain or interpret server text.
            let _ = bytes::<3>(reader).await?;
            let n = reader.read_u32().await?;
            discard(reader, n as usize).await?;
            return Ok((None, false));
        }
        _ => return Err(State::Invalid),
    }
    let _ = reader.read_u8().await?;
    let count = reader.read_u16().await?;
    if count > 8192 {
        return Err(State::Invalid);
    }
    let mut patches = Vec::with_capacity(count as usize);
    scratch.clear();
    for index in 0..count {
        let x = reader.read_u16().await?;
        let y = reader.read_u16().await?;
        let width = reader.read_u16().await?;
        let height = reader.read_u16().await?;
        let encoding = reader.read_i32().await?;
        if encoding == DESKTOP_SIZE && index + 1 == count {
            let resized = checked_size(width, height)?;
            publish(shared, resized, &[], scratch)?;
            return Ok((Some(resized), true));
        }
        if encoding != 0
            || width == 0
            || height == 0
            || x.checked_add(width).is_none_or(|n| n > size.0)
            || y.checked_add(height).is_none_or(|n| n > size.1)
        {
            return Err(State::Invalid);
        }
        let offset = scratch.len();
        let length = width as usize * height as usize * 4;
        if offset + length > PIXELS * 4 {
            return Err(State::TooLarge);
        }
        if offset + length > scratch.capacity() {
            let limit = (offset + length).next_power_of_two().min(PIXELS * 4);
            scratch
                .try_reserve_exact(limit - offset)
                .map_err(|_| State::TooLarge)?;
        }
        scratch.resize(offset + length, 0);
        reader.read_exact(&mut scratch[offset..]).await?;
        for p in scratch[offset + 3..].iter_mut().step_by(4) {
            *p = 255;
        }
        patches.push(Patch {
            x: x as usize,
            y: y as usize,
            width: width as usize,
            height: height as usize,
            offset,
        });
    }
    publish(shared, size, &patches, scratch)?;
    Ok((Some(size), false))
}
