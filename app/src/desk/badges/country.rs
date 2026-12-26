use super::{COUNTRIES, Panel, Workspace};
use crate::profiles::Profile;
use std::{
    ffi::c_void,
    net::IpAddr,
    ptr::null_mut,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Instant,
};
use veyra_i18n::tr;
use windows::{
    Win32::Networking::WinHttp::*,
    core::{HSTRING, w},
};

fn public_ip(host: &str) -> Option<IpAddr> {
    let ip = host.parse::<IpAddr>().ok()?;
    let public = match ip {
        IpAddr::V4(v) => !matches!(
            v.octets(),
            [0 | 10 | 127 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 0, 0 | 2, _]
                | [192, 88, 99, _]
                | [192, 168, ..]
                | [198, 18 | 19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
        ),
        IpAddr::V6(v) => {
            let [a, b, ..] = v.segments();
            (0x2000..=0x3fff).contains(&a)
                && !matches!(
                    (a, b),
                    (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0xfff)
                )
        }
    };
    public.then_some(ip)
}

fn decode(ip: IpAddr, bytes: &[u8]) -> Option<usize> {
    #[derive(serde::Deserialize)]
    struct Response {
        ip: IpAddr,
        country: String,
    }
    let reply: Response = serde_json::from_slice(bytes).ok()?;
    if reply.ip != ip {
        return None;
    }
    COUNTRIES
        .iter()
        .position(|c| c.code.eq_ignore_ascii_case(&reply.country))
}

struct Http(*mut c_void);
impl Http {
    fn new(raw: *mut c_void) -> Option<Self> {
        if raw.is_null() { None } else { Some(Self(raw)) }
    }
}
impl Drop for Http {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn lookup(ip: IpAddr) -> Option<usize> {
    let started = Instant::now();
    unsafe {
        let session = Http::new(WinHttpOpen(
            w!("VeyShell"),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            None,
            None,
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 3000, 3000, 3000, 3000).ok()?;
        let conn = Http::new(WinHttpConnect(session.0, w!("api.country.is"), 443, 0))?;
        let req = Http::new(WinHttpOpenRequest(
            conn.0,
            w!("GET"),
            &HSTRING::from(format!("/{ip}")),
            None,
            None,
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let disabled =
            WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        WinHttpSetOption(
            Some(req.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&disabled.to_ne_bytes()),
        )
        .ok()?;
        WinHttpSendRequest(req.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(req.0, null_mut()).ok()?;
        let mut status = 0u32;
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            None,
            Some((&raw mut status).cast()),
            &mut 4u32,
            null_mut(),
        )
        .ok()?;
        if status != 200 {
            return None;
        }
        let mut response = [0u8; 1024];
        let mut used = 0;
        while used < response.len() && started.elapsed().as_secs() < 10 {
            let rest = &mut response[used..];
            let mut n = 0;
            WinHttpReadData(req.0, rest.as_mut_ptr().cast(), rest.len() as u32, &mut n).ok()?;
            if n == 0 {
                return decode(ip, &response[..used]);
            }
            used += n as usize;
        }
        None
    }
}

pub(super) struct Request {
    profile: Profile,
    reply: Receiver<Option<usize>>,
}

impl Request {
    fn start(profile: &Profile, ip: IpAddr, wake: impl Fn() + Send + 'static) -> Option<Self> {
        let (tx, reply) = mpsc::channel();
        std::thread::Builder::new()
            .name("country".into())
            .spawn(move || {
                if tx.send(lookup(ip)).is_ok() {
                    wake();
                }
            })
            .ok()?;
        Some(Self {
            profile: profile.clone(),
            reply,
        })
    }

    fn poll(&self) -> Result<Option<usize>, TryRecvError> {
        match self.reply.try_recv() {
            Err(TryRecvError::Disconnected) => Ok(None),
            other => other,
        }
    }
}

#[derive(Default)]
pub(in crate::desk) struct Countries(Vec<Request>);

impl Countries {
    pub(in crate::desk) fn cancel(&mut self) {
        self.0.clear();
    }

    pub(super) fn remove(&mut self, profile: &Profile) {
        self.0.retain(|job| job.profile != *profile);
    }
}

impl Workspace {
    pub(crate) fn cancel_country(&mut self, profile: &Profile) {
        self.desk.countries.remove(profile);
    }

    pub(crate) fn follow_country(&mut self, old: &Profile, new: &Profile) {
        if old.same_endpoint(new) && old.badge == new.badge {
            for job in &mut self.desk.countries.0 {
                if job.profile == *old {
                    job.profile.clone_from(new);
                }
            }
        }
    }

    pub(crate) fn find_country(&mut self, profile: &Profile) {
        if self.desk.auto_country
            && profile.badge.flag.is_none()
            && self.desk.countries.0.len() < 4
            && let Some(ip) = public_ip(&profile.host)
            && let Some(job) = Request::start(profile, ip, self.wake_network())
        {
            self.desk.countries.0.push(job);
        }
    }

    pub(super) fn lookup_flag(&mut self) {
        let wake = self.wake_network();
        let d = &mut self.desk;
        d.panel = Some(Panel::Badges);
        let Some(profile) = self.book.entries.get(d.selected) else {
            return;
        };
        let b = &mut d.badges;
        if b.request.is_some() {
            return;
        }
        let Some(ip) = public_ip(&profile.host) else {
            b.status = tr!("Нужен публичный IP-адрес");
            return;
        };
        if crate::toolbox::approve(
            self.hwnd,
            &tr!(format!(
                "Отправить IP-адрес {ip} в api.country.is по HTTPS для определения страны?\n\nФлаг изменится только после сохранения."
            )),
        ) {
            b.request = Request::start(profile, ip, wake);
            b.status = if b.request.is_some() {
                tr!("Определяем страну…")
            } else {
                tr!("Не удалось начать запрос")
            };
        }
    }

    pub(crate) fn poll_country(&mut self) {
        let d = &mut self.desk;
        if let Some(job) = &d.badges.request
            && let Ok(result) = job.poll()
        {
            if d.panel == Some(Panel::Badges)
                && self.book.entries.get(d.selected) == Some(&job.profile)
            {
                if let Some(flag) = result {
                    d.badges.choose(flag);
                    d.badges.status = tr!("По IP · проверьте флаг");
                } else {
                    d.badges.status = tr!("Не удалось определить страну");
                }
            }
            d.badges.request = None;
            self.redraw();
        }
        for j in (0..self.desk.countries.0.len()).rev() {
            let Ok(result) = self.desk.countries.0[j].poll() else {
                continue;
            };
            let old = self.desk.countries.0.swap_remove(j).profile;
            if self.desk.auto_country
                && let Some(flag) = result
                && let Some(i) = self.book.entries.iter().position(|p| p == &old)
            {
                let mut new = old.clone();
                new.badge.flag = Some(flag);
                if self.book.set_badge(i, new.badge, None).is_ok() {
                    for tab in &mut self.tabs {
                        if tab.selected.as_ref() == Some(&old) {
                            tab.selected = Some(new.clone());
                        }
                    }
                    if let Some(row) = self.desk.saved.get_mut(i) {
                        row.badge = new.badge;
                        row.city = new.badge.country();
                    }
                    self.redraw();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_public_literals_are_eligible() {
        for host in [
            "localhost",
            "db.example",
            "user@8.8.8.8",
            "8.8.8.8:22",
            "8.8.8.8/path",
            "0.1.1.1",
            "127.0.0.1",
            "10.1.1.1",
            "172.20.1.1",
            "192.168.1.1",
            "169.254.1.1",
            "100.100.1.1",
            "192.0.0.1",
            "192.0.2.1",
            "198.18.1.1",
            "198.51.100.1",
            "203.0.113.1",
            "224.1.1.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:10.1.1.1",
            "fe80::1",
            "fd00::1",
            "ff00::1",
            "2001:db8::1",
            "2002:a00::1",
            "3fff:123::1",
        ] {
            assert!(public_ip(host).is_none(), "{host}");
        }
        for host in ["1.1.1.1", "2606:4700:4700::1111"] {
            assert!(public_ip(host).is_some());
        }
    }

    #[test]
    fn requires_matching_ip_and_known_iso_country() {
        let ip = "192.0.2.1".parse().unwrap();
        let index = decode(ip, br#"{"ip":"192.0.2.1","country":"DE"}"#).unwrap();
        assert_eq!(COUNTRIES[index].code, "DE");
        assert_eq!(decode(ip, br#"{"ip":"192.0.2.2","country":"DE"}"#), None);
        assert_eq!(decode(ip, br#"{"ip":"192.0.2.1","country":"XX"}"#), None);
        assert_eq!(decode(ip, br#"{"ip":"192.0.2.1","country":null}"#), None);
    }
}
