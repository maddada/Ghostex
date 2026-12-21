//! Development check on any computer: encodes raw I420 frames and float PCM that ffmpeg decoded
//! (`raw <width> <height> <fps> <video.yuv> <audio.f32> <out.webm>`), exercising the encoders and
//! the WebM writer without a platform decoder.
use std::io::Read;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (width, height, fps): (u32, u32, u32) = (
        args[1].parse().unwrap(),
        args[2].parse().unwrap(),
        args[3].parse().unwrap(),
    );
    let mut writer = ghostex_video_convert::Writer::new(
        Some((width, height)),
        Some((args.get(7).map_or(48_000, |rate| rate.parse().unwrap()), 2)),
    )
    .expect("encoders");
    let frame_len = (width * height + 2 * width.div_ceil(2) * height.div_ceil(2)) as usize;
    let mut video = std::fs::File::open(&args[4]).unwrap();
    let mut frame = vec![0u8; frame_len];
    let mut index = 0i64;
    let started = std::time::Instant::now();
    while video.read_exact(&mut frame).is_ok() {
        let y_len = (width * height) as usize;
        let c_len = (width.div_ceil(2) * height.div_ceil(2)) as usize;
        let picture = ghostex_video_convert::I420 {
            y: &frame[..y_len],
            y_stride: width as usize,
            u: &frame[y_len..y_len + c_len],
            u_stride: width.div_ceil(2) as usize,
            v: &frame[y_len + c_len..],
            v_stride: width.div_ceil(2) as usize,
        };
        assert!(writer.picture(&picture, index * 1000 / fps as i64, 1000 / fps));
        index += 1;
    }
    let audio = std::fs::read(&args[5]).unwrap();
    let samples: Vec<f32> = audio
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    writer.sound(&samples);
    let bytes = writer.finish(index as f64 * 1000.0 / fps as f64);
    std::fs::write(&args[6], &bytes).unwrap();
    eprintln!(
        "{} frames in {:.2}s, {} bytes",
        index,
        started.elapsed().as_secs_f64(),
        bytes.len()
    );
}
