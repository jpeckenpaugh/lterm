//! `#![no_std]` VT100 / ANSI byte-stream finite state machine.

/// Maximum number of numeric CSI parameters tracked per sequence.
pub const MAX_PARAMS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Ground,
    Escape,
    CsiEntry,
    CsiParam,
    CsiIntermediate,
    OscString,
    OscEsc,
    DcsIgnore,
    DcsEsc,
}

/// Actions emitted by [`Parser`] to the terminal state machine.
pub trait Perform {
    fn print(&mut self, ch: u32);
    fn execute(&mut self, byte: u8);
    fn csi_dispatch(&mut self, params: &[u16], private: bool, intermediate: Option<u8>, final_byte: u8);
    fn esc_dispatch(&mut self, byte: u8);
}

pub struct Parser {
    state: State,
    params: [u16; MAX_PARAMS],
    param_count: usize,
    current_param: u16,
    has_current_param: bool,
    private: bool,
    intermediate: Option<u8>,
    utf8_cp: u32,
    utf8_rem: u8,
}

impl Parser {
    pub const fn new() -> Self {
        Self {
            state: State::Ground,
            params: [0; MAX_PARAMS],
            param_count: 0,
            current_param: 0,
            has_current_param: false,
            private: false,
            intermediate: None,
            utf8_cp: 0,
            utf8_rem: 0,
        }
    }

    fn reset_csi(&mut self) {
        self.param_count = 0;
        self.current_param = 0;
        self.has_current_param = false;
        self.private = false;
        self.intermediate = None;
    }

    fn push_param(&mut self) {
        if self.param_count < MAX_PARAMS {
            self.params[self.param_count] = if self.has_current_param {
                self.current_param
            } else {
                0
            };
            self.param_count += 1;
        }
        self.current_param = 0;
        self.has_current_param = false;
    }

    pub fn advance<P: Perform>(&mut self, performer: &mut P, byte: u8) {
        // ESC always aborts current sequence and enters Escape (except inside OSC/DCS where ST may use ESC \).
        if byte == 0x1B && !matches!(self.state, State::OscString | State::DcsIgnore) {
            self.state = State::Escape;
            return;
        }

        match self.state {
            State::Ground => {
                if self.utf8_rem > 0 {
                    if (byte & 0xC0) == 0x80 {
                        self.utf8_cp = (self.utf8_cp << 6) | ((byte & 0x3F) as u32);
                        self.utf8_rem -= 1;
                        if self.utf8_rem == 0 {
                            performer.print(self.utf8_cp);
                        }
                        return;
                    } else {
                        self.utf8_rem = 0;
                    }
                }
                match byte {
                    0x00..=0x1F => performer.execute(byte),
                    0x20..=0x7E => performer.print(byte as u32),
                    0x7F => {}
                    0xC2..=0xDF => {
                        self.utf8_cp = (byte & 0x1F) as u32;
                        self.utf8_rem = 1;
                    }
                    0xE0..=0xEF => {
                        self.utf8_cp = (byte & 0x0F) as u32;
                        self.utf8_rem = 2;
                    }
                    0xF0..=0xF4 => {
                        self.utf8_cp = (byte & 0x07) as u32;
                        self.utf8_rem = 3;
                    }
                    _ => {}
                }
            }
            State::Escape => match byte {
                b'[' => {
                    self.reset_csi();
                    self.state = State::CsiEntry;
                }
                b']' => {
                    self.state = State::OscString;
                }
                b'P' => {
                    self.state = State::DcsIgnore;
                }
                0x20..=0x2F => {
                    // Intermediate; stay in Escape for simplicity
                }
                0x30..=0x7E => {
                    performer.esc_dispatch(byte);
                    self.state = State::Ground;
                }
                _ => {
                    self.state = State::Ground;
                }
            },
            State::CsiEntry => match byte {
                b'?' => {
                    self.private = true;
                    self.state = State::CsiParam;
                }
                b'0'..=b'9' => {
                    self.current_param = (byte - b'0') as u16;
                    self.has_current_param = true;
                    self.state = State::CsiParam;
                }
                b';' => {
                    self.push_param();
                    self.state = State::CsiParam;
                }
                0x20..=0x2F => {
                    self.intermediate = Some(byte);
                    self.state = State::CsiIntermediate;
                }
                0x40..=0x7E => {
                    performer.csi_dispatch(&[], self.private, self.intermediate, byte);
                    self.state = State::Ground;
                }
                0x00..=0x1F => performer.execute(byte),
                _ => self.state = State::Ground,
            },
            State::CsiParam => match byte {
                b'0'..=b'9' => {
                    self.current_param = self
                        .current_param
                        .saturating_mul(10)
                        .saturating_add((byte - b'0') as u16);
                    self.has_current_param = true;
                }
                b';' => {
                    self.push_param();
                }
                0x20..=0x2F => {
                    self.intermediate = Some(byte);
                    self.state = State::CsiIntermediate;
                }
                0x40..=0x7E => {
                    if self.has_current_param || self.param_count > 0 {
                        self.push_param();
                    }
                    let count = self.param_count;
                    performer.csi_dispatch(
                        &self.params[..count],
                        self.private,
                        self.intermediate,
                        byte,
                    );
                    self.state = State::Ground;
                }
                0x00..=0x1F => performer.execute(byte),
                _ => self.state = State::Ground,
            },
            State::CsiIntermediate => match byte {
                0x20..=0x2F => {
                    self.intermediate = Some(byte);
                }
                0x40..=0x7E => {
                    if self.has_current_param || self.param_count > 0 {
                        self.push_param();
                    }
                    let count = self.param_count;
                    performer.csi_dispatch(
                        &self.params[..count],
                        self.private,
                        self.intermediate,
                        byte,
                    );
                    self.state = State::Ground;
                }
                _ => self.state = State::Ground,
            },
            State::OscString => match byte {
                0x07 => self.state = State::Ground,
                0x1B => self.state = State::OscEsc,
                _ => {}
            },
            State::OscEsc => match byte {
                b'\\' => self.state = State::Ground,
                _ => self.state = State::OscString,
            },
            State::DcsIgnore => match byte {
                0x1B => self.state = State::DcsEsc,
                _ => {}
            },
            State::DcsEsc => match byte {
                b'\\' => self.state = State::Ground,
                _ => self.state = State::DcsIgnore,
            },
        }
    }
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}
