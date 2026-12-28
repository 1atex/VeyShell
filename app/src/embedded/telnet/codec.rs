// RFC 854/855, 857/858, 1073 and 1091. Keep parsing state across TCP reads.
// The only supported subnegotiation request is TTYPE SEND. Match it in place
// so even an unterminated or very large subnegotiation holds no payload.
use zeroize::Zeroizing;

const IAC: u8 = 255;
const DONT: u8 = 254;
const DO: u8 = 253;
const WONT: u8 = 252;
const WILL: u8 = 251;
const SB: u8 = 250;
const SE: u8 = 240;

const BINARY: u8 = 0;
const ECHO: u8 = 1;
const SGA: u8 = 3;
const TTYPE: u8 = 24;
const NAWS: u8 = 31;

const HELLO: &[u8] = &[
    IAC, DO, ECHO, IAC, DO, SGA, IAC, WILL, SGA, IAC, WILL, TTYPE, IAC, WILL, NAWS,
];

#[derive(Clone, Copy)]
enum Parse {
    Data,
    Command,
    Option(u8),
    Suboption,
    SendType,
    TypeRequested,
    Skip,
    Subcommand(bool),
}

#[derive(Clone, Copy, PartialEq)]
enum OptionState {
    Disabled,
    Offered,
    Enabled,
}

pub(super) struct Codec {
    parse: Parse,
    after_cr: bool,
    local: [OptionState; 256],
    remote: [OptionState; 256],
    size: u32,
}

impl Codec {
    pub(super) fn new(size: u32) -> Self {
        let mut local = [OptionState::Disabled; 256];
        let mut remote = local;
        for request in HELLO.chunks_exact(3) {
            let options = if request[1] == WILL {
                &mut local
            } else {
                &mut remote
            };
            options[request[2] as usize] = OptionState::Offered;
        }
        Self {
            parse: Parse::Data,
            after_cr: false,
            local,
            remote,
            size,
        }
    }

    pub(super) fn hello(&self) -> &'static [u8] {
        HELLO
    }

    pub(super) fn resize(&mut self, size: u32) -> Option<Vec<u8>> {
        if self.size == size {
            return None;
        }
        self.size = size;
        (self.local[NAWS as usize] == OptionState::Enabled).then(|| self.window_size())
    }

    fn window_size(&self) -> Vec<u8> {
        let mut frame = vec![IAC, SB, NAWS];
        for byte in self.size.to_be_bytes() {
            escape(&mut frame, byte);
        }
        frame.extend([IAC, SE]);
        frame
    }

    fn negotiate(&mut self, command: u8, option: u8, reply: &mut Vec<u8>) {
        use OptionState::*;
        let us = matches!(command, DO | DONT);
        let (options, yes, no, supported) = if us {
            (
                &mut self.local,
                WILL,
                WONT,
                matches!(option, BINARY | SGA | NAWS | TTYPE),
            )
        } else {
            (
                &mut self.remote,
                DO,
                DONT,
                matches!(option, BINARY | SGA | ECHO),
            )
        };
        let state = &mut options[option as usize];
        if matches!(command, DONT | WONT) {
            if *state == Enabled {
                reply.extend([IAC, no, option]);
            }
            *state = Disabled;
        } else if !supported {
            reply.extend([IAC, no, option]);
        } else if *state != Enabled {
            if *state == Disabled {
                reply.extend([IAC, yes, option]);
            }
            *state = Enabled;
            if option == NAWS {
                reply.extend(self.window_size());
            }
        }
    }

    pub(super) fn receive(&mut self, bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
        use Parse::*;
        let mut data = Vec::with_capacity(bytes.len());
        let mut reply = Vec::new();
        for &byte in bytes {
            self.parse = match (self.parse, byte) {
                (Data, IAC) => Command,
                (Data, _) | (Command, IAC) => {
                    let nvt = self.remote[BINARY as usize] != OptionState::Enabled;
                    if !(nvt && self.after_cr && byte == 0) {
                        data.push(byte);
                    }
                    self.after_cr = nvt && byte == b'\r';
                    Data
                }
                (Command, WILL | WONT | DO | DONT) => Option(byte),
                (Command, SB) => Suboption,
                (Command, _) => Data,
                (Option(command), _) => {
                    self.negotiate(command, byte, &mut reply);
                    Data
                }
                (Suboption, TTYPE) => SendType,
                (SendType, 1) => TypeRequested,
                (Subcommand(asked), SE) => {
                    if asked && self.local[TTYPE as usize] == OptionState::Enabled {
                        reply.extend([IAC, SB, TTYPE, 0]);
                        reply.extend(b"xterm-256color");
                        reply.extend([IAC, SE]);
                    }
                    Data
                }
                (Subcommand(_), _) => Skip,
                (TypeRequested, IAC) => Subcommand(true),
                (_, IAC) => Subcommand(false),
                _ => Skip,
            };
        }
        (data, reply)
    }

    pub(super) fn encode(&self, input: &[u8]) -> (Zeroizing<Vec<u8>>, Vec<u8>) {
        let mut wire = Zeroizing::new(Vec::with_capacity(input.len() * 2));
        let mut echo = Vec::new();
        let nvt = self.local[BINARY as usize] != OptionState::Enabled;
        // Don't echo during negotiation, or replay terminal escape sequences.
        let local_echo =
            self.remote[ECHO as usize] == OptionState::Disabled && !input.contains(&0x1b);
        let mut bytes = input.iter().copied().peekable();
        while let Some(byte) = bytes.next() {
            if nvt && matches!(byte, b'\r' | b'\n') {
                // A keyboard Enter arrives as CR. Preserve explicit NVT pairs.
                let next = if byte == b'\r' && matches!(bytes.peek(), Some(0 | b'\n')) {
                    bytes.next().unwrap()
                } else {
                    b'\n'
                };
                wire.extend([b'\r', next]);
            } else {
                escape(&mut wire, byte);
            }
            if local_echo {
                match byte {
                    8 | 127 => echo.extend(b"\x08 \x08"),
                    b'\r' | b'\n' => echo.extend(b"\r\n"),
                    b'\t' | 32..=255 => echo.push(byte),
                    _ => {}
                }
            }
        }
        (wire, echo)
    }
}

fn escape(to: &mut Vec<u8>, byte: u8) {
    to.push(byte);
    if byte == IAC {
        to.push(byte);
    }
}
