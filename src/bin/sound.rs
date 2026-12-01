//! Dump every procedural sound to a WAV file for inspection.
//!
//!   cargo run --release --bin sound -- [out_dir]
//!
//! Writes one mono 44.1 kHz WAV per `Sound` variant into the directory
//! (default: `sounds/`). No audio device required.

use std::fs;
use std::path::PathBuf;

use holofront::audio::{write_wav, Bank, Sound, SAMPLE_RATE};

fn main() {
    let out = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("sounds"));
    fs::create_dir_all(&out).expect("create output dir");
    let bank = Bank::synthesize();
    for &s in Sound::ALL {
        let samples = bank.get(s);
        let path = out.join(format!("{}.wav", s.name()));
        write_wav(&path, samples.as_slice(), SAMPLE_RATE)
            .unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
        println!(
            "{:>16}  {:6} samples  {:.2}s  -> {}",
            s.name(),
            samples.len(),
            samples.len() as f32 / SAMPLE_RATE as f32,
            path.display()
        );
    }
    println!("wrote {} sounds to {}", Sound::ALL.len(), out.display());
}
