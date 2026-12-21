use std::f64::consts::TAU;

use daclock_ipc::{BitDepth, OperatingMode};

#[derive(Debug, PartialEq)]
struct CliOptions {
    rates: Vec<u32>,
    bit_depth: BitDepth,
    tone_hz: f64,
    seconds_per_rate: u64,
    mode: Option<OperatingMode>,
    status_only: bool,
}

impl Default for CliOptions {
    fn default() -> Self {
        Self {
            rates: vec![44_100, 96_000, 192_000],
            bit_depth: BitDepth::Pcm24,
            tone_hz: 440.0,
            seconds_per_rate: 3,
            mode: None,
            status_only: false,
        }
    }
}

fn parse_bit_depth(raw: &str) -> Result<BitDepth, String> {
    match raw {
        "16" => Ok(BitDepth::Pcm16),
        "24" => Ok(BitDepth::Pcm24),
        "32" => Ok(BitDepth::Pcm32),
        _ => Err(format!("unsupported bit depth: {raw}")),
    }
}

fn parse_mode(raw: &str) -> Result<OperatingMode, String> {
    match raw {
        "auto" => Ok(OperatingMode::SilentBypassBitPerfect),
        "focus" => Ok(OperatingMode::FocusExclusive),
        "gaming" => Ok(OperatingMode::GamingBypass),
        _ => Err(format!("unsupported mode: {raw}")),
    }
}

fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<CliOptions, String> {
    let mut opts = CliOptions::default();
    let mut iter = args.into_iter().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--rates" => {
                let val = iter
                    .next()
                    .ok_or("--rates requires a comma-separated list")?;
                let mut parsed = Vec::new();
                for part in val.split(',') {
                    let rate = part
                        .trim()
                        .parse::<u32>()
                        .map_err(|_| format!("invalid sample rate: {part}"))?;
                    if rate == 0 {
                        return Err("sample rate must be > 0".to_string());
                    }
                    parsed.push(rate);
                }
                if parsed.is_empty() {
                    return Err("--rates list cannot be empty".to_string());
                }
                opts.rates = parsed;
            }
            "--bits" => {
                let val = iter.next().ok_or("--bits requires 16, 24, or 32")?;
                opts.bit_depth = parse_bit_depth(&val)?;
            }
            "--freq" => {
                let val = iter.next().ok_or("--freq requires a frequency in Hz")?;
                let freq = val
                    .parse::<f64>()
                    .map_err(|_| format!("invalid frequency: {val}"))?;
                if !freq.is_finite() || freq <= 0.0 {
                    return Err("frequency must be positive and finite".to_string());
                }
                opts.tone_hz = freq;
            }
            "--seconds" => {
                let val = iter.next().ok_or("--seconds requires a positive integer")?;
                opts.seconds_per_rate = val
                    .parse::<u64>()
                    .map_err(|_| format!("invalid seconds: {val}"))?;
            }
            "--mode" => {
                let val = iter
                    .next()
                    .ok_or("--mode requires auto, focus, or gaming")?;
                opts.mode = Some(parse_mode(&val)?);
            }
            "--status" => {
                opts.status_only = true;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(opts)
}

fn fill_stereo_sine_chunk(
    buf: &mut [i32],
    sample_rate_hz: u32,
    tone_hz: f64,
    phase: &mut f64,
    amplitude: f64,
) {
    let phase_step = TAU * tone_hz / f64::from(sample_rate_hz);
    for frame in buf.chunks_exact_mut(2) {
        let val = (phase.sin() * amplitude * 2_147_483_647.0).round() as i32;
        frame[0] = val;
        frame[1] = val;
        *phase = (*phase + phase_step) % TAU;
    }
}

#[cfg(windows)]
fn run_windows_client(opts: &CliOptions) -> Result<(), String> {
    use std::thread;
    use std::time::{Duration, Instant};

    use daclock_ipc::{
        ControlRequest, DEFAULT_CONTROL_PIPE_NAME, DEFAULT_RING_MAPPING_NAME, RING_VERSION,
        StreamFormat, WindowsControlPipeClient, WindowsSharedRingClient,
    };

    let mut pipe =
        WindowsControlPipeClient::connect(DEFAULT_CONTROL_PIPE_NAME).map_err(|e| e.to_string())?;
    pipe.send_request(&ControlRequest::Hello {
        protocol_version: RING_VERSION,
        client_name: "daclock-cli".to_string(),
    })
    .map_err(|e| e.to_string())?;
    let ack = pipe.recv_response().map_err(|e| e.to_string())?;
    println!("Handshake: {ack:?}");

    if let Some(mode) = opts.mode {
        pipe.send_request(&ControlRequest::SetMode { mode })
            .map_err(|e| e.to_string())?;
        let resp = pipe.recv_response().map_err(|e| e.to_string())?;
        println!("Mode updated: {resp:?}");
    }

    if opts.status_only {
        pipe.send_request(&ControlRequest::GetSignalPath)
            .map_err(|e| e.to_string())?;
        let resp = pipe.recv_response().map_err(|e| e.to_string())?;
        println!("Signal path: {resp:?}");
        return Ok(());
    }

    let ring =
        WindowsSharedRingClient::open(DEFAULT_RING_MAPPING_NAME).map_err(|e| e.to_string())?;
    let mut producer = ring.producer().map_err(|e| e.to_string())?;
    let mut chunk = vec![0i32; 960];

    for &rate in &opts.rates {
        let format = StreamFormat {
            sample_rate_hz: rate,
            bit_depth: opts.bit_depth,
            channels: 2,
        };
        let generation = producer
            .reset_generation(format)
            .map_err(|e| e.to_string())?;
        pipe.send_request(&ControlRequest::ConfigureStream { format, generation })
            .map_err(|e| e.to_string())?;
        let resp = pipe.recv_response().map_err(|e| e.to_string())?;
        println!("Switched to {rate} Hz ({:?}): {resp:?}", opts.bit_depth);

        let mut phase = 0.0f64;
        let deadline = Instant::now() + Duration::from_secs(opts.seconds_per_rate);
        while Instant::now() < deadline {
            fill_stereo_sine_chunk(&mut chunk, rate, opts.tone_hz, &mut phase, 0.25);
            let mut offset = 0usize;
            while offset < chunk.len() && Instant::now() < deadline {
                let written = producer.write(&chunk[offset..]);
                if written == 0 {
                    thread::sleep(Duration::from_millis(2));
                } else {
                    offset += written;
                }
            }
        }
    }

    pipe.send_request(&ControlRequest::Pause)
        .map_err(|e| e.to_string())?;
    let paused = pipe.recv_response().map_err(|e| e.to_string())?;
    println!("Completed playback: {paused:?}");
    Ok(())
}

fn main() {
    let opts = match parse_args(std::env::args()) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("argument error: {err}");
            std::process::exit(2);
        }
    };

    #[cfg(windows)]
    {
        if let Err(err) = run_windows_client(&opts) {
            eprintln!("daclock-cli failed: {err}");
            std::process::exit(1);
        }
    }

    #[cfg(not(windows))]
    {
        let mut preview = [0i32; 8];
        let mut phase = 0.0;
        fill_stereo_sine_chunk(&mut preview, opts.rates[0], opts.tone_hz, &mut phase, 0.25);
        println!(
            "daclock-cli targets Windows named pipes; parsed {} rate(s) successfully.",
            opts.rates.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multi_rate_and_mode_arguments() {
        let args = vec![
            "daclock-cli".to_string(),
            "--rates".to_string(),
            "44100,96000,192000".to_string(),
            "--bits".to_string(),
            "32".to_string(),
            "--freq".to_string(),
            "880".to_string(),
            "--seconds".to_string(),
            "2".to_string(),
            "--mode".to_string(),
            "focus".to_string(),
        ];
        let parsed = parse_args(args).expect("valid args should parse");
        assert_eq!(parsed.rates, vec![44_100, 96_000, 192_000]);
        assert_eq!(parsed.bit_depth, BitDepth::Pcm32);
        assert_eq!(parsed.tone_hz, 880.0);
        assert_eq!(parsed.seconds_per_rate, 2);
        assert_eq!(parsed.mode, Some(OperatingMode::FocusExclusive));
    }

    #[test]
    fn generates_bounded_stereo_sine_wave_samples() {
        let mut buf = [0i32; 64];
        let mut phase = 0.0;
        fill_stereo_sine_chunk(&mut buf, 48_000, 1000.0, &mut phase, 0.25);
        for frame in buf.chunks_exact(2) {
            assert_eq!(frame[0], frame[1]);
            assert!(frame[0].unsigned_abs() <= (i32::MAX as u32 / 3));
        }
        assert!(buf.iter().any(|&s| s != 0));
    }
}
