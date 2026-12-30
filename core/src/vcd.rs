//! Value Change Dump import/export, compatible with what sigrok-cli and
//! PulseView write (`-O vcd`), so captures move between the tools.

use crate::capture::Capture;
use crate::limits::*;

pub struct Imported {
    pub capture: Capture,
    pub names: Vec<String>,
}

pub fn export(cap: &Capture, nch: u8) -> String {
    let nch = nch.clamp(1, 8);
    let sr = cap.samplerate;
    let period_ns = 1e9 / sr;
    let (mut unit, mut per) = if (period_ns - period_ns.round()).abs() < 1e-9 {
        ("1 ns", period_ns.round())
    } else {
        ("1 ps", 1e12 / sr)
    };
    // Stamps are 64-bit. A long, slow capture needs a coarser unit to fit.
    for (coarser, per_second) in [("1 ns", 1e9), ("1 us", 1e6), ("1 ms", 1e3), ("1 s", 1.0)] {
        if cap.len() as f64 * per >= u64::MAX as f64 {
            (unit, per) = (coarser, per_second / sr);
        }
    }
    let stamp = |i: usize| (i as f64 * per).round() as u64;
    let id = |ch: u8| (b'!' + ch) as char;

    let mut s = String::new();
    s.push_str("$version webla 0.1.0 $end\n");
    s.push_str(&format!(
        "$comment\n  Acquisition with {nch}/{nch} channels at {}\n$end\n",
        fmt_rate(sr)
    ));
    s.push_str(&format!("$timescale {unit} $end\n$scope module webla $end\n"));
    for ch in 0..nch {
        s.push_str(&format!("$var wire 1 {} D{ch} $end\n", id(ch)));
    }
    s.push_str("$upscope $end\n$enddefinitions $end\n");
    if cap.is_empty() {
        return s;
    }
    let mask = ((1u16 << nch) - 1) as u8;
    let mut prev = cap.samples[0] & mask;
    s.push_str("#0");
    for ch in 0..nch {
        s.push_str(&format!(" {}{}", prev >> ch & 1, id(ch)));
    }
    s.push('\n');
    let mut pos = 0;
    while let Some(j) = cap.find_change(mask, prev, pos) {
        let cur = cap.samples[j] & mask;
        s.push_str(&format!("#{}", stamp(j)));
        let diff = cur ^ prev;
        for ch in 0..nch {
            if diff >> ch & 1 == 1 {
                s.push_str(&format!(" {}{}", cur >> ch & 1, id(ch)));
            }
        }
        s.push('\n');
        prev = cur;
        pos = j;
    }
    s.push_str(&format!("#{}\n", stamp(cap.len())));
    s
}

pub fn fmt_rate(sr: f64) -> String {
    if sr >= 1e6 && (sr / 1e6).fract() == 0.0 {
        format!("{} MHz", sr / 1e6)
    } else if sr >= 1e3 && (sr / 1e3).fract() == 0.0 {
        format!("{} kHz", sr / 1e3)
    } else {
        format!("{sr} Hz")
    }
}

fn unit_seconds(u: &str) -> Option<f64> {
    Some(match u {
        "s" => 1.0,
        "ms" => 1e-3,
        "us" => 1e-6,
        "ns" => 1e-9,
        "ps" => 1e-12,
        "fs" => 1e-15,
        _ => return None,
    })
}

fn parse_timescale(text: &str) -> Option<f64> {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let split = t.find(|c: char| !c.is_ascii_digit())?;
    let (num, unit) = t.split_at(split);
    Some(num.parse::<f64>().ok()? * unit_seconds(unit)?)
}

/// "… at 4 MHz" in sigrok's $comment.
fn rate_from_comment(words: &[&str]) -> Option<f64> {
    let i = words.iter().position(|w| *w == "at")?;
    let num: f64 = words.get(i + 1)?.parse().ok()?;
    let mult = match *words.get(i + 2)? {
        "Hz" => 1.0,
        "kHz" => 1e3,
        "MHz" => 1e6,
        "GHz" => 1e9,
        _ => return None,
    };
    Some(num * mult)
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Whitespace-separated tokens, each with the 1-based line it sits on.
struct Tokens<'a> {
    lines: std::iter::Enumerate<std::str::Lines<'a>>,
    cur: std::str::SplitAsciiWhitespace<'a>,
    line: usize,
}

impl<'a> Tokens<'a> {
    fn new(text: &'a str) -> Self {
        Tokens { lines: text.lines().enumerate(), cur: "".split_ascii_whitespace(), line: 0 }
    }
}

impl<'a> Iterator for Tokens<'a> {
    type Item = &'a str;
    fn next(&mut self) -> Option<&'a str> {
        loop {
            if let Some(t) = self.cur.next() {
                return Some(t);
            }
            let (n, l) = self.lines.next()?;
            self.line = n + 1;
            self.cur = l.split_ascii_whitespace();
        }
    }
}

fn check_rate(sr: f64, line: Option<usize>) -> Result<(), String> {
    if (MIN_IMPORT_RATE..=MAX_SAMPLERATE).contains(&sr) {
        return Ok(());
    }
    let place = line.map_or(String::new(), |l| format!("line {l}: "));
    if sr.is_finite() && sr > MAX_SAMPLERATE {
        Err(format!("{place}sample rate {sr} Hz is above the 1 GHz limit"))
    } else {
        Err(format!("{place}bad sample rate {sr} Hz"))
    }
}

fn too_many_changes(line: usize) -> String {
    format!("line {line}: more than {} value changes", commas(VCD_MAX_CHANGES as u64))
}

/// Keep echoed file text short.
fn clip(s: &str) -> String {
    s.chars().take(NAME_MAX_CHARS).collect()
}

pub fn import(text: &str) -> Result<Imported, String> {
    if text.len() > VCD_MAX_BYTES {
        return Err(format!(
            "file is {} bytes, more than the {} allowed",
            commas(text.len() as u64),
            commas(VCD_MAX_BYTES as u64)
        ));
    }
    if let Some(n) = text.lines().position(|l| l.len() > VCD_MAX_LINE) {
        return Err(format!("line {}: longer than {} bytes", n + 1, commas(VCD_MAX_LINE as u64)));
    }
    let mut tokens = Tokens::new(text);
    let mut timescale = 1e-9;
    let mut rate: Option<f64> = None;
    let mut vars = 0usize;
    let mut ids: Vec<String> = Vec::new();
    let mut names: Vec<String> = Vec::new();

    // Header.
    loop {
        let Some(tok) = tokens.next() else {
            return Err("no $enddefinitions: not a VCD file".into());
        };
        let at = tokens.line;
        let section = |tokens: &mut Tokens| -> Vec<String> {
            tokens.by_ref().take_while(|t| *t != "$end").map(str::to_owned).collect()
        };
        match tok {
            "$timescale" => {
                let body = section(&mut tokens).join("");
                timescale = parse_timescale(&body)
                    .filter(|t| t.is_finite() && *t > 0.0)
                    .ok_or_else(|| format!("line {at}: bad $timescale '{}'", clip(&body)))?;
            }
            "$comment" => {
                let body = section(&mut tokens);
                let words: Vec<&str> = body.iter().map(String::as_str).collect();
                if let Some(r) = rate_from_comment(&words) {
                    check_rate(r, Some(at))?;
                    rate = Some(r);
                }
            }
            "$var" => {
                vars += 1;
                if vars > VCD_MAX_VARS {
                    return Err(format!("line {at}: more than {} $var declarations", commas(VCD_MAX_VARS as u64)));
                }
                let body = section(&mut tokens);
                if body.len() >= 4 && body[1] == "1" && ids.len() < 8 {
                    ids.push(body[2].clone());
                    names.push(body[3..].join(" ").chars().take(NAME_MAX_CHARS).collect());
                }
            }
            "$enddefinitions" => {
                section(&mut tokens);
                break;
            }
            t if t.starts_with('$') => {
                section(&mut tokens);
            }
            _ => {}
        }
    }
    if ids.is_empty() {
        return Err("no 1-bit wires in the VCD".into());
    }

    // Body: collect (time, channel, level).
    let mut events: Vec<(u64, u8, bool)> = Vec::new();
    let mut time = 0u64;
    let mut max_time = 0u64;
    let mut times: Vec<u64> = Vec::new();
    let mut changes = 0usize;
    while let Some(tok) = tokens.next() {
        let first = tok.as_bytes()[0];
        match first {
            b'#' => {
                time = tok[1..].parse().map_err(|_| format!("line {}: bad timestamp '{}'", tokens.line, clip(tok)))?;
                max_time = max_time.max(time);
                if times.len() >= VCD_MAX_CHANGES {
                    return Err(format!("line {}: more than {} timestamps", tokens.line, commas(VCD_MAX_CHANGES as u64)));
                }
                times.push(time);
            }
            b'0' | b'1' | b'x' | b'X' | b'z' | b'Z' => {
                changes += 1;
                if changes > VCD_MAX_CHANGES {
                    return Err(too_many_changes(tokens.line));
                }
                // Several variables may share an id.
                for (ch, _) in ids.iter().enumerate().filter(|(_, id)| *id == &tok[1..]) {
                    events.push((time, ch as u8, first == b'1'));
                }
            }
            b'b' | b'B' | b'r' | b'R' => {
                changes += 1;
                if changes > VCD_MAX_CHANGES {
                    return Err(too_many_changes(tokens.line));
                }
                // A vector or real value, then its identifier. "b1 !" sets a 1-bit wire.
                let id = tokens.next();
                let vector = matches!(first, b'b' | b'B');
                for (ch, _) in ids.iter().enumerate().filter(|(_, i)| vector && Some(i.as_str()) == id) {
                    events.push((time, ch as u8, tok.ends_with('1')));
                }
            }
            b'$' if tok == "$comment" => tokens.by_ref().take_while(|t| *t != "$end").for_each(drop),
            _ => {} // $dumpvars, $end, …
        }
    }

    let sr = match rate {
        Some(r) => r,
        None => {
            times.sort_unstable();
            times.dedup();
            let step = times.windows(2).fold(0, |g, w| gcd(g, w[1] - w[0]));
            let r = if step == 0 { 1.0 / timescale } else { 1.0 / (step as f64 * timescale) };
            // 1e-9 isn't exact in binary: 1 / 1e-9 is 999999999.9999999. Snap float noise to whole Hz.
            let whole = r.round();
            if (r - whole).abs() <= r * 1e-12 { whole } else { r }
        }
    };
    check_rate(sr, None)?;
    let to_idx = |t: u64| (t as f64 * timescale * sr).round() as u64;
    let last_event = events.iter().map(|e| to_idx(e.0).saturating_add(1)).max().unwrap_or(0);
    let n = to_idx(max_time).max(last_event);
    if n > MAX_SAMPLES {
        return Err(format!(
            "capture too long ({} samples, limit {})",
            commas(n),
            commas(MAX_SAMPLES)
        ));
    }
    let n = n as usize;

    events.sort_by_key(|e| e.0);
    let mut samples = vec![0u8; n];
    let mut state = 0u8;
    let mut from = 0usize;
    for (t, ch, level) in events {
        let idx = (to_idx(t) as usize).min(n);
        if idx > from {
            samples[from..idx].fill(state);
            from = idx;
        }
        if level {
            state |= 1 << ch;
        } else {
            state &= !(1 << ch);
        }
    }
    samples[from..].fill(state);
    Ok(Imported {
        capture: Capture::from_samples(samples, sr),
        names,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_demo() {
        for cap in [crate::demo::demo_capture(), crate::demo::demo_sensors()] {
            let text = export(&cap, 8);
            let back = import(&text).unwrap();
            assert_eq!(back.capture.samplerate, cap.samplerate);
            assert_eq!(back.capture.samples, cap.samples);
            assert_eq!(back.names[0], "D0");
        }
    }

    #[test]
    fn roundtrip_non_integer_ns_period() {
        let v: Vec<u8> = (0..5000u32).map(|i| (i / 7 % 256) as u8).collect();
        let cap = Capture::from_samples(v, 24e6);
        let back = import(&export(&cap, 8)).unwrap();
        assert_eq!(back.capture.samples, cap.samples);
        assert_eq!(back.capture.samplerate, 24e6);
    }

    #[test]
    fn sigrok_style_file_without_rate_comment() {
        // 10 ns timescale, edges on multiples of 250 ns -> 4 MHz.
        let text = "$timescale 10 ns $end
$scope module libsigrok $end
$var wire 1 ! D0 $end
$var wire 1 \" D1 $end
$upscope $end
$enddefinitions $end
#0 1! 0\"
#25 0!
#75 1\"
#100 1!
#200
";
        let imp = import(text).unwrap();
        assert_eq!(imp.capture.samplerate, 4e6);
        assert_eq!(imp.capture.samples, vec![1, 0, 0, 2, 3, 3, 3, 3]);
        assert_eq!(imp.names, vec!["D0", "D1"]);
    }

    #[test]
    fn rejects_garbage() {
        assert!(import("hello world").is_err());
    }

    const HEAD: &str = "$timescale 1 ns $end\n$var wire 1 ! D0 $end\n$enddefinitions $end\n";

    fn err(text: &str) -> String {
        match import(text) {
            Ok(_) => panic!("expected an error"),
            Err(e) => e,
        }
    }

    #[test]
    fn file_size_limit() {
        let mut text = String::from(HEAD);
        text.extend(std::iter::repeat_n('\n', VCD_MAX_BYTES - HEAD.len()));
        assert!(import(&text).is_ok());
        text.push('\n');
        let e = err(&text);
        assert!(e.contains("67,108,865 bytes") && e.contains("67,108,864 allowed"), "{e}");
    }

    #[test]
    fn line_length_limit() {
        let ok = format!("{HEAD}{}\n#5\n", " ".repeat(VCD_MAX_LINE));
        assert!(import(&ok).is_ok());
        let bad = format!("{HEAD}{}\n#5\n", " ".repeat(VCD_MAX_LINE + 1));
        let e = err(&bad);
        assert!(e.starts_with("line 4:") && e.contains("65,536"), "{e}");
    }

    #[test]
    fn endless_line() {
        let e = err(&"a".repeat(1 << 20));
        assert!(e.starts_with("line 1:"), "{e}");
        let e = err(&format!("{HEAD}1!{}", "0".repeat(1 << 20)));
        assert!(e.starts_with("line 4:"), "{e}");
    }

    #[test]
    fn var_limit_and_flood() {
        let build = |n: usize| {
            let mut s = String::from("$timescale 1 ns $end\n");
            for i in 0..n {
                s.push_str(&format!("$var wire 1 id{i} n{i} $end\n"));
            }
            s.push_str("$enddefinitions $end\n#0 1id0\n#4\n");
            s
        };
        let imp = import(&build(VCD_MAX_VARS)).unwrap();
        assert_eq!(imp.names.len(), 8);
        let e = err(&build(VCD_MAX_VARS + 1));
        assert!(e.starts_with("line 1026:") && e.contains("1,024 $var"), "{e}");
        // Every $var on one line.
        let one_line = format!("$timescale 1 ns $end\n{}", "$var $end ".repeat(5000));
        let e = err(&one_line);
        assert!(e.starts_with("line 2:") && e.contains("$var declarations"), "{e}");
    }

    #[test]
    fn change_limit() {
        // Changes on an undeclared id are counted but build no events.
        let build = |n: usize| {
            let mut s = String::from(HEAD);
            s.push_str("#0\n");
            s.extend(std::iter::repeat_n("1?\n", n));
            s
        };
        assert!(import(&build(VCD_MAX_CHANGES)).is_ok());
        let e = err(&build(VCD_MAX_CHANGES + 1));
        assert!(e.contains("16,777,216 value changes") && e.starts_with("line "), "{e}");
    }

    #[test]
    fn timestamp_limit() {
        let build = |n: usize| {
            let mut s = String::from(HEAD);
            s.extend(std::iter::repeat_n("#0\n", n));
            s
        };
        assert!(import(&build(VCD_MAX_CHANGES)).is_ok());
        let e = err(&build(VCD_MAX_CHANGES + 1));
        assert!(e.starts_with("line ") && e.contains("16,777,216 timestamps"), "{e}");
    }

    #[test]
    fn rate_limit() {
        // 1 GHz is the fastest accepted.
        let ok = import(&format!("{HEAD}#0 1!\n#1 0!\n")).unwrap();
        assert_eq!(ok.capture.samplerate, 1e9);
        // Derived from a picosecond timescale: 1 THz.
        let e = err("$timescale 1 ps $end\n$var wire 1 ! D0 $end\n$enddefinitions $end\n#0 1!\n#1 0!\n");
        assert!(e.contains("1 GHz"), "{e}");
        // Stated in a comment.
        let e = err("$comment at 2 GHz $end\n$timescale 1 ns $end\n$var wire 1 ! D0 $end\n$enddefinitions $end\n#0 1!\n");
        assert!(e.starts_with("line 1:") && e.contains("1 GHz"), "{e}");
        assert!(err("$timescale 0 ns $end\n").starts_with("line 1: bad $timescale"));
        // Zero, negative and non-finite rates are "bad", not "too fast".
        for r in ["0 Hz", "-5 MHz", "inf Hz", "NaN Hz"] {
            let e = err(&format!("$comment at {r} $end\n{HEAD}#0 1!\n"));
            assert!(e.starts_with("line 1: bad sample rate") && !e.contains("1 GHz"), "{r}: {e}");
        }
    }

    #[test]
    fn sample_cap_is_exact() {
        let build = |last: u64| {
            format!("$comment at 1 GHz $end\n$timescale 1 ns $end\n$var wire 1 ! D0 $end\n$enddefinitions $end\n#0 0!\n#{last} 1!\n")
        };
        let imp = import(&build(MAX_SAMPLES - 1)).unwrap();
        assert_eq!(imp.capture.len() as u64, MAX_SAMPLES);
        drop(imp);
        let e = err(&build(MAX_SAMPLES));
        assert!(e.contains("134,217,729 samples") && e.contains("limit 134,217,728"), "{e}");
        // A timestamp far beyond the cap must not overflow or allocate.
        assert!(err(&build(u64::MAX)).contains("capture too long"));
    }

    #[test]
    fn names_are_cut_and_errors_name_a_line() {
        let long = "n".repeat(200);
        let imp = import(&format!("$timescale 1 ns $end\n$var wire 1 ! {long} $end\n$enddefinitions $end\n#0 1!\n#2\n")).unwrap();
        assert_eq!(imp.names[0].chars().count(), NAME_MAX_CHARS);
        let e = err(&format!("{HEAD}#0 1!\n#12x 0!\n"));
        assert!(e.starts_with("line 5: bad timestamp '#12x'"), "{e}");
        assert!(err("$timescale 5 parsecs $end\n").starts_with("line 1: bad $timescale"));
    }

    #[test]
    fn variables_can_share_an_id() {
        let text = "$timescale 1 ns $end\n$var wire 1 ! a $end\n$var wire 1 ! b $end\n$enddefinitions $end\n#0 1!\n#1 0!\n#3\n";
        let imp = import(text).unwrap();
        assert_eq!(imp.names, vec!["a", "b"]);
        assert_eq!(imp.capture.samples, vec![3, 0, 0]);
    }

    #[test]
    fn comment_among_the_changes_is_skipped() {
        let imp = import(&format!("{HEAD}#0 1!\n#1 0!\n#2 $comment 1! $end\n#4\n")).unwrap();
        assert_eq!(imp.capture.samples, vec![1, 0, 0, 0]);
    }

    #[test]
    fn one_bit_vectors_set_a_wire() {
        let imp = import(&format!("{HEAD}#0 b0 !\n#1 b1 !\n#2 B0 !\n#3 r1 !\n#4\n")).unwrap();
        assert_eq!(imp.capture.samples, vec![0, 1, 0, 0]);
    }

    #[test]
    fn slow_long_capture_keeps_its_last_edge() {
        // 60,000 samples of 333 s are 2e19 ps, which doesn't fit in 64 bits.
        let mut samples = vec![0; 60_001];
        samples[60_000] = 1;
        let back = import(&export(&Capture::from_samples(samples, 0.003), 1)).unwrap();
        let edge = back.capture.samples.iter().position(|s| *s == 1);
        assert_eq!(edge, Some(60_000));
        // Below the slowest rate, no unit would be coarse enough.
        let e = err(&format!("$comment at 0.0000000001 Hz $end\n{HEAD}#0 1!\n"));
        assert!(e.starts_with("line 1: bad sample rate"), "{e}");
    }

    /// `cargo test --release -- --ignored --nocapture import_64_mib`
    #[test]
    #[ignore = "timing run"]
    fn import_64_mib() {
        let mut s = String::from(HEAD);
        let mut t = 0u64;
        while s.len() < VCD_MAX_BYTES - 32 {
            t += 1;
            s.push_str(&format!("#{t} {}!\n", t & 1));
        }
        let start = std::time::Instant::now();
        let imp = import(&s).unwrap();
        println!("{} bytes, {} samples: {:?}", s.len(), imp.capture.len(), start.elapsed());
    }
}
