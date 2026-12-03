//! Value Change Dump import/export, compatible with what sigrok-cli and
//! PulseView write (`-O vcd`), so captures move between the tools.

use crate::capture::Capture;

pub struct Imported {
    pub capture: Capture,
    pub names: Vec<String>,
}

/// Largest capture an import may create (1 Gi samples = 1 GiB).
const MAX_SAMPLES: u64 = 1 << 30;

pub fn export(cap: &Capture, nch: u8) -> String {
    let nch = nch.clamp(1, 8);
    let sr = cap.samplerate;
    let period_ns = 1e9 / sr;
    let (unit, per) = if (period_ns - period_ns.round()).abs() < 1e-9 {
        ("1 ns", period_ns.round())
    } else {
        ("1 ps", 1e12 / sr)
    };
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

pub fn import(text: &str) -> Result<Imported, String> {
    let mut tokens = text.split_ascii_whitespace();
    let mut timescale = 1e-9;
    let mut rate: Option<f64> = None;
    let mut ids: Vec<String> = Vec::new();
    let mut names: Vec<String> = Vec::new();

    // Header.
    loop {
        let Some(tok) = tokens.next() else {
            return Err("no $enddefinitions: not a VCD file".into());
        };
        let section = |tokens: &mut std::str::SplitAsciiWhitespace| -> Vec<String> {
            tokens.by_ref().take_while(|t| *t != "$end").map(str::to_owned).collect()
        };
        match tok {
            "$timescale" => {
                let body = section(&mut tokens).join("");
                timescale = parse_timescale(&body).ok_or(format!("bad $timescale '{body}'"))?;
            }
            "$comment" => {
                let body = section(&mut tokens);
                let words: Vec<&str> = body.iter().map(String::as_str).collect();
                if let Some(r) = rate_from_comment(&words) {
                    rate = Some(r);
                }
            }
            "$var" => {
                let body = section(&mut tokens);
                if body.len() >= 4 && body[1] == "1" && ids.len() < 8 {
                    ids.push(body[2].clone());
                    names.push(body[3..].join(" "));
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
    while let Some(tok) = tokens.next() {
        let first = tok.as_bytes()[0];
        match first {
            b'#' => {
                time = tok[1..].parse().map_err(|_| format!("bad timestamp '{tok}'"))?;
                max_time = max_time.max(time);
                times.push(time);
            }
            b'0' | b'1' | b'x' | b'X' | b'z' | b'Z' => {
                if let Some(ch) = ids.iter().position(|id| id == &tok[1..]) {
                    events.push((time, ch as u8, first == b'1'));
                }
            }
            b'b' | b'B' | b'r' | b'R' => {
                tokens.next(); // vector/real value: skip its identifier
            }
            _ => {} // $dumpvars, $end, …
        }
    }

    let sr = match rate {
        Some(r) => r,
        None => {
            times.sort_unstable();
            times.dedup();
            let step = times.windows(2).fold(0, |g, w| gcd(g, w[1] - w[0]));
            if step == 0 { 1.0 / timescale } else { 1.0 / (step as f64 * timescale) }
        }
    };
    let to_idx = |t: u64| (t as f64 * timescale * sr).round() as u64;
    let last_event = events.iter().map(|e| to_idx(e.0) + 1).max().unwrap_or(0);
    let n = to_idx(max_time).max(last_event);
    if n > MAX_SAMPLES {
        return Err(format!("capture too long ({n} samples, limit {MAX_SAMPLES})"));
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
        let cap = crate::demo::demo_capture();
        let text = export(&cap, 8);
        let back = import(&text).unwrap();
        assert_eq!(back.capture.samplerate, cap.samplerate);
        assert_eq!(back.capture.samples, cap.samples);
        assert_eq!(back.names[0], "D0");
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
}
