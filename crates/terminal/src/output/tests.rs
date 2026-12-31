use super::*;
use crate::{Size, Terminal};

fn terminal() -> Terminal {
    Terminal::new(Size { cols: 48, rows: 4 })
}

#[test]
fn bash_excludes_echo_and_prompt_handles_progress_blank_lines_and_empty_commands() {
    let mut t = terminal();
    t.feed(b"\x1b[?2004huser@host:~$ ");
    t.input_sent(true);
    t.feed(b"status\r\n\x1b[?2004l\r10%\r100%\r\n\r\n\x1b[?2004h$ ");
    t.input_sent(true);
    t.feed(b"printf 100%%\r\n\x1b[?2004l\r100%\x1b[?2004h$ ");
    assert_eq!(t.last_output(1).unwrap(), "100%");
    t.input_sent(true);
    t.feed(b"true\r\n\x1b[?2004l\r\x1b[?2004h$ ");
    assert_eq!(t.last_output(1), Err(OutputError::Empty));
    assert_eq!(t.last_output(3).unwrap(), "100%\r\n\r\n100%");
}

#[test]
fn zsh_removes_right_padding_and_multiline_prompt() {
    let mut t = terminal();
    t.feed(b"% \x1b[?2004h");
    t.input_sent(true);
    t.feed(b"echo\x1b[?2004l\r\r\nok\x1b[1m\x1b[7m%\x1b[0m      \r \r\r\x1b[Jfolder\r\n% \x1b[K\x1b[?2004h");
    assert_eq!(t.last_output(1).unwrap(), "ok");
}

#[test]
fn plain_pty_handles_changed_directory_and_missing_newline() {
    let mut t = terminal();
    t.feed(b"user@box:~$ ");
    t.input_sent(false);
    t.feed(b"printf ok");
    t.input_sent(true);
    t.feed(b"\r\nokuser@box:~$ ");
    assert_eq!(t.last_output(1).unwrap(), "ok");
    t.input_sent(true);
    t.feed(b"cd /tmp; pwd\r\n/tmp\r\nuser@box:/tmp$ ");
    assert_eq!(t.last_output(2).unwrap(), "ok\r\n/tmp\r\n");
    assert_eq!(t.last_output(3), Err(OutputError::Unavailable));
    t.restart();
    assert_eq!(t.output_count(), 0);
}

#[test]
fn markers_survive_fragmentation_and_ignore_alternate_screen_and_ansi() {
    let mut t = terminal();
    for b in "login\r\n\x1b]133;A\x07$ test\r\n\x1b]133;C\x07\x1b[38;2;8;8;8mПривет\x1b[0m\x1b[8mhidden\x1b[28m\r\n\x1b[?1049hvim\r\n\x1b[?1049l\x1b]133;D;0\x07$ \x1b]633;C\x1b\\two\x1b]633;D\x1b\\".as_bytes() {
        t.feed(&[*b]);
    }
    assert_eq!(t.last_output(2).unwrap(), "Привет\r\ntwo");
    t.feed(b"\x1b]133;C\x07pending");
    assert_eq!(t.last_output(1).unwrap(), "two");
}

#[test]
fn limits_do_not_substitute_an_older_result() {
    let mut t = terminal();
    for i in 0..105 {
        t.feed(format!("\x1b]133;C\x07{i}\x1b]133;D\x07").as_bytes());
    }
    assert_eq!(t.output_count(), COMMANDS);
    assert!(t.last_output(100).unwrap().starts_with("5\r\n6\r\n"));
    t.feed(b"\x1b]133;C\x07");
    t.feed(&vec![b'x'; LIMIT + 1]);
    t.feed(b"\x1b]133;D\x07");
    assert_eq!(t.last_output(1), Err(OutputError::TooLarge));
    t.feed(b"\x1b]133;C\x07recovered\x1b]133;D\x07");
    assert_eq!(t.last_output(1).unwrap(), "recovered");
}

#[test]
fn large_line_and_trailing_newline_exactly_at_limit_are_preserved() {
    let mut history = History::default();
    history.feed(b"\x1b]133;C\x07", |_| {});
    history.feed(&vec![b'x'; LIMIT - 1], |_| {});
    history.feed(b"\r\n\x1b]133;D\x07", |_| {});
    assert_eq!(history.last(1).unwrap(), "x".repeat(LIMIT - 1) + "\r\n");
    assert_eq!(history.capture.line.capacity(), 0);
}

#[test]
fn oversized_capture_releases_scratch_without_losing_other_commands() {
    let mut history = History::default();
    history.feed(b"\x1b]133;C\x07saved\x1b]133;D\x07\x1b]133;C\x07", |_| {});
    history.feed(&vec![b'x'; LIMIT - 1], |_| {});
    history.feed(b"\r\nextra\r\n", |_| {});
    assert_eq!(history.capture.current.capacity(), 0);
    history.feed(b"\x1b]133;D\x07", |_| {});
    assert_eq!(history.last(1), Err(OutputError::TooLarge));
    assert_eq!(history.capture.saved[0].as_deref(), Some("saved"));
    assert!(history.capture.line.capacity() <= RETAIN_SCRATCH);
    assert_eq!(history.capture.current.capacity(), 0);
}

#[test]
fn wheel_retains_partial_deltas_and_scroll_position_during_output() {
    let mut t = terminal();
    assert_eq!(t.history(), (0, 0));
    t.feed(b"0\r\n1\r\n2\r\n3\r\n4\r\n5\r\n");
    assert_eq!(t.wheel(15, false), 0);
    assert_eq!(t.wheel(15, false), 1);
    assert_eq!(t.wheel(-120, false), -4);
    t.scroll(2);
    t.feed(b"6\r\n");
    assert_eq!(t.history(), (3, 4));
    t.follow();
    assert_eq!(t.history(), (0, 4));
    t.feed(b"\x1b[?1049h");
    assert!(t.reports_wheel());
    assert_eq!(t.history(), (0, 0));
    assert_eq!(t.wheel(60, true), 0);
    assert_eq!(t.wheel(60, true), 1);
}
