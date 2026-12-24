//! `cargo run --release --example scores -- <folder>`: the best score of every `<n>.raw` (16 kHz mono
//! s16) in the folder `training/export.py` wrote, beside what Python heard (`expected.txt`), and how
//! much of one processor core listening takes.

use std::time::Instant;

use ghostex_hey_ghostex::{Listener, SAMPLE_RATE};

fn main() {
    let folder = std::env::args().nth(1).expect("the folder from export.py");
    let expected = std::fs::read_to_string(format!("{folder}/expected.txt")).expect("expected.txt");
    let (mut worst, mut sounds, mut samples) = (0.0f32, 0, 0);
    let began = Instant::now();
    for line in expected.lines() {
        let mut parts = line.split_whitespace();
        let (Some(name), Some(_), Some(score)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let bytes = std::fs::read(format!("{folder}/{name}.raw")).expect("a sound");
        let sound: Vec<i16> = bytes
            .chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        let mut listener = Listener::default();
        // As the microphone gives it.
        for piece in sound.chunks(320) {
            listener.hear(piece);
        }
        let (heard, python) = (listener.take_best(), score.parse::<f32>().expect("a score"));
        if (heard - python).abs() > 0.02 {
            println!("{name}: {heard:.4} here, {python:.4} in Python");
        }
        worst = worst.max((heard - python).abs());
        sounds += 1;
        samples += sound.len();
    }
    let seconds = samples as f32 / SAMPLE_RATE as f32;
    println!(
        "{sounds} sounds, largest difference {worst:.4}, {:.3}% of a core",
        began.elapsed().as_secs_f32() / seconds * 100.0
    );
}
