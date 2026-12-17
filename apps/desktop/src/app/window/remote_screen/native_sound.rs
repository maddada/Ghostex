//! The Linux remote screen viewer's sound: voxl's Opus packets decoded with libopus and played on
//! this computer's default output through cpal. Nothing here runs, and the remote computer captures
//! nothing, until the person turns sound on.
//!
//! SEE-ALSO: the page viewer's player, apps/screen-helper/vendor/voxl-server-0.4.0/web/src/worklets/
//! audio.ts, which keeps the same amount queued.

use std::collections::VecDeque;
use std::os::raw::c_int;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use cpal::traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _};
use cpal::{
    BufferSize, ErrorKind, FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
    SupportedBufferSize,
};

use crate::app::gx_store::{read_preference_value, write_client_document_value};

const RATE: u32 = 48_000;
/// 50 ms: what arrives is queued up to this before it plays, so a late packet is not a gap.
const TARGET_FRAMES: usize = 2400;
/// 150 ms: above it the oldest is dropped, so the sound never drifts behind the picture.
const MAX_FRAMES: usize = TARGET_FRAMES * 3;
/// 10 ms: the output's own buffer, in front of the queue above, where the device allows it.
const DEVICE_FRAMES: u32 = 480;
/// The longest Opus packet (120 ms).
const MAX_PACKET_FRAMES: usize = 5760;
const REOPEN_AFTER: Duration = Duration::from_secs(1);

/// `on:volume` ("1:80"), as the page viewer's cookie holds it.
const STORED_KEY: &str = "ghostex.remoteScreen.sound";
const DEFAULT_VOLUME: u32 = 80;

/// What the viewer's thread reads: whether to ask for sound and how loud to play it, and what it
/// answers: whether the computer being viewed offers any, and whether playing it failed here.
pub(super) struct SoundSwitch {
    pub(super) on: AtomicBool,
    pub(super) volume: Arc<AtomicU32>,
    pub(super) offered: AtomicBool,
    pub(super) failed: AtomicBool,
}

impl SoundSwitch {
    /// The choice as it was left last time.
    pub(super) fn remembered() -> Self {
        let stored = read_preference_value(STORED_KEY).ok().flatten();
        let (on, volume) = stored
            .as_deref()
            .and_then(|raw| raw.split_once(':'))
            .unwrap_or_default();
        let volume = volume
            .parse()
            .ok()
            .filter(|volume| (1..=100).contains(volume))
            .unwrap_or(DEFAULT_VOLUME);
        Self {
            on: AtomicBool::new(on == "1"),
            volume: Arc::new(AtomicU32::new(volume)),
            offered: AtomicBool::new(false),
            failed: AtomicBool::new(false),
        }
    }

    /// Keeps the choice for the next screen; writes a file, so off the main thread.
    pub(super) fn save(&self) {
        // One at a time, each with the choice as it is by then, so the last one wins.
        static SAVING: Mutex<()> = Mutex::new(());
        let _saving = SAVING.lock().unwrap_or_else(|e| e.into_inner());
        let raw = format!(
            "{}:{}",
            u8::from(self.on.load(Ordering::Relaxed)),
            self.volume.load(Ordering::Relaxed)
        );
        let _ = write_client_document_value(STORED_KEY, Some(&raw));
    }
}

struct Queue {
    frames: VecDeque<[f32; 2]>,
    priming: bool,
}

impl Queue {
    fn push(&mut self, samples: &[f32]) {
        self.frames
            .extend(samples.as_chunks::<2>().0.iter().copied());
        if self.frames.len() > MAX_FRAMES {
            self.frames.drain(..self.frames.len() - TARGET_FRAMES);
        }
    }

    /// The next frame, or silence while the queue fills to its target again after running dry.
    fn next(&mut self) -> [f32; 2] {
        if self.priming && self.frames.len() < TARGET_FRAMES {
            return [0.0; 2];
        }
        let frame = self.frames.pop_front();
        self.priming = frame.is_none();
        frame.unwrap_or_default()
    }
}

struct OpusDecoder(*mut opusic_sys::OpusDecoder);

// libopus keeps no thread state; the decoder is only ever used by its owner.
unsafe impl Send for OpusDecoder {}

impl OpusDecoder {
    fn new() -> Option<Self> {
        let mut error: c_int = 0;
        let decoder = unsafe { opusic_sys::opus_decoder_create(RATE as i32, 2, &mut error) };
        (error == opusic_sys::OPUS_OK as c_int && !decoder.is_null()).then_some(Self(decoder))
    }

    /// Decodes one packet into `out` (interleaved stereo) and answers its samples.
    fn decode<'a>(&mut self, packet: &[u8], out: &'a mut [f32]) -> &'a [f32] {
        let frames = unsafe {
            opusic_sys::opus_decode_float(
                self.0,
                packet.as_ptr(),
                packet.len() as i32,
                out.as_mut_ptr(),
                (out.len() / 2) as c_int,
                0,
            )
        };
        &out[..frames.max(0) as usize * 2]
    }
}

impl Drop for OpusDecoder {
    fn drop(&mut self) {
        unsafe { opusic_sys::opus_decoder_destroy(self.0) };
    }
}

/// Plays packets until dropped.
pub(super) struct SoundPlayer {
    decoder: OpusDecoder,
    pcm: Vec<f32>,
    queue: Arc<Mutex<Queue>>,
    /// Dropped with the player, which ends the output's thread.
    _stop: mpsc::Sender<()>,
}

impl SoundPlayer {
    /// `volume` is 0 to 100 and may change while it plays.
    pub(super) fn new(volume: Arc<AtomicU32>) -> Option<Self> {
        let decoder = OpusDecoder::new()?;
        let queue = Arc::new(Mutex::new(Queue {
            frames: VecDeque::with_capacity(MAX_FRAMES + MAX_PACKET_FRAMES),
            priming: true,
        }));
        let (stop, stopped) = mpsc::channel();
        // The output opens on a thread of its own: a sound device that is slow to answer must not
        // hold up the picture, which the viewer's thread decodes.
        let output_queue = queue.clone();
        std::thread::Builder::new()
            .name("remote-screen-sound".into())
            .spawn(move || run_output(&output_queue, &volume, &stopped))
            .ok()?;
        Some(Self {
            decoder,
            pcm: vec![0.0; MAX_PACKET_FRAMES * 2],
            queue,
            _stop: stop,
        })
    }

    pub(super) fn push(&mut self, packet: &[u8]) {
        let samples = self.decoder.decode(packet, &mut self.pcm);
        if !samples.is_empty()
            && let Ok(mut queue) = self.queue.lock()
        {
            queue.push(samples);
        }
    }
}

/// Keeps an output open until the player goes, opening it again when its device went away.
fn run_output(queue: &Arc<Mutex<Queue>>, volume: &Arc<AtomicU32>, stopped: &mpsc::Receiver<()>) {
    let mut logged = false;
    loop {
        let (failed_tx, failed) = mpsc::channel();
        match open_output(queue, volume, failed_tx) {
            Ok(_stream) => loop {
                match stopped.recv_timeout(Duration::from_millis(250)) {
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    _ => return,
                }
                if failed.try_recv().is_ok() {
                    break;
                }
            },
            Err(error) if !logged => {
                log::warn!("remote screen sound could not play: {error}");
                logged = true;
            }
            Err(_) => {}
        }
        if !matches!(
            stopped.recv_timeout(REOPEN_AFTER),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            return;
        }
    }
}

fn open_output(
    queue: &Arc<Mutex<Queue>>,
    volume: &Arc<AtomicU32>,
    failed: mpsc::Sender<()>,
) -> Result<Stream, String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("no speaker was found")?;
    // Linux's default output (PipeWire, PulseAudio or ALSA's mixer) takes 48 kHz on any hardware,
    // so nothing here resamples.
    let supported = device
        .supported_output_configs()
        .map_err(|error| error.to_string())?
        .filter(|range| {
            range.min_sample_rate() <= RATE
                && RATE <= range.max_sample_rate()
                && matches!(range.sample_format(), SampleFormat::F32 | SampleFormat::I16)
        })
        .min_by_key(|range| {
            (
                range.channels() != 2,
                range.sample_format() != SampleFormat::F32,
            )
        })
        .ok_or("the speaker does not take 48 kHz sound")?;
    let format = supported.sample_format();
    let frames = match *supported.buffer_size() {
        SupportedBufferSize::Range { min, max } => DEVICE_FRAMES.max(min).min(max),
        SupportedBufferSize::Unknown => DEVICE_FRAMES,
    };
    let config = StreamConfig {
        channels: supported.channels(),
        sample_rate: RATE,
        buffer_size: BufferSize::Fixed(frames),
    };
    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, config, queue, volume, failed),
        _ => build::<i16>(&device, config, queue, volume, failed),
    }?;
    stream.play().map_err(|error| error.to_string())?;
    Ok(stream)
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    queue: &Arc<Mutex<Queue>>,
    volume: &Arc<AtomicU32>,
    failed: mpsc::Sender<()>,
) -> Result<Stream, String> {
    let channels = config.channels.max(1) as usize;
    let queue = queue.clone();
    let volume = volume.clone();
    let mut gain = 0.0_f32;
    device
        .build_output_stream::<T, _, _>(
            config,
            move |data: &mut [T], _| {
                let Ok(mut queue) = queue.lock() else {
                    data.fill(T::EQUILIBRIUM);
                    return;
                };
                let wanted = volume.load(Ordering::Relaxed) as f32 / 100.0;
                for out in data.chunks_mut(channels) {
                    // Eased over about 10 ms, so a volume change makes no click.
                    gain += (wanted - gain) * 0.005;
                    let [left, right] = queue.next();
                    if let [only] = out {
                        *only = T::from_sample((left + right) * 0.5 * gain);
                        continue;
                    }
                    for (channel, sample) in out.iter_mut().enumerate() {
                        *sample = T::from_sample(match channel {
                            0 => left * gain,
                            1 => right * gain,
                            _ => 0.0,
                        });
                    }
                }
            },
            move |error: cpal::Error| {
                // Others, such as a dropout or a new default device, play on by themselves.
                if matches!(
                    error.kind(),
                    ErrorKind::DeviceNotAvailable
                        | ErrorKind::HostUnavailable
                        | ErrorKind::StreamInvalidated
                ) {
                    let _ = failed.send(());
                }
            },
            None,
        )
        .map_err(|error| error.to_string())
}
