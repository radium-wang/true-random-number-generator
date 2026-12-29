#![forbid(unsafe_code)]
use std::io::{self, IsTerminal, Read, Write};
use trng_core::{
    self as core, batch,
    config::{Config, Source},
    distribution::Model,
    study::{self, Study, StudyBatch},
};
use zeroize::Zeroizing;

const HELP: &str = "True Random Number Generator — trng 1.0

  trng sources                  Inspect available build features without sampling
  trng default                  Print the default single-column request
  trng check [file]             Validate and preview a single-column request
  trng generate [file]          Generate a verifiable single-column JSON batch
  trng csv [file]               Generate one new column as CSV
  trng catalog                  List research tasks, parameters and defaults
  trng plan [file]              Validate a research request without sampling
  trng study [file]             Generate a verifiable research batch
  trng table [file]             Generate a new research table as CSV
  trng verify [file]            Recompute the checksum and structural invariants offline
  trng export [file]            Verify and export an existing batch as CSV
  trng bytes N [--camera | --microphone | --rdseed | --hybrid | --quantum | --direct]

Omit the file or use - to read JSON from stdin. The default source is the built-in
Mac camera and microphone. Online sources require a build with the remote feature.
--direct selects the external quantum service without local timing input.";

const MAX_INPUT: u64 = 32 * 1024 * 1024;
fn read(args: &[String]) -> core::Result<Zeroizing<Vec<u8>>> {
    let mut buf = Zeroizing::new(Vec::new());
    let mut r: Box<dyn Read> = match args {
        [] if !io::stdin().is_terminal() => Box::new(io::stdin().lock()),
        [p] if p == "-" => Box::new(io::stdin().lock()),
        [p] => {
            Box::new(std::fs::File::open(p).map_err(|e| format!("Cannot open input file: {e}"))?)
        }
        _ => return Err("Supply one JSON file or pipe JSON to stdin.".into()),
    };
    r.by_ref()
        .take(MAX_INPUT + 1)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() as u64 > MAX_INPUT {
        return Err("Input is larger than 32 MiB.".into());
    }
    Ok(buf)
}
fn parse<T: serde::de::DeserializeOwned>(data: &[u8]) -> core::Result<T> {
    serde_json::from_slice(data).map_err(|e| {
        format!(
            "Invalid JSON or field type at line {}, column {}.",
            e.line(),
            e.column()
        )
    })
}
fn write_json<T: serde::Serialize>(obj: &T) -> core::Result<()> {
    let mut stream = io::BufWriter::new(io::stdout().lock());
    serde_json::to_writer(&mut stream, obj).map_err(|e| e.to_string())?;
    stream
        .write_all(b"\n")
        .and_then(|_| stream.flush())
        .map_err(|e| e.to_string())
}
fn write_table(columns: &[String], rows: &[Vec<String>]) -> core::Result<()> {
    let mut w = io::BufWriter::new(io::stdout().lock());
    for row in std::iter::once(columns).chain(rows.iter().map(Vec::as_slice)) {
        for (i, s) in row.iter().enumerate() {
            if i > 0 {
                w.write_all(b",").map_err(|e| e.to_string())?;
            }
            if s.contains([',', '"', '\r', '\n']) {
                write!(w, "\"{}\"", s.replace('"', "\"\"")).map_err(|e| e.to_string())?;
            } else {
                w.write_all(s.as_bytes()).map_err(|e| e.to_string())?;
            }
        }
        w.write_all(b"\r\n").map_err(|e| e.to_string())?;
    }
    w.flush().map_err(|e| e.to_string())
}
fn write_column(values: &[String]) -> core::Result<()> {
    let mut w = io::BufWriter::new(io::stdout().lock());
    writeln!(w, "value").map_err(|e| e.to_string())?;
    for v in values {
        writeln!(w, "{v}").map_err(|e| e.to_string())?;
    }
    w.flush().map_err(|e| e.to_string())
}
fn check_file(data: &[u8], export: bool) -> core::Result<()> {
    #[derive(serde::Deserialize)]
    struct Header {
        version: u32,
    }
    let (count, checksum) = match parse::<Header>(data)?.version {
        1 => {
            let b: batch::Batch = parse(data)?;
            batch::verify(&b)?;
            if export {
                return write_column(&b.values);
            }
            (b.config.count, b.checksum)
        }
        2 => {
            let b: StudyBatch = parse(data)?;
            b.verify()?;
            if export {
                return write_table(&b.layout.columns, &b.rows);
            }
            (b.rows.len(), b.checksum)
        }
        _ => return Err("Unknown batch version.".into()),
    };
    write_json(
        &serde_json::json!({"valid":true,"checksum":checksum,"count":count,
        "message":"The checksum, settings and values agree. This does not authenticate the source or the author."}),
    )
}
fn run() -> core::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("bytes") => {
            if io::stdout().is_terminal() {
                return Err("Redirect binary output to a file or pipe.".into());
            }
            let n = args
                .get(1)
                .and_then(|s| s.parse().ok())
                .ok_or("Supply a byte count.")?;
            let (source, timing) = match args.get(2).map(String::as_str) {
                _ if args.len() > 3 => return Err("Too many arguments.".into()),
                Some("--direct") => (Source::Quantum, false),
                Some("--quantum") => (Source::Quantum, true),
                Some("--hybrid") => (Source::Hybrid, true),
                None => (Source::Local, true),
                Some("--camera") => (Source::Camera, true),
                Some("--microphone") => (Source::Microphone, true),
                Some("--rdseed") => (Source::Rdseed, true),
                _ => return Err("Unknown physical source.".into()),
            };
            let (data, receipt) = core::source::bytes(n, source, timing)?;
            io::stdout()
                .lock()
                .write_all(&data)
                .map_err(|e| e.to_string())?;
            eprintln!(
                "{}",
                serde_json::to_string(&receipt).map_err(|e| e.to_string())?
            );
        }
        Some("default" | "catalog" | "sources")
            if args.len() > 2 || args.get(1).is_some_and(|a| a != "-") =>
        {
            return Err("This command takes no input file.".into());
        }
        Some("default") => write_json(&Config::default())?,
        Some("catalog") => write_json(&study::catalog()?)?,
        Some("sources") => {
            let helper = cfg!(target_os = "macos")
                && std::env::current_exe().is_ok_and(|p| {
                    let sensor = p.with_file_name("trng-sensor");
                    sensor.is_file() && !sensor.is_symlink()
                });
            write_json(
                &serde_json::json!({"os":std::env::consts::OS,"arch":std::env::consts::ARCH,
                "mac_sensor_helper":helper,"rdseed_advertised":core::direct::cpu_supported(),
                "remote_feature":cfg!(feature="remote"),"devices_opened":false}),
            )?;
        }
        Some("generate" | "csv" | "check") => {
            let config = parse::<Config>(&read(&args[1..])?)?;
            if args[0] == "check" {
                return write_json(&Model::new(config)?.preview());
            }
            let b = batch::generate(config)?;
            if args[0] == "csv" {
                write_column(&b.values)?;
            } else {
                write_json(&b)?;
            }
        }
        Some("plan" | "study" | "table") => {
            let s = Study::new(parse(&read(&args[1..])?)?)?;
            if args[0] == "plan" {
                return write_json(&s.layout);
            }
            let b = s.generate()?;
            if args[0] == "table" {
                write_table(&b.layout.columns, &b.rows)?;
            } else {
                write_json(&b)?;
            }
        }
        Some("verify" | "export") => check_file(&read(&args[1..])?, args[0] == "export")?,
        Some("help" | "--help" | "-h") | None => println!("{HELP}"),
        _ => return Err("Unknown command. Run trng --help.".into()),
    }
    Ok(())
}
fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}
